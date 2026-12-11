use std::fmt;
use std::path::Path;

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use ts_rs::TS;

use crate::access::{self, AccessError};
use crate::commands::{self, Change, CommandError, CommandRequest, ReadTarget, Reader};
use crate::credentials::{self, CredentialError};
use crate::dates::{SqlDate, date_text};
use crate::db::{Clock, Db};
use crate::ids::new_ulid;
use crate::local_time::{self, ZoneError};
use crate::permissions::{Access, OWNER_TEMPLATE, Permission};
use crate::sha256::sha256_hex;

pub const MIN_IDLE_LOCK_MINUTES: i64 = 1;
pub const MAX_IDLE_LOCK_MINUTES: i64 = 30;
pub const DEFAULT_IDLE_LOCK_MINUTES: i64 = 10;

const CREATE_BUILDING: &str = "create_building";
const CREATE_OFFICE: &str = "create_office";
const CREATE_USER: &str = "create_user";
const SET_OPERATORY_HIDDEN: &str = "set_operatory_hidden";
const SET_OPERATORY_KIND: &str = "set_operatory_kind";
const SET_PROVIDER_HIDDEN: &str = "set_provider_hidden";
const SET_PROVIDER_ROLE: &str = "set_provider_role";
const SET_PROVIDER_USER: &str = "set_provider_user";
const SET_APPOINTMENT_TYPE_BOOKING: &str = "set_appointment_type_booking";
const SET_APPOINTMENT_TYPE_EMERGENCY: &str = "set_appointment_type_emergency";
const SET_APPOINTMENT_TYPE_PROCEDURE_CODE: &str = "set_appointment_type_procedure_code";
const SET_APPOINTMENT_TYPE_OPERATORY: &str = "set_appointment_type_operatory";
const SET_OFFICE_PRODUCTION_GOAL: &str = "set_office_production_goal";
const SET_OFFICE_BILLING_CONFIG: &str = "set_office_billing_config";
const OFFICE_BILLING_CONFIG: &str = "office_billing_config";
const SET_IDLE_LOCK_MINUTES: &str = "set_idle_lock_minutes";
const INSTALL: &str = "install";
const INSTALL_KEY: &str = "install";
const DENTIST_TEMPLATE: &str = "dds";
const PRACTICE_TABLE: &str = "practice";
const BUILDING_TABLE: &str = "building";
const OFFICE_TABLE: &str = "office";
const USER_TABLE: &str = "user";
const OPERATORY_TABLE: &str = "operatory";
const PROVIDER_TABLE: &str = "provider";
const APPOINTMENT_TYPE_TABLE: &str = "appointment_type";
const BOOKING_MINUTE_STEP: i64 = 5;
const SETUP: Access = Access {
    permission: Permission::SetupOffice,
    office_id: None,
};
const CATALOG: Access = Access {
    permission: Permission::SetupCatalog,
    office_id: None,
};
const MANAGE_USERS: Access = Access {
    permission: Permission::UsersManage,
    office_id: None,
};
const SECURITY_ADMIN: Access = Access {
    permission: Permission::SecurityAdmin,
    office_id: None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupError {
    UnknownOperatory,
    UnknownProvider,
    UnknownAppointmentType,
    UnknownProcedureCode,
    UnknownOffice,
    GoalNotPositive,
    MinutesNotPositiveMultipleOfFive,
    ExamMinutesWithoutHygienist,
    UnknownUser,
    UserAlreadyLinked,
    TerminatedProvider,
    LabNeedsName,
    LabTurnaroundOutOfRange,
    HolidayNeedsName,
    HolidayNotFound,
    ClosureNeedsName,
    ClosureInPast,
    ClosureExists,
    IdleLockOutOfRange,
    InvalidBillingNpi,
    BlankTaxId,
    UnknownFeeSchedule,
    InvalidTravelMinutes,
}

impl SetupError {
    pub fn code(self) -> &'static str {
        match self {
            SetupError::UnknownOperatory => "unknown_operatory",
            SetupError::UnknownProvider => "unknown_provider",
            SetupError::UnknownAppointmentType => "unknown_appointment_type",
            SetupError::UnknownProcedureCode => "unknown_procedure_code",
            SetupError::UnknownOffice => "unknown_office",
            SetupError::GoalNotPositive => "goal_not_positive",
            SetupError::MinutesNotPositiveMultipleOfFive => "minutes_not_positive_multiple_of_five",
            SetupError::ExamMinutesWithoutHygienist => "exam_minutes_without_hygienist",
            SetupError::UnknownUser => "unknown_user",
            SetupError::UserAlreadyLinked => "user_already_linked",
            SetupError::TerminatedProvider => "terminated_provider",
            SetupError::LabNeedsName => "lab_needs_name",
            SetupError::LabTurnaroundOutOfRange => "lab_turnaround_out_of_range",
            SetupError::HolidayNeedsName => "holiday_needs_name",
            SetupError::HolidayNotFound => "holiday_not_found",
            SetupError::ClosureNeedsName => "closure_needs_name",
            SetupError::ClosureInPast => "closure_in_past",
            SetupError::ClosureExists => "closure_exists",
            SetupError::IdleLockOutOfRange => "idle_lock_out_of_range",
            SetupError::InvalidBillingNpi => "invalid_billing_npi",
            SetupError::BlankTaxId => "blank_tax_id",
            SetupError::UnknownFeeSchedule => "unknown_fee_schedule",
            SetupError::InvalidTravelMinutes => "invalid_travel_minutes",
        }
    }

    pub fn sentence(self) -> &'static str {
        match self {
            SetupError::UnknownOperatory => "No such operatory.",
            SetupError::UnknownProvider => "No such provider.",
            SetupError::UnknownAppointmentType => "No such appointment type.",
            SetupError::UnknownProcedureCode => "No such procedure code.",
            SetupError::UnknownOffice => "No such office.",
            SetupError::GoalNotPositive => "A production goal must be more than zero cents.",
            SetupError::MinutesNotPositiveMultipleOfFive => {
                "Minutes must be a positive multiple of 5."
            }
            SetupError::ExamMinutesWithoutHygienist => "Exam minutes require a hygienist role.",
            SetupError::UnknownUser => "No such user.",
            SetupError::UserAlreadyLinked => "That user is already linked to another provider.",
            SetupError::TerminatedProvider => "That provider is no longer active.",
            SetupError::LabNeedsName => "Enter the name of the lab.",
            SetupError::LabTurnaroundOutOfRange => "Turnaround must be 1 to 60 business days.",
            SetupError::HolidayNeedsName => "Enter the name of the holiday.",
            SetupError::HolidayNotFound => "That date is not a holiday.",
            SetupError::ClosureNeedsName => "Enter why the office is closed.",
            SetupError::ClosureInPast => "Pick today or a later day.",
            SetupError::ClosureExists => "That day is already closed.",
            SetupError::IdleLockOutOfRange => "The idle lock must be between 1 and 30 minutes.",
            SetupError::InvalidBillingNpi => "Billing NPI must be exactly 10 digits.",
            SetupError::BlankTaxId => "Tax ID cannot be blank.",
            SetupError::UnknownFeeSchedule => "No such fee schedule.",
            SetupError::InvalidTravelMinutes => {
                "Inter-office travel minutes must be between 0 and 480."
            }
        }
    }
}

crate::commands::command_error_impl!(direct: SetupError => Setup);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Termination {
    Cleared,
    Today,
    On(NaiveDate),
}

impl Termination {
    fn last_day(self, db: &Db, office_id: &str) -> Result<Option<String>, ZoneError> {
        match self {
            Termination::Cleared => Ok(None),
            Termination::Today => {
                local_time::local_today(db, office_id).map(|day| Some(date_text(day)))
            }
            Termination::On(day) => Ok(Some(date_text(day))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "OperatoryKindPayload")]
pub enum OperatoryKind {
    Chair,
    NoteLane,
}

impl OperatoryKind {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "chair" => Some(OperatoryKind::Chair),
            "note_lane" => Some(OperatoryKind::NoteLane),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            OperatoryKind::Chair => "chair",
            OperatoryKind::NoteLane => "note_lane",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderRole {
    Dentist,
    Hygienist,
}

impl ProviderRole {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "dentist" => Some(ProviderRole::Dentist),
            "hygienist" => Some(ProviderRole::Hygienist),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            ProviderRole::Dentist => "dentist",
            ProviderRole::Hygienist => "hygienist",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewPractice<'a> {
    pub name: &'a str,
    pub timezone: &'a str,
    pub billing_npi: Option<&'a str>,
    pub tax_id: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewBuilding<'a> {
    pub street: &'a str,
    pub city: &'a str,
    pub region: &'a str,
    pub postal_code: &'a str,
    pub timezone: &'a str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewOffice<'a> {
    pub practice_id: &'a str,
    pub building_id: &'a str,
    pub name: &'a str,
    pub sales_tax_bp: i64,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct NewUser<'a> {
    pub name: &'a str,
    pub login: Option<&'a str>,
    pub template_key: Option<&'a str>,
    pub office_id: Option<&'a str>,
    pub password: Option<&'a str>,
}

impl fmt::Debug for NewUser<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewUser")
            .field("name", &self.name)
            .field("login", &self.login)
            .field("template_key", &self.template_key)
            .field("office_id", &self.office_id)
            .field("password", &"<redacted>")
            .finish()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct NewInstallation<'a> {
    pub practice_name: &'a str,
    pub building: NewBuilding<'a>,
    pub office_name: &'a str,
    pub owner_name: &'a str,
    pub login: &'a str,
    pub password: &'a str,
    pub also_dentist: bool,
    pub billing_npi: Option<&'a str>,
    pub tax_id: Option<&'a str>,
}

impl fmt::Debug for NewInstallation<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewInstallation")
            .field("practice_name", &self.practice_name)
            .field("building", &self.building)
            .field("office_name", &self.office_name)
            .field("owner_name", &self.owner_name)
            .field("login", &self.login)
            .field("password", &"<redacted>")
            .field("also_dentist", &self.also_dentist)
            .field("billing_npi", &self.billing_npi)
            .field("tax_id", &self.tax_id)
            .finish()
    }
}

pub fn create_building(
    db: &Db,
    request: &CommandRequest,
    building: &NewBuilding,
) -> Result<String, CommandError> {
    commands::run(db, CREATE_BUILDING, request, SETUP, |db, _command_id| {
        insert_building(db, building)
    })
}

pub fn create_office(
    db: &Db,
    request: &CommandRequest,
    office: &NewOffice,
) -> Result<String, CommandError> {
    commands::run(db, CREATE_OFFICE, request, SETUP, |db, _command_id| {
        insert_office(db, office)
    })
}

pub fn install_file(
    path: &Path,
    clock: Clock,
    installation: &NewInstallation,
) -> Result<String, CommandError> {
    let db = Db::create_prakari_file(path, clock)?;
    let installed = install(&db, installation);
    drop(db);
    if installed.is_err() {
        let _ = std::fs::remove_file(path);
    }
    installed
}

pub fn install(db: &Db, installation: &NewInstallation) -> Result<String, CommandError> {
    commands::run_as_system(
        db,
        INSTALL,
        INSTALL_KEY,
        &installation_hash(installation),
        |db, request, command_id| -> Result<String, CommandError> {
            if access::human_user_exists(db)? {
                return Err(AccessError::HumanUserExists.into());
            }
            local_time::parse_zone(installation.building.timezone)?;
            let practice_id = insert_practice(
                db,
                &NewPractice {
                    name: installation.practice_name,
                    timezone: installation.building.timezone,
                    billing_npi: installation.billing_npi,
                    tax_id: installation.tax_id,
                },
            )?;
            insert_chart_of_accounts(db, &practice_id)?;
            let building_id = insert_building(db, &installation.building)?;
            let office_id = insert_office(
                db,
                &NewOffice {
                    practice_id: &practice_id,
                    building_id: &building_id,
                    name: installation.office_name,
                    sales_tax_bp: 0,
                },
            )?;
            let user_id = insert_first_owner(db, installation)?;
            for (table, id) in [
                (PRACTICE_TABLE, &practice_id),
                (BUILDING_TABLE, &building_id),
                (OFFICE_TABLE, &office_id),
                (USER_TABLE, &user_id),
            ] {
                commands::audit_success(db, request, INSTALL, table, id, None, command_id)?;
            }
            Ok(user_id)
        },
    )
}

fn installation_hash(installation: &NewInstallation) -> String {
    let building = installation.building;
    let fields = [
        installation.practice_name,
        building.street,
        building.city,
        building.region,
        building.postal_code,
        building.timezone,
        installation.office_name,
        installation.owner_name,
        installation.login,
        &first_owner_templates(installation).join(","),
    ];
    sha256_hex(format!("{INSTALL_KEY}\n{}", fields.join("\n")).as_bytes())
}

fn first_owner_templates(installation: &NewInstallation) -> Vec<&'static str> {
    let mut templates = vec![OWNER_TEMPLATE];
    if installation.also_dentist {
        templates.push(DENTIST_TEMPLATE);
    }
    templates
}

fn insert_first_owner(db: &Db, installation: &NewInstallation) -> Result<String, CommandError> {
    let login = credentials::normalized_login(installation.login);
    if login.is_empty() {
        return Err(CredentialError::EmptyLogin.into());
    }
    let user_id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO user (id, name, login) VALUES (?1, ?2, ?3)",
        params![user_id, installation.owner_name, login],
    )?;
    credentials::store_credential(db, &user_id, installation.password)?;
    for template_key in first_owner_templates(installation) {
        let role =
            access::role_for_template(db, template_key)?.ok_or(CredentialError::UnknownTemplate)?;
        access::insert_assignment(db, &user_id, &role, None)?;
    }
    Ok(user_id)
}

fn insert_practice(db: &Db, practice: &NewPractice) -> Result<String, ZoneError> {
    local_time::parse_zone(practice.timezone)?;
    let id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO practice (id, name, timezone, billing_npi, tax_id) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            id,
            practice.name,
            practice.timezone,
            practice.billing_npi,
            practice.tax_id
        ],
    )?;
    Ok(id)
}

const CHART_OF_ACCOUNTS: [(&str, &str); 11] = [
    ("accounts_receivable", "Accounts receivable"),
    ("undeposited_funds", "Undeposited funds"),
    ("bank", "Bank"),
    ("production", "Production"),
    ("fee_income", "Fee income"),
    ("contractual_write_off", "Contractual write-off"),
    ("discount", "Discount"),
    ("sales_tax_payable", "Sales tax payable"),
    ("patient_credit", "Patient credit"),
    ("unapplied_payer_funds", "Unapplied payer funds"),
    ("opening_balance_equity", "Opening balance equity"),
];

pub(crate) fn insert_chart_of_accounts(db: &Db, practice_id: &str) -> rusqlite::Result<()> {
    for (role, name) in CHART_OF_ACCOUNTS {
        db.conn().execute(
            "INSERT INTO account (id, practice_id, role, name) VALUES (?1, ?2, ?3, ?4)",
            params![new_ulid(db)?, practice_id, role, name],
        )?;
    }
    Ok(())
}

fn insert_building(db: &Db, building: &NewBuilding) -> rusqlite::Result<String> {
    let id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO building (id, street, city, region, postal_code, timezone) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            id,
            building.street,
            building.city,
            building.region,
            building.postal_code,
            building.timezone,
        ],
    )?;
    Ok(id)
}

fn insert_office(db: &Db, office: &NewOffice) -> rusqlite::Result<String> {
    let id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO office (id, practice_id, building_id, name, sales_tax_bp) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            id,
            office.practice_id,
            office.building_id,
            office.name,
            office.sales_tax_bp,
        ],
    )?;
    Ok(id)
}

pub fn create_user(
    db: &Db,
    request: &CommandRequest,
    user: &NewUser,
) -> Result<String, CommandError> {
    commands::run_refusable(
        db,
        CREATE_USER,
        request,
        MANAGE_USERS,
        None,
        |db, command_id| -> Result<String, CommandError> {
            let template_key = user.template_key.ok_or(AccessError::RoleRequired)?;
            let login = user.login.map(credentials::normalized_login);
            if login == Some("") {
                return Err(CredentialError::EmptyLogin.into());
            }
            if user.password.is_some() && login.is_none() {
                return Err(CredentialError::PasswordWithoutLogin.into());
            }
            if let Some(login) = login {
                credentials::require_login_free(db, login)?;
            }
            let id = new_ulid(db)?;
            db.conn().execute(
                "INSERT INTO user (id, name, login) VALUES (?1, ?2, ?3)",
                params![id, user.name, login],
            )?;
            let role = access::role_for_template(db, template_key)?
                .ok_or(CredentialError::UnknownTemplate)?;
            access::grant_role(db, request.user_id, &id, &role, user.office_id)?;
            if let Some(password) = user.password {
                credentials::store_credential(db, &id, password)?;
            }
            commands::audit_success(db, request, CREATE_USER, USER_TABLE, &id, None, command_id)?;
            Ok(id)
        },
    )
}

pub fn set_operatory_hidden(
    db: &Db,
    request: &CommandRequest,
    operatory_id: &str,
    termination: Termination,
) -> Result<String, CommandError> {
    update_operatory(
        db,
        request,
        SET_OPERATORY_HIDDEN,
        operatory_id,
        "terminated_on",
        |db, office_id| Ok(termination.last_day(db, office_id)?),
    )
}

pub fn set_operatory_kind(
    db: &Db,
    request: &CommandRequest,
    operatory_id: &str,
    kind: OperatoryKind,
) -> Result<String, CommandError> {
    update_operatory(
        db,
        request,
        SET_OPERATORY_KIND,
        operatory_id,
        "kind",
        |_, _| Ok(Some(kind.as_str().to_string())),
    )
}

fn update_operatory(
    db: &Db,
    request: &CommandRequest,
    operation: &str,
    operatory_id: &str,
    column: &str,
    value: impl FnOnce(&Db, &str) -> Result<Option<String>, CommandError>,
) -> Result<String, CommandError> {
    let office_id: Option<String> = db
        .conn()
        .query_row(
            "SELECT office_id FROM operatory WHERE id = ?1",
            [operatory_id],
            |row| row.get(0),
        )
        .optional()?;
    let access = Access {
        permission: Permission::SetupOffice,
        office_id: office_id.as_deref(),
    };
    commands::run_refusable(
        db,
        operation,
        request,
        access,
        None,
        |db, command_id| -> Result<String, CommandError> {
            let office_id = office_id.as_deref().ok_or(SetupError::UnknownOperatory)?;
            let changed = db.conn().execute(
                &format!("UPDATE operatory SET {column} = ?1 WHERE id = ?2"),
                params![value(db, office_id)?, operatory_id],
            )?;
            if changed == 0 {
                return Err(SetupError::UnknownOperatory.into());
            }
            commands::audit_success(
                db,
                request,
                operation,
                OPERATORY_TABLE,
                operatory_id,
                None,
                command_id,
            )?;
            Ok(operatory_id.to_string())
        },
    )
}

pub fn set_provider_hidden(
    db: &Db,
    request: &CommandRequest,
    provider_id: &str,
    termination: Termination,
) -> Result<String, CommandError> {
    let office_ids = provider_offices(db, provider_id)?;
    commands::run_refusable_at_offices(
        db,
        SET_PROVIDER_HIDDEN,
        request,
        Permission::SetupOffice,
        &office_ids,
        None,
        |db, command_id| -> Result<String, CommandError> {
            let office_id =
                provider_zone_office(db, provider_id)?.ok_or(SetupError::UnknownProvider)?;
            let changed = db.conn().execute(
                "UPDATE provider SET terminated_on = ?1 WHERE id = ?2",
                params![termination.last_day(db, &office_id)?, provider_id],
            )?;
            if changed == 0 {
                return Err(SetupError::UnknownProvider.into());
            }
            commands::audit_success(
                db,
                request,
                SET_PROVIDER_HIDDEN,
                PROVIDER_TABLE,
                provider_id,
                None,
                command_id,
            )?;
            Ok(provider_id.to_string())
        },
    )
}

pub fn set_provider_role(
    db: &Db,
    request: &CommandRequest,
    provider_id: &str,
    role: Option<ProviderRole>,
) -> Result<String, CommandError> {
    let office_ids = provider_offices(db, provider_id)?;
    commands::run_refusable_at_offices(
        db,
        SET_PROVIDER_ROLE,
        request,
        Permission::SetupOffice,
        &office_ids,
        None,
        |db, command_id| -> Result<String, CommandError> {
            let found: Option<i64> = db
                .conn()
                .query_row(
                    "SELECT 1 FROM provider WHERE id = ?1",
                    [provider_id],
                    |row| row.get(0),
                )
                .optional()?;
            if found.is_none() {
                return Err(SetupError::UnknownProvider.into());
            }
            db.conn().execute(
                "UPDATE provider SET provider_role = ?1 WHERE id = ?2",
                params![role.map(ProviderRole::as_str), provider_id],
            )?;
            commands::audit_success(
                db,
                request,
                SET_PROVIDER_ROLE,
                PROVIDER_TABLE,
                provider_id,
                None,
                command_id,
            )?;
            Ok(provider_id.to_string())
        },
    )
}

pub fn set_provider_user(
    db: &Db,
    request: &CommandRequest,
    provider_id: &str,
    user_id: Option<&str>,
) -> Result<String, CommandError> {
    let office_ids = provider_offices(db, provider_id)?;
    commands::run_refusable_at_offices(
        db,
        SET_PROVIDER_USER,
        request,
        Permission::SetupOffice,
        &office_ids,
        None,
        |db, command_id| -> Result<String, CommandError> {
            let Some(provider) = provider_service(db, provider_id)? else {
                return Err(SetupError::UnknownProvider.into());
            };
            if let Some(user_id) = user_id {
                if !provider_in_service(db, provider_id, provider.terminated_on)? {
                    return Err(SetupError::TerminatedProvider.into());
                }
                require_user(db, user_id)?;
                if provider_id_for_user(db, user_id)?.is_some_and(|linked| linked != provider_id) {
                    return Err(SetupError::UserAlreadyLinked.into());
                }
            }
            db.conn().execute(
                "UPDATE provider SET user_id = ?1 WHERE id = ?2",
                params![user_id, provider_id],
            )?;
            commands::audit_success(
                db,
                request,
                SET_PROVIDER_USER,
                PROVIDER_TABLE,
                provider_id,
                None,
                command_id,
            )?;
            Ok(provider_id.to_string())
        },
    )
}

pub fn set_appointment_type_booking(
    db: &Db,
    request: &CommandRequest,
    appointment_type_id: &str,
    role: Option<ProviderRole>,
    default_minutes: Option<i64>,
    exam_minutes: Option<i64>,
) -> Result<String, CommandError> {
    commands::run_refusable(
        db,
        SET_APPOINTMENT_TYPE_BOOKING,
        request,
        CATALOG,
        None,
        |db, command_id| -> Result<String, CommandError> {
            require_appointment_type(db, appointment_type_id)?;
            require_booking_minutes(default_minutes)?;
            require_booking_minutes(exam_minutes)?;
            if exam_minutes.is_some() && role != Some(ProviderRole::Hygienist) {
                return Err(SetupError::ExamMinutesWithoutHygienist.into());
            }
            db.conn().execute(
                "UPDATE appointment_type \
                 SET provider_role = ?1, default_minutes = ?2, exam_minutes = ?3 \
                 WHERE id = ?4",
                params![
                    role.map(ProviderRole::as_str),
                    default_minutes,
                    exam_minutes,
                    appointment_type_id
                ],
            )?;
            commands::audit_success(
                db,
                request,
                SET_APPOINTMENT_TYPE_BOOKING,
                APPOINTMENT_TYPE_TABLE,
                appointment_type_id,
                None,
                command_id,
            )?;
            Ok(appointment_type_id.to_string())
        },
    )
}

pub fn set_appointment_type_emergency(
    db: &Db,
    request: &CommandRequest,
    appointment_type_id: &str,
    is_emergency: bool,
) -> Result<String, CommandError> {
    commands::run_refusable(
        db,
        SET_APPOINTMENT_TYPE_EMERGENCY,
        request,
        CATALOG,
        None,
        |db, command_id| -> Result<String, CommandError> {
            require_appointment_type(db, appointment_type_id)?;
            db.conn().execute(
                "UPDATE appointment_type SET is_emergency = ?1 WHERE id = ?2",
                params![i64::from(is_emergency), appointment_type_id],
            )?;
            commands::audit_success(
                db,
                request,
                SET_APPOINTMENT_TYPE_EMERGENCY,
                APPOINTMENT_TYPE_TABLE,
                appointment_type_id,
                None,
                command_id,
            )?;
            Ok(appointment_type_id.to_string())
        },
    )
}

pub fn set_appointment_type_procedure_code(
    db: &Db,
    request: &CommandRequest,
    appointment_type_id: &str,
    procedure_code_id: Option<&str>,
) -> Result<String, CommandError> {
    commands::run_refusable(
        db,
        SET_APPOINTMENT_TYPE_PROCEDURE_CODE,
        request,
        CATALOG,
        None,
        |db, command_id| -> Result<String, CommandError> {
            let practice_id = require_appointment_type_practice(db, appointment_type_id)?;
            if let Some(code_id) = procedure_code_id {
                require_procedure_code(db, &practice_id, code_id)?;
            }
            db.conn().execute(
                "UPDATE appointment_type SET procedure_code_id = ?1 WHERE id = ?2",
                params![procedure_code_id, appointment_type_id],
            )?;
            commands::audit_success(
                db,
                request,
                SET_APPOINTMENT_TYPE_PROCEDURE_CODE,
                APPOINTMENT_TYPE_TABLE,
                appointment_type_id,
                None,
                command_id,
            )?;
            Ok(appointment_type_id.to_string())
        },
    )
}

pub fn set_appointment_type_operatory(
    db: &Db,
    request: &CommandRequest,
    appointment_type_id: &str,
    operatory_id: &str,
    allowed: bool,
) -> Result<String, CommandError> {
    commands::run_refusable(
        db,
        SET_APPOINTMENT_TYPE_OPERATORY,
        request,
        CATALOG,
        None,
        |db, command_id| -> Result<String, CommandError> {
            let practice_id = require_appointment_type_practice(db, appointment_type_id)?;
            require_chair_of_practice(db, &practice_id, operatory_id)?;
            let sql = if allowed {
                "INSERT OR IGNORE INTO appointment_type_operatory (appointment_type_id, operatory_id) \
                 VALUES (?1, ?2)"
            } else {
                "DELETE FROM appointment_type_operatory \
                 WHERE appointment_type_id = ?1 AND operatory_id = ?2"
            };
            db.conn()
                .execute(sql, params![appointment_type_id, operatory_id])?;
            commands::audit_success(
                db,
                request,
                SET_APPOINTMENT_TYPE_OPERATORY,
                APPOINTMENT_TYPE_TABLE,
                appointment_type_id,
                None,
                command_id,
            )?;
            Ok(appointment_type_id.to_string())
        },
    )
}

fn require_chair_of_practice(
    db: &Db,
    practice_id: &str,
    operatory_id: &str,
) -> Result<(), CommandError> {
    let found: Option<i64> = db
        .conn()
        .query_row(
            "SELECT 1 FROM operatory JOIN office ON office.id = operatory.office_id \
             WHERE operatory.id = ?1 AND operatory.kind = 'chair' AND office.practice_id = ?2",
            params![operatory_id, practice_id],
            |row| row.get(0),
        )
        .optional()?;
    if found.is_none() {
        return Err(SetupError::UnknownOperatory.into());
    }
    Ok(())
}

pub fn set_office_production_goal(
    db: &Db,
    request: &CommandRequest,
    office_id: &str,
    goal_cents: Option<i64>,
) -> Result<String, CommandError> {
    commands::run_refusable(
        db,
        SET_OFFICE_PRODUCTION_GOAL,
        request,
        CATALOG,
        None,
        |db, command_id| -> Result<String, CommandError> {
            require_office(db, office_id)?;
            if matches!(goal_cents, Some(cents) if cents <= 0) {
                return Err(SetupError::GoalNotPositive.into());
            }
            db.conn().execute(
                "UPDATE office SET daily_production_goal_cents = ?1 WHERE id = ?2",
                params![goal_cents, office_id],
            )?;
            commands::audit_success(
                db,
                request,
                SET_OFFICE_PRODUCTION_GOAL,
                OFFICE_TABLE,
                office_id,
                None,
                command_id,
            )?;
            Ok(office_id.to_string())
        },
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OfficeBillingConfig<'a> {
    pub billing_npi: Option<&'a str>,
    pub tax_id: Option<&'a str>,
    pub default_fee_schedule_id: Option<&'a str>,
    pub require_inter_office_travel_minutes: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfficeBillingSummary {
    pub office_id: String,
    pub office_name: String,
    pub billing_npi: Option<String>,
    pub tax_id: Option<String>,
    pub default_fee_schedule_id: Option<String>,
    pub require_inter_office_travel_minutes: Option<i64>,
}

pub fn set_office_billing_config(
    db: &Db,
    request: &CommandRequest,
    office_id: &str,
    config: &OfficeBillingConfig<'_>,
) -> Result<OfficeBillingSummary, CommandError> {
    commands::run_refusable(
        db,
        SET_OFFICE_BILLING_CONFIG,
        request,
        Access {
            permission: Permission::SetupOffice,
            office_id: Some(office_id),
        },
        None,
        |db, command_id| -> Result<String, CommandError> {
            require_office(db, office_id)?;
            let clean_npi = match config.billing_npi {
                Some(raw) => {
                    let trimmed = raw.trim();
                    if trimmed.len() != 10 || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
                        return Err(SetupError::InvalidBillingNpi.into());
                    }
                    Some(trimmed)
                }
                None => None,
            };
            let clean_tax = match config.tax_id {
                Some(raw) => {
                    let trimmed = raw.trim();
                    if trimmed.is_empty() {
                        return Err(SetupError::BlankTaxId.into());
                    }
                    Some(trimmed)
                }
                None => None,
            };
            if let Some(schedule_id) = config.default_fee_schedule_id {
                let exists: bool = db.conn().query_row(
                    "SELECT EXISTS(SELECT 1 FROM fee_schedule WHERE id = ?1)",
                    [schedule_id],
                    |row| row.get(0),
                )?;
                if !exists {
                    return Err(SetupError::UnknownFeeSchedule.into());
                }
            }
            if let Some(minutes) = config.require_inter_office_travel_minutes
                && !(0..=480).contains(&minutes)
            {
                return Err(SetupError::InvalidTravelMinutes.into());
            }
            db.conn().execute(
                "UPDATE office \
                 SET billing_npi = ?1, tax_id = ?2, default_fee_schedule_id = ?3, \
                     require_inter_office_travel_minutes = ?4 \
                 WHERE id = ?5",
                params![
                    clean_npi,
                    clean_tax,
                    config.default_fee_schedule_id,
                    config.require_inter_office_travel_minutes,
                    office_id,
                ],
            )?;
            commands::audit_success(
                db,
                request,
                SET_OFFICE_BILLING_CONFIG,
                OFFICE_TABLE,
                office_id,
                None,
                command_id,
            )?;
            Ok(office_id.to_string())
        },
    )?;
    load_office_billing_summary(db, office_id)?.ok_or_else(|| SetupError::UnknownOffice.into())
}

pub fn office_billing_config(
    db: &Db,
    reader: &Reader,
    office_id: &str,
) -> Result<Option<OfficeBillingSummary>, CommandError> {
    commands::read(
        db,
        reader,
        OFFICE_BILLING_CONFIG,
        Access {
            permission: Permission::SetupOffice,
            office_id: Some(office_id),
        },
        ReadTarget::Scope {
            table: OFFICE_TABLE,
            id: office_id,
        },
        |db| load_office_billing_summary(db, office_id),
    )
}

fn load_office_billing_summary(
    db: &Db,
    office_id: &str,
) -> rusqlite::Result<Option<OfficeBillingSummary>> {
    db.conn()
        .query_row(
            "SELECT id, name, billing_npi, tax_id, default_fee_schedule_id, \
                    require_inter_office_travel_minutes \
             FROM office WHERE id = ?1",
            [office_id],
            |row| {
                Ok(OfficeBillingSummary {
                    office_id: row.get(0)?,
                    office_name: row.get(1)?,
                    billing_npi: row.get(2)?,
                    tax_id: row.get(3)?,
                    default_fee_schedule_id: row.get(4)?,
                    require_inter_office_travel_minutes: row.get(5)?,
                })
            },
        )
        .optional()
}

fn require_office(db: &Db, office_id: &str) -> Result<(), CommandError> {
    let found: Option<i64> = db
        .conn()
        .query_row("SELECT 1 FROM office WHERE id = ?1", [office_id], |row| {
            row.get(0)
        })
        .optional()?;
    if found.is_none() {
        return Err(SetupError::UnknownOffice.into());
    }
    Ok(())
}

fn require_appointment_type(db: &Db, appointment_type_id: &str) -> Result<(), CommandError> {
    require_appointment_type_practice(db, appointment_type_id).map(|_| ())
}

fn require_appointment_type_practice(
    db: &Db,
    appointment_type_id: &str,
) -> Result<String, CommandError> {
    appointment_type_practice_id(db, appointment_type_id)?
        .ok_or_else(|| SetupError::UnknownAppointmentType.into())
}

fn require_procedure_code(
    db: &Db,
    practice_id: &str,
    procedure_code_id: &str,
) -> Result<(), CommandError> {
    if procedure_code_id.is_empty() {
        return Err(SetupError::UnknownProcedureCode.into());
    }
    let found: Option<i64> = db
        .conn()
        .query_row(
            "SELECT 1 FROM procedurecode WHERE id = ?1 AND practice_id = ?2",
            params![procedure_code_id, practice_id],
            |row| row.get(0),
        )
        .optional()?;
    if found.is_none() {
        return Err(SetupError::UnknownProcedureCode.into());
    }
    Ok(())
}

pub fn appointment_type_practice_id(
    db: &Db,
    appointment_type_id: &str,
) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT practice_id FROM appointment_type WHERE id = ?1",
            [appointment_type_id],
            |row| row.get(0),
        )
        .optional()
}

fn require_booking_minutes(minutes: Option<i64>) -> Result<(), CommandError> {
    match minutes {
        Some(minutes) if !booking_minutes_allowed(minutes) => {
            Err(SetupError::MinutesNotPositiveMultipleOfFive.into())
        }
        _ => Ok(()),
    }
}

fn booking_minutes_allowed(minutes: i64) -> bool {
    minutes > 0 && minutes % BOOKING_MINUTE_STEP == 0
}

pub fn operatory_ids_named(db: &Db, name: &str) -> rusqlite::Result<Vec<String>> {
    ids_named(db, OPERATORY_TABLE, name)
}

pub fn appointment_type_ids_named(db: &Db, name: &str) -> rusqlite::Result<Vec<String>> {
    ids_named(db, APPOINTMENT_TYPE_TABLE, name)
}

pub fn provider_ids_named(db: &Db, name: &str) -> rusqlite::Result<Vec<String>> {
    ids_named(db, PROVIDER_TABLE, name)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedProvider {
    pub id: String,
    pub name: String,
}

pub fn provider_for_user(
    db: &Db,
    user_id: &str,
    office_id: &str,
    on: NaiveDate,
) -> rusqlite::Result<Option<LinkedProvider>> {
    let linked = db
        .conn()
        .query_row(
            "SELECT id, name, terminated_on FROM provider WHERE user_id = ?1",
            [user_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<SqlDate>>(2)?.map(|day| day.0),
                ))
            },
        )
        .optional()?;
    let Some((id, name, terminated_on)) = linked else {
        return Ok(None);
    };
    if !in_service_on(terminated_on, on) || !active_in_office(db, &id, office_id, on)? {
        return Ok(None);
    }
    Ok(Some(LinkedProvider { id, name }))
}

struct ProviderService {
    terminated_on: Option<NaiveDate>,
}

fn provider_service(db: &Db, provider_id: &str) -> rusqlite::Result<Option<ProviderService>> {
    db.conn()
        .query_row(
            "SELECT terminated_on FROM provider WHERE id = ?1",
            [provider_id],
            |row| {
                Ok(ProviderService {
                    terminated_on: row.get::<_, Option<SqlDate>>(0)?.map(|day| day.0),
                })
            },
        )
        .optional()
}

fn require_user(db: &Db, user_id: &str) -> Result<(), CommandError> {
    let found: Option<i64> = db
        .conn()
        .query_row("SELECT 1 FROM user WHERE id = ?1", [user_id], |row| {
            row.get(0)
        })
        .optional()?;
    if found.is_none() {
        return Err(SetupError::UnknownUser.into());
    }
    Ok(())
}

fn provider_id_for_user(db: &Db, user_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT id FROM provider WHERE user_id = ?1",
            [user_id],
            |row| row.get(0),
        )
        .optional()
}

fn active_in_office(
    db: &Db,
    provider_id: &str,
    office_id: &str,
    on: NaiveDate,
) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM provider_office \
         WHERE provider_id = ?1 AND office_id = ?2 \
           AND effective_from <= ?3 AND (effective_to IS NULL OR ?3 < effective_to))",
        params![provider_id, office_id, SqlDate(on)],
        |row| row.get(0),
    )
}

fn in_service_on(terminated_on: Option<NaiveDate>, on: NaiveDate) -> bool {
    terminated_on.is_none_or(|last_day| on <= last_day)
}

fn provider_in_service(
    db: &Db,
    provider_id: &str,
    terminated_on: Option<NaiveDate>,
) -> Result<bool, ZoneError> {
    let Some(last_day) = terminated_on else {
        return Ok(true);
    };
    let Some(office_id) = provider_zone_office(db, provider_id)? else {
        return Ok(false);
    };
    Ok(in_service_on(
        Some(last_day),
        local_time::local_today(db, &office_id)?,
    ))
}

fn ids_named(db: &Db, table: &str, name: &str) -> rusqlite::Result<Vec<String>> {
    let mut statement = db.conn().prepare(&format!(
        "SELECT id FROM {table} WHERE name = ?1 ORDER BY id"
    ))?;
    statement.query_map([name], |row| row.get(0))?.collect()
}

fn provider_zone_office(db: &Db, provider_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT office.id FROM office \
             WHERE office.practice_id = (SELECT practice_id FROM provider WHERE id = ?1) \
             ORDER BY office.id IN (SELECT office_id FROM provider_office WHERE provider_id = ?1) DESC, \
                      office.id \
             LIMIT 1",
            [provider_id],
            |row| row.get(0),
        )
        .optional()
}

fn provider_offices(db: &Db, provider_id: &str) -> rusqlite::Result<Vec<String>> {
    let mut statement = db.conn().prepare(
        "SELECT DISTINCT office_id FROM provider_office WHERE provider_id = ?1 ORDER BY office_id",
    )?;
    statement
        .query_map([provider_id], |row| row.get(0))?
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfficeSummary {
    pub id: String,
    pub name: String,
    pub timezone: String,
}

pub fn idle_lock_minutes(db: &Db) -> rusqlite::Result<i64> {
    Ok(db
        .conn()
        .query_row(
            "SELECT idle_lock_minutes FROM practice LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or(DEFAULT_IDLE_LOCK_MINUTES))
}

pub fn set_idle_lock_minutes(
    db: &Db,
    request: &CommandRequest,
    minutes: i64,
) -> Result<String, CommandError> {
    commands::run_refusable(
        db,
        SET_IDLE_LOCK_MINUTES,
        request,
        SECURITY_ADMIN,
        None,
        |db, command_id| -> Result<String, CommandError> {
            if !(MIN_IDLE_LOCK_MINUTES..=MAX_IDLE_LOCK_MINUTES).contains(&minutes) {
                return Err(SetupError::IdleLockOutOfRange.into());
            }
            let (practice_id, prior): (String, i64) = db
                .conn()
                .query_row(
                    "SELECT id, idle_lock_minutes FROM practice LIMIT 1",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?
                .ok_or(ZoneError::UnknownPractice)?;
            db.conn().execute(
                "UPDATE practice SET idle_lock_minutes = ?1 WHERE id = ?2",
                params![minutes, practice_id],
            )?;
            let prior_text = prior.to_string();
            let new_text = minutes.to_string();
            commands::record_changes(
                db,
                command_id,
                &[Change::of(
                    "idle_lock_minutes",
                    Some(&prior_text),
                    Some(&new_text),
                )],
            )?;
            commands::audit_success(
                db,
                request,
                SET_IDLE_LOCK_MINUTES,
                PRACTICE_TABLE,
                &practice_id,
                None,
                command_id,
            )?;
            Ok(practice_id)
        },
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PracticeSummary {
    pub id: String,
    pub name: String,
    pub timezone: String,
    pub practice_today: NaiveDate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperatorySummary {
    pub id: String,
    pub office_id: String,
    pub name: String,
    pub kind: OperatoryKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfficeProviderSummary {
    pub id: String,
    pub name: String,
    pub role: Option<ProviderRole>,
}

pub fn practice_summary(db: &Db) -> Result<PracticeSummary, ZoneError> {
    let (id, name, timezone): (String, String, String) = db
        .conn()
        .query_row(
            "SELECT id, name, timezone FROM practice ORDER BY id LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?
        .ok_or(ZoneError::UnknownPractice)?;
    let practice_today = local_time::today_in_zone(db, &timezone)?;
    Ok(PracticeSummary {
        id,
        name,
        timezone,
        practice_today,
    })
}

pub fn list_office_operatories(
    db: &Db,
    office_id: &str,
) -> Result<Vec<OperatorySummary>, ZoneError> {
    let today = local_time::local_today(db, office_id)?;
    let mut statement = db.conn().prepare(
        "SELECT id, name, kind, terminated_on FROM operatory \
         WHERE office_id = ?1 \
         ORDER BY name, id",
    )?;
    let rows = statement
        .query_map([office_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<SqlDate>>(3)?.map(|day| day.0),
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows
        .into_iter()
        .filter(|(_, _, _, terminated_on)| in_service_on(*terminated_on, today))
        .map(|(id, name, kind_text, _)| OperatorySummary {
            id,
            office_id: office_id.to_string(),
            name,
            kind: OperatoryKind::parse(&kind_text).unwrap_or(OperatoryKind::Chair),
        })
        .collect())
}

pub fn list_office_providers(
    db: &Db,
    office_id: &str,
) -> Result<Vec<OfficeProviderSummary>, ZoneError> {
    let today = local_time::local_today(db, office_id)?;
    let mut statement = db.conn().prepare(
        "SELECT DISTINCT p.id, p.name, p.provider_role, p.terminated_on \
         FROM provider p \
         JOIN provider_office po ON po.provider_id = p.id \
         WHERE po.office_id = ?1 \
           AND po.effective_from <= ?2 \
           AND (po.effective_to IS NULL OR ?2 < po.effective_to) \
         ORDER BY p.name, p.id",
    )?;
    let rows = statement
        .query_map(params![office_id, SqlDate(today)], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<SqlDate>>(3)?.map(|day| day.0),
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut providers: Vec<OfficeProviderSummary> = rows
        .into_iter()
        .filter(|(_, _, _, terminated_on)| in_service_on(*terminated_on, today))
        .map(|(id, name, role, _)| OfficeProviderSummary {
            id,
            name,
            role: role.as_deref().and_then(ProviderRole::parse),
        })
        .collect();
    providers.sort_by_key(|provider| provider.role != Some(ProviderRole::Dentist));
    Ok(providers)
}

pub fn list_offices(db: &Db) -> rusqlite::Result<Vec<OfficeSummary>> {
    let mut statement = db.conn().prepare(
        "SELECT office.id, office.name, building.timezone FROM office \
         JOIN building ON building.id = office.building_id \
         ORDER BY office.name, office.id",
    )?;
    statement
        .query_map([], |row| {
            Ok(OfficeSummary {
                id: row.get(0)?,
                name: row.get(1)?,
                timezone: row.get(2)?,
            })
        })?
        .collect()
}
