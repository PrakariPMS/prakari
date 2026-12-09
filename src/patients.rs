use chrono::NaiveDate;
pub use prakari_rules::patient_record_lifecycle::{
    ACTIVE_RECORD_STATE, ENTERED_IN_ERROR_RECORD_STATE, MERGE_EVENT, MERGED_RECORD_STATE,
    PatientMergeCtx, PatientRecordAction, PatientRecordEvent, PatientRecordRefusal,
    PatientRecordState, allowed_actions, transition,
};
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};
use rusqlite::{OptionalExtension, params};

use crate::commands::{
    self, Change, CommandError, CommandRequest, ReadOutcome, ReadTarget, Reader,
};
use crate::communication::CommunicationChannel;
use crate::dates::{SqlDate, date_text};
use crate::db::{Db, SYSTEM_USER_ID};
use crate::ids::new_ulid;
use crate::lists::{self, NextVisit, RecallKind, ScheduleSight};
use crate::local_time;
use crate::outreach::OutreachReason;
pub use crate::patient_merge::{
    MERGE_PATIENTS, PREVIEW_PATIENT_MERGE, PatientMergeConflict, PatientMergeError,
    PatientMergePreview, PatientMergeRedirect, PatientMergeResult, PatientMergeSide,
    merge_patients, preview_patient_merge,
};
use crate::permissions::{self, Access, Permission};

pub const PEOPLE_SEARCH_DEFAULT_LIMIT: u32 = 20;
pub const PEOPLE_SEARCH_MAX_LIMIT: u32 = 50;

const CREATE_PERSON: &str = "create_person";
const CREATE_PATIENT: &str = "create_patient";
const SET_RESPONSIBLE_PARTY: &str = "set_responsible_party";
const SET_PERSON_DETAILS: &str = "set_person_details";
const SET_PERSON_SEX: &str = "set_person_sex";
const RECORD_PERSON_DECEASED: &str = "record_person_deceased";
const ADD_CONTACT_POINT: &str = "add_contact_point";
const END_CONTACT_POINT: &str = "end_contact_point";
const PERSON_CONTACT_POINTS: &str = "person_contact_points";
const SET_PROVIDER_OF_RECORD: &str = "set_provider_of_record";
const SET_TREATMENT_FOLLOW_UP_OWNER: &str = "set_treatment_follow_up_owner";
const SET_RECALL_PLAN: &str = "set_recall_plan";
const PERSON_DETAIL_FIELDS: [&str; 4] = ["preferred_name", "sex", "language", "interpreter_needed"];
const SEX_FIELD: &str = "sex";
const DECEASED_ON_FIELD: &str = "deceased_on";
const EFFECTIVE_TO_FIELD: &str = "effective_to";
const RECALL_PLAN_FIELDS: [&str; 3] = ["recall_interval_months", "recall_kind", "recall_from"];
const MIN_RECALL_MONTHS: u32 = 1;
const MAX_RECALL_MONTHS: u32 = 60;
const SEARCH_PEOPLE: &str = "search_people";
const SEARCH_PERSONS: &str = "search_persons";
const PATIENT_BY_ID: &str = "patient_by_id";
const RESPONSIBLE_PARTY_TABLE: &str = "responsible_party";
const CONTACT_POINT_TABLE: &str = "contact_point";
const RESPONSIBLE_PARTY_FIELD: &str = "responsible_party";
const PROVIDER_OF_RECORD_FIELD: &str = "provider_of_record_id";
const FOLLOW_UP_OWNER_FIELD: &str = "treatment_follow_up_user_id";
const PERSON_TABLE: &str = "person";
const PATIENT_TABLE: &str = "patient";
const OFFICE_CHART_ROLE: &str = "office";
const ACTIVE_STATE: &str = "active";
const EDIT: Access = Access {
    permission: Permission::PatientEdit,
    office_id: None,
};
const VIEW: Access = Access {
    permission: Permission::PatientView,
    office_id: None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewPerson<'a> {
    pub first_name: &'a str,
    pub last_name: &'a str,
    pub birth_date: Option<NaiveDate>,
    pub mobile_phone: Option<&'a str>,
    pub email: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewPatient<'a> {
    pub person_id: &'a str,
    pub practice_id: &'a str,
    pub home_office_id: &'a str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewResponsibleParty<'a> {
    pub patient_id: &'a str,
    pub person_id: &'a str,
    pub effective_from: NaiveDate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sex {
    Female,
    Male,
    Other,
}

impl Sex {
    pub fn as_str(self) -> &'static str {
        match self {
            Sex::Female => "female",
            Sex::Male => "male",
            Sex::Other => "other",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Sex::Female => "Female",
            Sex::Male => "Male",
            Sex::Other => "Other",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text {
            "female" => Some(Sex::Female),
            "male" => Some(Sex::Male),
            "other" => Some(Sex::Other),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PersonSex {
    Female,
    Male,
    Other,
    Unknown,
}

impl PersonSex {
    pub fn as_str(self) -> &'static str {
        match self {
            PersonSex::Female => "F",
            PersonSex::Male => "M",
            PersonSex::Other => "X",
            PersonSex::Unknown => "U",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text {
            "F" => Some(PersonSex::Female),
            "M" => Some(PersonSex::Male),
            "X" => Some(PersonSex::Other),
            "U" => Some(PersonSex::Unknown),
            _ => None,
        }
    }
}

impl ToSql for PersonSex {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(self.as_str().into())
    }
}

impl FromSql for PersonSex {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        value
            .as_str()
            .and_then(|text| Self::parse(text).ok_or(FromSqlError::InvalidType))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContactKind {
    Phone,
    Email,
    Address,
}

impl ContactKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ContactKind::Phone => "phone",
            ContactKind::Email => "email",
            ContactKind::Address => "address",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text {
            "phone" => Some(ContactKind::Phone),
            "email" => Some(ContactKind::Email),
            "address" => Some(ContactKind::Address),
            _ => None,
        }
    }
}

impl ToSql for ContactKind {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(self.as_str().into())
    }
}

impl FromSql for ContactKind {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        value
            .as_str()
            .and_then(|text| Self::parse(text).ok_or(FromSqlError::InvalidType))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContactUse {
    Mobile,
    Home,
    Work,
}

impl ContactUse {
    pub fn as_str(self) -> &'static str {
        match self {
            ContactUse::Mobile => "mobile",
            ContactUse::Home => "home",
            ContactUse::Work => "work",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text {
            "mobile" => Some(ContactUse::Mobile),
            "home" => Some(ContactUse::Home),
            "work" => Some(ContactUse::Work),
            _ => None,
        }
    }
}

impl ToSql for ContactUse {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(self.as_str().into())
    }
}

impl FromSql for ContactUse {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        value
            .as_str()
            .and_then(|text| Self::parse(text).ok_or(FromSqlError::InvalidType))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewContactPoint<'a> {
    pub person_id: &'a str,
    pub kind: ContactKind,
    pub value: &'a str,
    pub use_kind: ContactUse,
    pub rank: i64,
    pub effective_from: NaiveDate,
    pub effective_to: Option<NaiveDate>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContactPoint {
    pub id: String,
    pub person_id: String,
    pub kind: ContactKind,
    pub value: String,
    pub use_kind: ContactUse,
    pub rank: i64,
    pub effective_from: NaiveDate,
    pub effective_to: Option<NaiveDate>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PersonDetails<'a> {
    pub patient_id: &'a str,
    pub preferred_name: Option<&'a str>,
    pub sex: Option<Sex>,
    pub language: Option<&'a str>,
    pub interpreter_needed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderOfRecord {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecallPlan<'a> {
    pub patient_id: &'a str,
    pub interval_months: Option<u32>,
    pub kind: RecallKind,
    pub restart: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatientRecallPlan {
    pub interval_months: Option<u32>,
    pub kind: RecallKind,
    pub from: Option<NaiveDate>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonFields {
    pub preferred_name: Option<String>,
    pub sex: Option<String>,
    pub language: Option<String>,
    pub interpreter_needed: bool,
    pub provider_of_record: Option<ProviderOfRecord>,
}

#[derive(Debug)]
pub enum PersonError {
    UnknownPerson,
    PersonNotActive,
    UnknownPatient,
    PatientNotActive,
    DeceasedBeforeBirthDate,
    PersonDeceased {
        deceased_on: NaiveDate,
    },
    ContactPointValueEmpty,
    ContactPointRankInvalid,
    ContactPointEffectiveRangeInvalid,
    UnknownContactPoint,
    ContactPointAlreadyEnded,
    LanguageCodeInvalid,
    InterpreterNeedsLanguage,
    ProviderNotInPractice,
    ProviderTerminated,
    FollowUpOwnerNotActive,
    RecallIntervalInvalid,
    VisitBooked {
        name: String,
    },
    OutreachStopped {
        name: String,
        reason: OutreachReason,
    },
    OutreachUnchanged {
        name: String,
        stopped: Option<OutreachReason>,
    },
    MarketingOptedOut {
        opted_out_on: NaiveDate,
    },
    ChannelNotPermitted {
        preferred: CommunicationChannel,
    },
    VoicemailNotAllowed,
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for PersonError {
    fn from(failure: rusqlite::Error) -> Self {
        PersonError::Database(failure)
    }
}

impl From<PersonError> for CommandError {
    fn from(failure: PersonError) -> Self {
        match failure {
            PersonError::Database(failure) => CommandError::Database(failure),
            other => CommandError::Person(other),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PersonQuery<'a> {
    pub first_name: &'a str,
    pub last_name: &'a str,
    pub birth_date: Option<NaiveDate>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonMatch {
    pub person_id: String,
    pub first_name: String,
    pub last_name: String,
    pub birth_date: Option<NaiveDate>,
    pub patient_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeopleTextQuery<'a> {
    pub text: &'a str,
    pub limit: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeopleHit {
    pub person_id: String,
    pub patient_id: String,
    pub chart_id: Option<String>,
    pub display_name: String,
    pub chart_number: Option<String>,
    pub birth_date: Option<NaiveDate>,
    pub next_visit: Option<NextVisit>,
    pub next_visit_withheld: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonHit {
    pub person_id: String,
    pub display_name: String,
    pub birth_date: Option<NaiveDate>,
    pub patient_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatientView {
    pub patient_id: String,
    pub display_name: String,
    pub birth_date: Option<String>,
    pub chart_number: Option<String>,
    pub home_office_id: String,
    pub chart_id: Option<String>,
    pub merged_into_patient_id: Option<String>,
    pub merged_into_display_name: Option<String>,
}

pub fn people_search_limit(requested: Option<u32>) -> u32 {
    match requested {
        Some(limit) => limit.clamp(1, PEOPLE_SEARCH_MAX_LIMIT),
        None => PEOPLE_SEARCH_DEFAULT_LIMIT,
    }
}

pub fn set_responsible_party(
    db: &Db,
    request: &CommandRequest,
    responsible_party: &NewResponsibleParty,
) -> Result<String, CommandError> {
    commands::run_for_patient(
        db,
        SET_RESPONSIBLE_PARTY,
        request,
        EDIT,
        Some(responsible_party.patient_id),
        |db, command_id| {
            let prior = open_responsible_person(db, responsible_party)?;
            end_open_row_at_new_start(db, responsible_party)?;
            let id = new_ulid(db)?;
            db.conn().execute(
                "INSERT INTO responsible_party (id, patient_id, person_id, effective_from) \
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    id,
                    responsible_party.patient_id,
                    responsible_party.person_id,
                    SqlDate(responsible_party.effective_from),
                ],
            )?;
            commands::record_changes(
                db,
                command_id,
                &[Change::of(
                    RESPONSIBLE_PARTY_FIELD,
                    prior,
                    Some(responsible_party.person_id),
                )],
            )?;
            commands::audit_success(
                db,
                request,
                SET_RESPONSIBLE_PARTY,
                RESPONSIBLE_PARTY_TABLE,
                &id,
                Some(responsible_party.patient_id),
                command_id,
            )?;
            Ok(id)
        },
    )
}

pub fn set_person_details(
    db: &Db,
    request: &CommandRequest,
    details: &PersonDetails,
) -> Result<String, CommandError> {
    commands::run_refusable(
        db,
        SET_PERSON_DETAILS,
        request,
        EDIT,
        Some(details.patient_id),
        |db, command_id| write_person_details(db, request, details, command_id),
    )
}

fn write_person_details(
    db: &Db,
    request: &CommandRequest,
    details: &PersonDetails,
    command_id: &str,
) -> Result<String, PersonError> {
    let patient = active_patient_person(db, details.patient_id)?;
    let language = details.language.filter(|language| !language.is_empty());
    if language.is_some_and(|language| !is_language_code(language)) {
        return Err(PersonError::LanguageCodeInvalid);
    }
    if details.interpreter_needed && language.is_none() {
        return Err(PersonError::InterpreterNeedsLanguage);
    }
    let preferred_name = normalised_preferred_name(details.preferred_name, &patient.first_name);
    let prior = person_detail_values(db, &patient.person_id)?;
    db.conn().execute(
        "UPDATE person SET preferred_name = ?2, sex = ?3, language = ?4, interpreter_needed = ?5 \
         WHERE id = ?1",
        params![
            patient.person_id,
            preferred_name,
            details.sex.map(Sex::as_str),
            language,
            details.interpreter_needed,
        ],
    )?;
    let changes = commands::changes_between(
        &PERSON_DETAIL_FIELDS,
        &prior,
        &person_detail_values(db, &patient.person_id)?,
    );
    commands::record_changes(db, command_id, &changes)?;
    commands::audit_success(
        db,
        request,
        SET_PERSON_DETAILS,
        PERSON_TABLE,
        &patient.person_id,
        Some(details.patient_id),
        command_id,
    )?;
    Ok(patient.person_id)
}

fn person_detail_values(db: &Db, person_id: &str) -> rusqlite::Result<[Option<String>; 4]> {
    db.conn().query_row(
        "SELECT preferred_name, sex, language, CAST(interpreter_needed AS TEXT) \
         FROM person WHERE id = ?1",
        [person_id],
        |row| Ok([row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?]),
    )
}

pub(crate) fn normalised_preferred_name(
    preferred_name: Option<&str>,
    first_name: &str,
) -> Option<String> {
    preferred_name
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .filter(|name| name.to_lowercase() != first_name.to_lowercase())
        .map(str::to_string)
}

fn is_language_code(text: &str) -> bool {
    matches!(text.len(), 2 | 3) && text.bytes().all(|byte| byte.is_ascii_lowercase())
}

struct ActivePatient {
    person_id: String,
    first_name: String,
    practice_id: String,
}

fn active_patient_person(db: &Db, patient_id: &str) -> Result<ActivePatient, PersonError> {
    let (patient, state) = db
        .conn()
        .query_row(
            "SELECT person.id, person.first_name, patient.practice_id, patient.record_state \
             FROM patient JOIN person ON person.id = patient.person_id WHERE patient.id = ?1",
            [patient_id],
            |row| {
                Ok((
                    ActivePatient {
                        person_id: row.get(0)?,
                        first_name: row.get(1)?,
                        practice_id: row.get(2)?,
                    },
                    row.get::<_, String>(3)?,
                ))
            },
        )
        .optional()?
        .ok_or(PersonError::UnknownPatient)?;
    if state == ACTIVE_STATE {
        Ok(patient)
    } else {
        Err(PersonError::PatientNotActive)
    }
}

pub fn set_provider_of_record(
    db: &Db,
    request: &CommandRequest,
    patient_id: &str,
    provider_id: Option<&str>,
) -> Result<String, CommandError> {
    commands::run_refusable(
        db,
        SET_PROVIDER_OF_RECORD,
        request,
        EDIT,
        Some(patient_id),
        |db, command_id| write_provider_of_record(db, request, patient_id, provider_id, command_id),
    )
}

fn write_provider_of_record(
    db: &Db,
    request: &CommandRequest,
    patient_id: &str,
    provider_id: Option<&str>,
    command_id: &str,
) -> Result<String, PersonError> {
    let patient = active_patient_person(db, patient_id)?;
    if let Some(provider_id) = provider_id {
        require_current_provider(db, provider_id, &patient.practice_id)?;
    }
    let prior: Option<String> = db.conn().query_row(
        "SELECT provider_of_record_id FROM patient WHERE id = ?1",
        [patient_id],
        |row| row.get(0),
    )?;
    db.conn().execute(
        "UPDATE patient SET provider_of_record_id = ?2 WHERE id = ?1",
        params![patient_id, provider_id],
    )?;
    commands::record_changes(
        db,
        command_id,
        &[Change::of(PROVIDER_OF_RECORD_FIELD, prior, provider_id)],
    )?;
    commands::audit_success(
        db,
        request,
        SET_PROVIDER_OF_RECORD,
        PATIENT_TABLE,
        patient_id,
        Some(patient_id),
        command_id,
    )?;
    Ok(patient_id.to_string())
}

pub fn set_treatment_follow_up_owner(
    db: &Db,
    request: &CommandRequest,
    patient_id: &str,
    user_id: Option<&str>,
) -> Result<String, CommandError> {
    commands::run_refusable(
        db,
        SET_TREATMENT_FOLLOW_UP_OWNER,
        request,
        EDIT,
        Some(patient_id),
        |db, command_id| write_follow_up_owner(db, request, patient_id, user_id, command_id),
    )
}

fn write_follow_up_owner(
    db: &Db,
    request: &CommandRequest,
    patient_id: &str,
    user_id: Option<&str>,
    command_id: &str,
) -> Result<String, PersonError> {
    active_patient_person(db, patient_id)?;
    if let Some(user_id) = user_id {
        require_active_staff(db, user_id)?;
    }
    let prior: Option<String> = db.conn().query_row(
        "SELECT treatment_follow_up_user_id FROM patient WHERE id = ?1",
        [patient_id],
        |row| row.get(0),
    )?;
    db.conn().execute(
        "UPDATE patient SET treatment_follow_up_user_id = ?2 WHERE id = ?1",
        params![patient_id, user_id],
    )?;
    commands::record_changes(
        db,
        command_id,
        &[Change::of(FOLLOW_UP_OWNER_FIELD, prior, user_id)],
    )?;
    commands::audit_success(
        db,
        request,
        SET_TREATMENT_FOLLOW_UP_OWNER,
        PATIENT_TABLE,
        patient_id,
        Some(patient_id),
        command_id,
    )?;
    Ok(patient_id.to_string())
}

fn require_active_staff(db: &Db, user_id: &str) -> Result<(), PersonError> {
    let active: bool = db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM user WHERE id = ?1 AND id <> ?2 AND deactivation_state = ?3)",
        params![user_id, SYSTEM_USER_ID, ACTIVE_STATE],
        |row| row.get(0),
    )?;
    if active {
        Ok(())
    } else {
        Err(PersonError::FollowUpOwnerNotActive)
    }
}

pub fn set_recall_plan(
    db: &Db,
    request: &CommandRequest,
    plan: &RecallPlan,
) -> Result<String, CommandError> {
    commands::run_refusable(
        db,
        SET_RECALL_PLAN,
        request,
        EDIT,
        Some(plan.patient_id),
        |db, command_id| write_recall_plan(db, request, plan, command_id),
    )
}

fn write_recall_plan(
    db: &Db,
    request: &CommandRequest,
    plan: &RecallPlan,
    command_id: &str,
) -> Result<String, CommandError> {
    active_patient_person(db, plan.patient_id)?;
    if let Some(months) = plan.interval_months
        && !(MIN_RECALL_MONTHS..=MAX_RECALL_MONTHS).contains(&months)
    {
        return Err(PersonError::RecallIntervalInvalid.into());
    }
    let prior = recall_plan_values(db, plan.patient_id)?;
    if plan.restart {
        let office_id = home_office_of(db, plan.patient_id)?;
        let today = local_time::local_date_at(db, &office_id, db.now_utc())?;
        db.conn().execute(
            "UPDATE patient \
             SET recall_interval_months = ?2, recall_kind = ?3, recall_from = ?4 \
             WHERE id = ?1",
            params![
                plan.patient_id,
                plan.interval_months,
                plan.kind,
                SqlDate(today)
            ],
        )?;
    } else {
        db.conn().execute(
            "UPDATE patient SET recall_interval_months = ?2, recall_kind = ?3 WHERE id = ?1",
            params![plan.patient_id, plan.interval_months, plan.kind],
        )?;
    }
    let changes = commands::changes_between(
        &RECALL_PLAN_FIELDS,
        &prior,
        &recall_plan_values(db, plan.patient_id)?,
    );
    commands::record_changes(db, command_id, &changes)?;
    commands::audit_success(
        db,
        request,
        SET_RECALL_PLAN,
        PATIENT_TABLE,
        plan.patient_id,
        Some(plan.patient_id),
        command_id,
    )?;
    Ok(plan.patient_id.to_string())
}

fn recall_plan_values(db: &Db, patient_id: &str) -> rusqlite::Result<[Option<String>; 3]> {
    db.conn().query_row(
        "SELECT CAST(recall_interval_months AS TEXT), recall_kind, recall_from \
         FROM patient WHERE id = ?1",
        [patient_id],
        |row| Ok([row.get(0)?, row.get(1)?, row.get(2)?]),
    )
}

fn home_office_of(db: &Db, patient_id: &str) -> rusqlite::Result<String> {
    db.conn().query_row(
        "SELECT home_office_id FROM patient WHERE id = ?1",
        [patient_id],
        |row| row.get(0),
    )
}

fn require_current_provider(
    db: &Db,
    provider_id: &str,
    practice_id: &str,
) -> Result<(), PersonError> {
    let terminated_on: Option<Option<String>> = db
        .conn()
        .query_row(
            "SELECT terminated_on FROM provider WHERE id = ?1 AND practice_id = ?2",
            [provider_id, practice_id],
            |row| row.get(0),
        )
        .optional()?;
    match terminated_on {
        None => Err(PersonError::ProviderNotInPractice),
        Some(Some(_)) => Err(PersonError::ProviderTerminated),
        Some(None) => Ok(()),
    }
}

pub(crate) fn person_fields(db: &Db, patient_id: &str) -> rusqlite::Result<PersonFields> {
    db.conn().query_row(
        "SELECT person.preferred_name, person.sex, person.language, person.interpreter_needed, \
                provider.id, provider.name \
         FROM patient JOIN person ON person.id = patient.person_id \
         LEFT JOIN provider ON provider.id = patient.provider_of_record_id \
         WHERE patient.id = ?1",
        [patient_id],
        |row| {
            let provider_id: Option<String> = row.get(4)?;
            let provider_name: Option<String> = row.get(5)?;
            Ok(PersonFields {
                preferred_name: row.get(0)?,
                sex: row.get(1)?,
                language: row.get(2)?,
                interpreter_needed: row.get(3)?,
                provider_of_record: provider_id
                    .zip(provider_name)
                    .map(|(id, name)| ProviderOfRecord { id, name }),
            })
        },
    )
}

fn open_responsible_person(
    db: &Db,
    responsible_party: &NewResponsibleParty,
) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT person_id FROM responsible_party \
             WHERE patient_id = ?1 AND effective_to IS NULL AND effective_from < ?2",
            params![
                responsible_party.patient_id,
                SqlDate(responsible_party.effective_from),
            ],
            |row| row.get(0),
        )
        .optional()
}

fn end_open_row_at_new_start(
    db: &Db,
    responsible_party: &NewResponsibleParty,
) -> rusqlite::Result<()> {
    db.conn().execute(
        "UPDATE responsible_party SET effective_to = ?2 \
         WHERE patient_id = ?1 AND effective_to IS NULL AND effective_from < ?2",
        params![
            responsible_party.patient_id,
            SqlDate(responsible_party.effective_from),
        ],
    )?;
    Ok(())
}

pub fn search_people(
    db: &Db,
    reader: &Reader,
    query: &PersonQuery,
) -> Result<Vec<PersonMatch>, CommandError> {
    commands::authorize_read(db, reader, SEARCH_PEOPLE, VIEW, ReadTarget::Query)?;
    Ok(db.in_transaction(|db| {
        let office_scope = patient_view_office_scope(db, reader.user_id)?;
        let mut matches = Vec::new();
        for found in find_people(db, query)? {
            if let Some(ref held) = office_scope
                && let Some(ref patient_id) = found.patient_id
                && !permissions::patient_visible_in_offices(db, patient_id, held)?
            {
                continue;
            }
            if let Some(patient_id) = &found.patient_id {
                commands::audit_read_once(
                    db,
                    reader.user_id,
                    SEARCH_PEOPLE,
                    PERSON_TABLE,
                    &found.person_id,
                    patient_id,
                )?;
            }
            matches.push(found);
        }
        Ok::<_, rusqlite::Error>(matches)
    })?)
}

fn patient_view_office_scope(
    db: &Db,
    user_id: &str,
) -> rusqlite::Result<Option<std::collections::BTreeSet<String>>> {
    if permissions::permits_practice_wide(db, user_id, Permission::PatientView)? {
        return Ok(None);
    }
    Ok(Some(permissions::offices_permitting(
        db,
        user_id,
        Permission::PatientView,
    )?))
}

pub fn patient_by_id(
    db: &Db,
    reader: &Reader,
    patient_id: &str,
) -> Result<Option<PatientView>, CommandError> {
    commands::authorize_read(
        db,
        reader,
        PATIENT_BY_ID,
        VIEW,
        ReadTarget::Scope {
            table: PATIENT_TABLE,
            id: patient_id,
        },
    )?;
    Ok(db.in_transaction(|db| {
        let found = active_patient_view(db, patient_id)?;
        if found.is_some() {
            commands::audit_read(
                db,
                reader.user_id,
                PATIENT_BY_ID,
                PATIENT_TABLE,
                patient_id,
                Some(patient_id),
                ReadOutcome::Success,
            )?;
        }
        Ok::<_, rusqlite::Error>(found)
    })?)
}

fn active_patient_view(db: &Db, patient_id: &str) -> rusqlite::Result<Option<PatientView>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT person.first_name, person.last_name, person.birth_date, patient.home_office_id, patient.record_state \
         FROM patient JOIN person ON person.id = patient.person_id \
         WHERE patient.id = ?1 AND patient.record_state IN (?2, ?3) \
           AND person.record_state = ?2",
    )?;
    let named = statement
        .query_row(
            params![patient_id, ACTIVE_RECORD_STATE, MERGED_RECORD_STATE],
            |row| {
                Ok((
                    display_name(&row.get::<_, String>(0)?, &row.get::<_, String>(1)?),
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                ))
            },
        )
        .optional()?;
    let Some((display_name, birth_date, home_office_id, record_state)) = named else {
        return Ok(None);
    };
    let redirect = if record_state == MERGED_RECORD_STATE {
        crate::patient_merge::merged_redirect_for(db, patient_id)?
    } else {
        None
    };
    let chart_id = if record_state == ACTIVE_RECORD_STATE {
        lists::office_chart_id(db, patient_id)?
    } else {
        None
    };
    Ok(Some(PatientView {
        patient_id: patient_id.to_string(),
        display_name,
        birth_date,
        chart_number: first_chart_number(db, patient_id)?,
        home_office_id,
        chart_id,
        merged_into_patient_id: redirect.as_ref().map(|item| item.patient_id.clone()),
        merged_into_display_name: redirect.map(|item| item.display_name),
    }))
}

pub(crate) fn first_chart_number(db: &Db, patient_id: &str) -> rusqlite::Result<Option<String>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT raw_value FROM external_identifier \
         WHERE target_id = ?1 AND entity_type = 'chart_number' ORDER BY id LIMIT 1",
    )?;
    statement
        .query_row([patient_id], |row| row.get(0))
        .optional()
}

pub fn search_matching_people(
    db: &Db,
    reader: &Reader,
    query: &PeopleTextQuery,
) -> Result<Vec<PeopleHit>, CommandError> {
    commands::authorize_read(db, reader, SEARCH_PEOPLE, VIEW, ReadTarget::Query)?;
    let needle = query.text.trim().to_lowercase();
    if needle.is_empty() {
        return Ok(Vec::new());
    }
    let limit = query.limit.clamp(1, PEOPLE_SEARCH_MAX_LIMIT) as usize;
    Ok(db.in_transaction(|db| matching_people(db, reader, &needle, limit))?)
}

fn matching_people(
    db: &Db,
    reader: &Reader,
    needle: &str,
    limit: usize,
) -> rusqlite::Result<Vec<PeopleHit>> {
    let office_scope = patient_view_office_scope(db, reader.user_id)?;
    if office_scope
        .as_ref()
        .is_some_and(std::collections::BTreeSet::is_empty)
    {
        return Ok(Vec::new());
    }
    let office_json = office_scope_json(office_scope.as_ref())?;
    let matches = matching_patient_rows(db, needle, office_json.as_deref(), limit)?;
    let sight = ScheduleSight::of(db, reader.user_id)?;
    let mut hits = Vec::with_capacity(matches.len());
    for candidate in matches {
        let chart_id = lists::office_chart_id(db, &candidate.patient_id)?;
        let next_visit = match chart_id.as_deref() {
            Some(chart_id) => lists::next_visit_for_chart(db, chart_id)?,
            None => None,
        };
        let (next_visit, next_visit_withheld) = sight.filter(next_visit);
        let chart_number = first_chart_number(db, &candidate.patient_id)?;
        let hit = PeopleHit {
            next_visit,
            next_visit_withheld,
            person_id: candidate.person_id,
            patient_id: candidate.patient_id,
            chart_id,
            display_name: display_name(&candidate.first_name, &candidate.last_name),
            chart_number,
            birth_date: candidate.birth_date,
        };
        commands::audit_read_once(
            db,
            reader.user_id,
            SEARCH_PEOPLE,
            PERSON_TABLE,
            &hit.person_id,
            &hit.patient_id,
        )?;
        hits.push(hit);
    }
    Ok(hits)
}

pub fn search_persons(
    db: &Db,
    reader: &Reader,
    query: &PeopleTextQuery,
) -> Result<Vec<PersonHit>, CommandError> {
    commands::authorize_read(db, reader, SEARCH_PERSONS, VIEW, ReadTarget::Query)?;
    let needle = query.text.trim().to_lowercase();
    if needle.is_empty() {
        return Ok(Vec::new());
    }
    let limit = query.limit.clamp(1, PEOPLE_SEARCH_MAX_LIMIT) as usize;
    Ok(db.in_transaction(|db| {
        let office_scope = patient_view_office_scope(db, reader.user_id)?;
        let office_json = office_scope_json(office_scope.as_ref())?;
        let hits = matching_person_rows(db, &needle, office_json.as_deref(), limit)?;
        for hit in &hits {
            if let Some(patient_id) = &hit.patient_id {
                commands::audit_read_once(
                    db,
                    reader.user_id,
                    SEARCH_PERSONS,
                    PERSON_TABLE,
                    &hit.person_id,
                    patient_id,
                )?;
            }
        }
        Ok::<_, rusqlite::Error>(hits)
    })?)
}

fn office_scope_json(
    office_scope: Option<&std::collections::BTreeSet<String>>,
) -> rusqlite::Result<Option<String>> {
    let Some(held) = office_scope else {
        return Ok(None);
    };
    let offices: Vec<&str> = held.iter().map(String::as_str).collect();
    serde_json::to_string(&offices)
        .map(Some)
        .map_err(|failure| rusqlite::Error::ToSqlConversionFailure(Box::new(failure)))
}

struct MatchedPatient {
    person_id: String,
    patient_id: String,
    first_name: String,
    last_name: String,
    birth_date: Option<NaiveDate>,
}

fn map_matched_patient(row: &rusqlite::Row<'_>) -> rusqlite::Result<MatchedPatient> {
    Ok(MatchedPatient {
        person_id: row.get(0)?,
        patient_id: row.get(1)?,
        first_name: row.get(2)?,
        last_name: row.get(3)?,
        birth_date: row.get::<_, Option<SqlDate>>(4)?.map(|date| date.0),
    })
}

fn map_person_hit(row: &rusqlite::Row<'_>) -> rusqlite::Result<PersonHit> {
    Ok(PersonHit {
        person_id: row.get(0)?,
        display_name: display_name(&row.get::<_, String>(1)?, &row.get::<_, String>(2)?),
        birth_date: row.get::<_, Option<SqlDate>>(3)?.map(|date| date.0),
        patient_id: row.get(4)?,
    })
}

fn matching_patient_rows(
    db: &Db,
    needle: &str,
    office_json: Option<&str>,
    limit: usize,
) -> rusqlite::Result<Vec<MatchedPatient>> {
    if !needle.is_ascii() {
        return unicode_matching_patients(db, needle, office_json, limit);
    }
    let chart_person_ids = chart_number_matching_person_ids(db, needle)?;
    if chart_person_ids.is_empty() {
        name_matching_patients(db, needle, office_json, limit)
    } else {
        let chart_ids_json = serde_json::to_string(&chart_person_ids)
            .map_err(|failure| rusqlite::Error::ToSqlConversionFailure(Box::new(failure)))?;
        name_or_chart_matching_patients(db, needle, office_json, limit, &chart_ids_json)
    }
}

fn chart_number_matching_person_ids(db: &Db, needle: &str) -> rusqlite::Result<Vec<String>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT DISTINCT p.person_id \
         FROM external_identifier ei \
         CROSS JOIN patient p ON p.id = ei.target_id \
         WHERE ei.entity_type = 'chart_number' \
           AND instr(lower(ei.raw_value), ?1) > 0",
    )?;
    statement.query_map([needle], |row| row.get(0))?.collect()
}

// ASCII needles use SQLite's ASCII `lower()` and `COLLATE NOCASE` via the
// `person_record_last_first` covering index so matching stops at `LIMIT`
// without loading or sorting the full patient table in Rust. Non-ASCII
// needles fall back to `unicode_matching_patients` for full Unicode folding.
fn name_matching_patients(
    db: &Db,
    needle: &str,
    office_json: Option<&str>,
    limit: usize,
) -> rusqlite::Result<Vec<MatchedPatient>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT person.id, patient.id, person.first_name, person.last_name, person.birth_date \
         FROM ( \
           SELECT id, last_name, first_name FROM person \
           WHERE record_state = ?1 \
             AND instr(lower(first_name || ' ' || last_name), ?2) > 0 \
           ORDER BY last_name COLLATE NOCASE, first_name COLLATE NOCASE, id \
         ) matched \
         JOIN person ON person.id = matched.id \
         JOIN patient ON patient.person_id = person.id \
         WHERE patient.record_state = ?1 \
           AND (?3 IS NULL \
                OR patient.home_office_id IN (SELECT value FROM json_each(?3)) \
                OR EXISTS (SELECT 1 FROM appointment a JOIN chart c ON c.id = a.chart_id \
                           WHERE c.patient_id = patient.id \
                             AND a.office_id IN (SELECT value FROM json_each(?3))) \
                OR EXISTS (SELECT 1 FROM procedure p JOIN chart c ON c.id = p.chart_id \
                           WHERE c.patient_id = patient.id \
                             AND p.office_id IN (SELECT value FROM json_each(?3)))) \
         ORDER BY matched.last_name COLLATE NOCASE, matched.first_name COLLATE NOCASE, patient.id \
         LIMIT ?4",
    )?;
    statement
        .query_map(
            params![ACTIVE_RECORD_STATE, needle, office_json, limit as i64],
            map_matched_patient,
        )?
        .collect()
}

fn name_or_chart_matching_patients(
    db: &Db,
    needle: &str,
    office_json: Option<&str>,
    limit: usize,
    chart_ids_json: &str,
) -> rusqlite::Result<Vec<MatchedPatient>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT person.id, patient.id, person.first_name, person.last_name, person.birth_date \
         FROM ( \
           SELECT id, last_name, first_name FROM person \
           WHERE record_state = ?1 \
             AND (instr(lower(first_name || ' ' || last_name), ?2) > 0 \
                  OR id IN (SELECT value FROM json_each(?5))) \
           ORDER BY last_name COLLATE NOCASE, first_name COLLATE NOCASE, id \
         ) matched \
         JOIN person ON person.id = matched.id \
         JOIN patient ON patient.person_id = person.id \
         WHERE patient.record_state = ?1 \
           AND (?3 IS NULL \
                OR patient.home_office_id IN (SELECT value FROM json_each(?3)) \
                OR EXISTS (SELECT 1 FROM appointment a JOIN chart c ON c.id = a.chart_id \
                           WHERE c.patient_id = patient.id \
                             AND a.office_id IN (SELECT value FROM json_each(?3))) \
                OR EXISTS (SELECT 1 FROM procedure p JOIN chart c ON c.id = p.chart_id \
                           WHERE c.patient_id = patient.id \
                             AND p.office_id IN (SELECT value FROM json_each(?3)))) \
         ORDER BY matched.last_name COLLATE NOCASE, matched.first_name COLLATE NOCASE, patient.id \
         LIMIT ?4",
    )?;
    statement
        .query_map(
            params![
                ACTIVE_RECORD_STATE,
                needle,
                office_json,
                limit as i64,
                chart_ids_json,
            ],
            map_matched_patient,
        )?
        .collect()
}

fn unicode_matching_patients(
    db: &Db,
    needle: &str,
    office_json: Option<&str>,
    limit: usize,
) -> rusqlite::Result<Vec<MatchedPatient>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT person.id, patient.id, person.first_name, person.last_name, person.birth_date, \
                external_identifier.raw_value \
         FROM person \
         JOIN patient ON patient.person_id = person.id \
         LEFT JOIN external_identifier \
           ON external_identifier.target_id = patient.id \
          AND external_identifier.entity_type = 'chart_number' \
         WHERE person.record_state = ?1 \
           AND patient.record_state = ?1 \
           AND (?2 IS NULL \
                OR patient.home_office_id IN (SELECT value FROM json_each(?2)) \
                OR EXISTS (SELECT 1 FROM appointment a JOIN chart c ON c.id = a.chart_id \
                           WHERE c.patient_id = patient.id \
                             AND a.office_id IN (SELECT value FROM json_each(?2))) \
                OR EXISTS (SELECT 1 FROM procedure p JOIN chart c ON c.id = p.chart_id \
                           WHERE c.patient_id = patient.id \
                             AND p.office_id IN (SELECT value FROM json_each(?2)))) \
         ORDER BY patient.id, external_identifier.id",
    )?;
    let rows = statement.query_map(params![ACTIVE_RECORD_STATE, office_json], |row| {
        Ok((
            MatchedPatient {
                person_id: row.get(0)?,
                patient_id: row.get(1)?,
                first_name: row.get(2)?,
                last_name: row.get(3)?,
                birth_date: row.get::<_, Option<SqlDate>>(4)?.map(|date| date.0),
            },
            row.get::<_, Option<String>>(5)?,
        ))
    })?;
    let mut matches: Vec<MatchedPatient> = Vec::new();
    let mut current: Option<(MatchedPatient, bool)> = None;
    for row in rows {
        let (candidate, chart_number) = row?;
        let chart_hit = chart_number
            .as_deref()
            .is_some_and(|number| contains_text(number, needle));
        if let Some((ref active, ref mut matched)) = current
            && active.patient_id == candidate.patient_id
        {
            *matched = *matched || chart_hit;
            continue;
        }
        if let Some((prev, true)) = current.take() {
            matches.push(prev);
        }
        let name_hit = contains_text(
            &display_name(&candidate.first_name, &candidate.last_name),
            needle,
        );
        current = Some((candidate, name_hit || chart_hit));
    }
    if let Some((prev, true)) = current {
        matches.push(prev);
    }
    matches.sort_by(|left, right| {
        (
            left.last_name.to_lowercase(),
            left.first_name.to_lowercase(),
            left.patient_id.as_str(),
        )
            .cmp(&(
                right.last_name.to_lowercase(),
                right.first_name.to_lowercase(),
                right.patient_id.as_str(),
            ))
    });
    matches.truncate(limit);
    Ok(matches)
}

fn matching_person_rows(
    db: &Db,
    needle: &str,
    office_json: Option<&str>,
    limit: usize,
) -> rusqlite::Result<Vec<PersonHit>> {
    if !needle.is_ascii() {
        return unicode_matching_persons(db, needle, office_json, limit);
    }
    let mut statement = db.conn().prepare_cached(
        "SELECT person.id, person.first_name, person.last_name, person.birth_date, patient.id \
         FROM ( \
           SELECT id, last_name, first_name FROM person \
           WHERE record_state = ?1 \
             AND instr(lower(first_name || ' ' || last_name), ?2) > 0 \
           ORDER BY last_name COLLATE NOCASE, first_name COLLATE NOCASE, id \
         ) matched \
         JOIN person ON person.id = matched.id \
         LEFT JOIN patient ON patient.person_id = person.id AND patient.record_state = ?1 \
         WHERE (?3 IS NULL \
                OR patient.id IS NULL \
                OR patient.home_office_id IN (SELECT value FROM json_each(?3)) \
                OR EXISTS (SELECT 1 FROM appointment a JOIN chart c ON c.id = a.chart_id \
                           WHERE c.patient_id = patient.id \
                             AND a.office_id IN (SELECT value FROM json_each(?3))) \
                OR EXISTS (SELECT 1 FROM procedure p JOIN chart c ON c.id = p.chart_id \
                           WHERE c.patient_id = patient.id \
                             AND p.office_id IN (SELECT value FROM json_each(?3)))) \
         ORDER BY matched.last_name COLLATE NOCASE, matched.first_name COLLATE NOCASE, \
                  matched.id, patient.id \
         LIMIT ?4",
    )?;
    statement
        .query_map(
            params![ACTIVE_RECORD_STATE, needle, office_json, limit as i64],
            map_person_hit,
        )?
        .collect()
}

fn unicode_matching_persons(
    db: &Db,
    needle: &str,
    office_json: Option<&str>,
    limit: usize,
) -> rusqlite::Result<Vec<PersonHit>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT person.id, person.first_name, person.last_name, person.birth_date, patient.id \
         FROM person \
         LEFT JOIN patient ON patient.person_id = person.id AND patient.record_state = ?1 \
         WHERE person.record_state = ?1 \
           AND (?2 IS NULL \
                OR patient.id IS NULL \
                OR patient.home_office_id IN (SELECT value FROM json_each(?2)) \
                OR EXISTS (SELECT 1 FROM appointment a JOIN chart c ON c.id = a.chart_id \
                           WHERE c.patient_id = patient.id \
                             AND a.office_id IN (SELECT value FROM json_each(?2))) \
                OR EXISTS (SELECT 1 FROM procedure p JOIN chart c ON c.id = p.chart_id \
                           WHERE c.patient_id = patient.id \
                             AND p.office_id IN (SELECT value FROM json_each(?2)))) \
         ORDER BY person.last_name COLLATE NOCASE, person.first_name COLLATE NOCASE, \
                  person.id, patient.id",
    )?;
    let mut hits = Vec::new();
    for row in statement.query_map(params![ACTIVE_RECORD_STATE, office_json], map_person_hit)? {
        let hit = row?;
        if contains_text(&hit.display_name, needle) {
            hits.push(hit);
            if hits.len() >= limit {
                break;
            }
        }
    }
    Ok(hits)
}

fn contains_text(haystack: &str, needle: &str) -> bool {
    haystack.to_lowercase().contains(needle)
}

pub(crate) fn display_name(first_name: &str, last_name: &str) -> String {
    format!("{first_name} {last_name}")
}

fn find_people(db: &Db, query: &PersonQuery) -> rusqlite::Result<Vec<PersonMatch>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT person.id, person.first_name, person.last_name, person.birth_date, patient.id \
         FROM person LEFT JOIN patient ON patient.person_id = person.id \
         WHERE person.record_state = ?4 \
           AND person.first_name = ?1 COLLATE NOCASE \
           AND person.last_name = ?2 COLLATE NOCASE \
           AND (?3 IS NULL OR person.birth_date = ?3) \
         ORDER BY person.id, patient.id",
    )?;
    statement
        .query_map(
            params![
                query.first_name,
                query.last_name,
                query.birth_date.map(SqlDate),
                ACTIVE_RECORD_STATE,
            ],
            |row| {
                Ok(PersonMatch {
                    person_id: row.get(0)?,
                    first_name: row.get(1)?,
                    last_name: row.get(2)?,
                    birth_date: row.get::<_, Option<SqlDate>>(3)?.map(|date| date.0),
                    patient_id: row.get(4)?,
                })
            },
        )?
        .collect()
}

pub fn create_person(
    db: &Db,
    request: &CommandRequest,
    person: &NewPerson,
) -> Result<String, CommandError> {
    commands::run(db, CREATE_PERSON, request, EDIT, |db, _command_id| {
        insert_person(db, person)
    })
}

pub(crate) fn insert_person(db: &Db, person: &NewPerson) -> rusqlite::Result<String> {
    let id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO person (id, first_name, last_name, birth_date, mobile_phone, email) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            id,
            person.first_name,
            person.last_name,
            person.birth_date.map(SqlDate),
            person.mobile_phone.and_then(phone_digits),
            person.email.filter(|email| !email.is_empty()),
        ],
    )?;
    Ok(id)
}

pub(crate) fn phone_digits(text: &str) -> Option<String> {
    let digits: String = text.chars().filter(char::is_ascii_digit).collect();
    (!digits.is_empty()).then_some(digits)
}

pub fn create_patient(
    db: &Db,
    request: &CommandRequest,
    patient: &NewPatient,
) -> Result<String, CommandError> {
    commands::run(db, CREATE_PATIENT, request, EDIT, |db, command_id| {
        let patient_id = new_ulid(db)?;
        insert_patient(db, &patient_id, patient)?;
        insert_office_chart(db, &patient_id)?;
        commands::audit_success(
            db,
            request,
            CREATE_PATIENT,
            PATIENT_TABLE,
            &patient_id,
            Some(&patient_id),
            command_id,
        )?;
        Ok(patient_id)
    })
}

pub(crate) fn insert_patient(
    db: &Db,
    patient_id: &str,
    patient: &NewPatient,
) -> rusqlite::Result<()> {
    let inserted = db.conn().execute(
        "INSERT INTO patient (id, person_id, practice_id, home_office_id) \
         SELECT ?1, ?2, ?3, office.id FROM office WHERE office.id = ?4 AND office.practice_id = ?3",
        params![
            patient_id,
            patient.person_id,
            patient.practice_id,
            patient.home_office_id,
        ],
    )?;
    if inserted == 1 {
        Ok(())
    } else {
        Err(rusqlite::Error::StatementChangedRows(inserted))
    }
}

pub(crate) fn insert_office_chart(db: &Db, patient_id: &str) -> rusqlite::Result<()> {
    let chart_id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO chart (id, patient_id, role, document_folder) VALUES (?1, ?2, ?3, ?1)",
        params![chart_id, patient_id, OFFICE_CHART_ROLE],
    )?;
    Ok(())
}

pub(crate) fn active_patients_for_guarantor(
    db: &Db,
    responsible_expr: &str,
    guarantor_person_id: &str,
) -> rusqlite::Result<Vec<(String, String)>> {
    let mut statement = db.conn().prepare(&format!(
        "SELECT patient.id, person.first_name, person.last_name \
         FROM patient \
         JOIN person ON person.id = patient.person_id \
         WHERE patient.record_state = ?2 \
           AND {responsible_expr} = ?1 \
         ORDER BY patient.person_id = ?1 DESC, person.last_name, person.first_name, patient.id",
    ))?;
    statement
        .query_map(params![guarantor_person_id, ACTIVE_STATE], |row| {
            Ok((
                row.get::<_, String>(0)?,
                display_name(&row.get::<_, String>(1)?, &row.get::<_, String>(2)?),
            ))
        })?
        .collect()
}

struct ActivePersonRecord {
    birth_date: Option<NaiveDate>,
    sex: Option<String>,
    deceased_on: Option<String>,
}

fn active_person_record(db: &Db, person_id: &str) -> Result<ActivePersonRecord, PersonError> {
    let (record, state) = db
        .conn()
        .query_row(
            "SELECT birth_date, sex, deceased_on, record_state FROM person WHERE id = ?1",
            [person_id],
            |row| {
                Ok((
                    ActivePersonRecord {
                        birth_date: row.get::<_, Option<SqlDate>>(0)?.map(|date| date.0),
                        sex: row.get(1)?,
                        deceased_on: row.get(2)?,
                    },
                    row.get::<_, String>(3)?,
                ))
            },
        )
        .optional()?
        .ok_or(PersonError::UnknownPerson)?;
    if state == ACTIVE_STATE {
        Ok(record)
    } else {
        Err(PersonError::PersonNotActive)
    }
}

pub(crate) fn patient_of_person(db: &Db, person_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT id FROM patient WHERE person_id = ?1",
            [person_id],
            |row| row.get(0),
        )
        .optional()
}

fn patient_of_contact_point(db: &Db, contact_point_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT patient.id FROM contact_point \
             JOIN patient ON patient.person_id = contact_point.person_id \
             WHERE contact_point.id = ?1",
            [contact_point_id],
            |row| row.get(0),
        )
        .optional()
}

pub fn set_person_sex(
    db: &Db,
    request: &CommandRequest,
    person_id: &str,
    sex: Option<PersonSex>,
) -> Result<String, CommandError> {
    let patient_id = patient_of_person(db, person_id)?;
    commands::run_refusable(
        db,
        SET_PERSON_SEX,
        request,
        EDIT,
        patient_id.as_deref(),
        |db, command_id| write_person_sex(db, request, person_id, sex, command_id),
    )
}

fn write_person_sex(
    db: &Db,
    request: &CommandRequest,
    person_id: &str,
    sex: Option<PersonSex>,
    command_id: &str,
) -> Result<String, PersonError> {
    let record = active_person_record(db, person_id)?;
    let next_sex = sex.map(PersonSex::as_str);
    db.conn().execute(
        "UPDATE person SET sex = ?2 WHERE id = ?1",
        params![person_id, next_sex],
    )?;
    commands::record_changes(
        db,
        command_id,
        &[Change::of(SEX_FIELD, record.sex, next_sex)],
    )?;
    let patient_id = patient_of_person(db, person_id)?;
    commands::audit_success(
        db,
        request,
        SET_PERSON_SEX,
        PERSON_TABLE,
        person_id,
        patient_id.as_deref(),
        command_id,
    )?;
    Ok(person_id.to_string())
}

pub fn record_person_deceased(
    db: &Db,
    request: &CommandRequest,
    person_id: &str,
    deceased_on: NaiveDate,
) -> Result<String, CommandError> {
    let patient_id = patient_of_person(db, person_id)?;
    commands::run_refusable(
        db,
        RECORD_PERSON_DECEASED,
        request,
        EDIT,
        patient_id.as_deref(),
        |db, command_id| write_person_deceased(db, request, person_id, deceased_on, command_id),
    )
}

fn write_person_deceased(
    db: &Db,
    request: &CommandRequest,
    person_id: &str,
    deceased_on: NaiveDate,
    command_id: &str,
) -> Result<String, PersonError> {
    let record = active_person_record(db, person_id)?;
    if record.birth_date.is_some_and(|born| deceased_on < born) {
        return Err(PersonError::DeceasedBeforeBirthDate);
    }
    let next_deceased = date_text(deceased_on);
    db.conn().execute(
        "UPDATE person SET deceased_on = ?2 WHERE id = ?1",
        params![person_id, SqlDate(deceased_on)],
    )?;
    commands::record_changes(
        db,
        command_id,
        &[Change::of(
            DECEASED_ON_FIELD,
            record.deceased_on,
            Some(next_deceased),
        )],
    )?;
    let patient_id = patient_of_person(db, person_id)?;
    commands::audit_success(
        db,
        request,
        RECORD_PERSON_DECEASED,
        PERSON_TABLE,
        person_id,
        patient_id.as_deref(),
        command_id,
    )?;
    Ok(person_id.to_string())
}

pub fn add_contact_point(
    db: &Db,
    request: &CommandRequest,
    input: &NewContactPoint,
) -> Result<String, CommandError> {
    let patient_id = patient_of_person(db, input.person_id)?;
    commands::run_refusable(
        db,
        ADD_CONTACT_POINT,
        request,
        EDIT,
        patient_id.as_deref(),
        |db, command_id| write_contact_point(db, request, input, command_id),
    )
}

fn write_contact_point(
    db: &Db,
    request: &CommandRequest,
    input: &NewContactPoint,
    command_id: &str,
) -> Result<String, PersonError> {
    active_person_record(db, input.person_id)?;
    let value = input.value.trim();
    if value.is_empty() {
        return Err(PersonError::ContactPointValueEmpty);
    }
    if input.rank < 1 {
        return Err(PersonError::ContactPointRankInvalid);
    }
    if input
        .effective_to
        .is_some_and(|end| end < input.effective_from)
    {
        return Err(PersonError::ContactPointEffectiveRangeInvalid);
    }
    let id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO contact_point \
         (id, person_id, kind, value, use, rank, effective_from, effective_to, command_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            id,
            input.person_id,
            input.kind,
            value,
            input.use_kind,
            input.rank,
            SqlDate(input.effective_from),
            input.effective_to.map(SqlDate),
            command_id,
        ],
    )?;
    let patient_id = patient_of_person(db, input.person_id)?;
    commands::audit_success(
        db,
        request,
        ADD_CONTACT_POINT,
        CONTACT_POINT_TABLE,
        &id,
        patient_id.as_deref(),
        command_id,
    )?;
    Ok(id)
}

pub fn end_contact_point(
    db: &Db,
    request: &CommandRequest,
    contact_point_id: &str,
    effective_to: NaiveDate,
) -> Result<String, CommandError> {
    let patient_id = patient_of_contact_point(db, contact_point_id)?;
    commands::run_refusable(
        db,
        END_CONTACT_POINT,
        request,
        EDIT,
        patient_id.as_deref(),
        |db, command_id| {
            write_end_contact_point(db, request, contact_point_id, effective_to, command_id)
        },
    )
}

fn write_end_contact_point(
    db: &Db,
    request: &CommandRequest,
    contact_point_id: &str,
    effective_to: NaiveDate,
    command_id: &str,
) -> Result<String, PersonError> {
    let (person_id, effective_from, existing_end): (String, NaiveDate, Option<NaiveDate>) = db
        .conn()
        .query_row(
            "SELECT person_id, effective_from, effective_to FROM contact_point WHERE id = ?1",
            [contact_point_id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get::<_, SqlDate>(1)?.0,
                    row.get::<_, Option<SqlDate>>(2)?.map(|date| date.0),
                ))
            },
        )
        .optional()?
        .ok_or(PersonError::UnknownContactPoint)?;
    active_person_record(db, &person_id)?;
    if existing_end.is_some() {
        return Err(PersonError::ContactPointAlreadyEnded);
    }
    if effective_to < effective_from {
        return Err(PersonError::ContactPointEffectiveRangeInvalid);
    }
    db.conn().execute(
        "UPDATE contact_point SET effective_to = ?2 WHERE id = ?1",
        params![contact_point_id, SqlDate(effective_to)],
    )?;
    commands::record_changes(
        db,
        command_id,
        &[Change::of(
            EFFECTIVE_TO_FIELD,
            None::<String>,
            Some(date_text(effective_to)),
        )],
    )?;
    let patient_id = patient_of_person(db, &person_id)?;
    commands::audit_success(
        db,
        request,
        END_CONTACT_POINT,
        CONTACT_POINT_TABLE,
        contact_point_id,
        patient_id.as_deref(),
        command_id,
    )?;
    Ok(contact_point_id.to_string())
}

pub fn person_contact_points(
    db: &Db,
    reader: &Reader,
    person_id: &str,
) -> Result<Vec<ContactPoint>, CommandError> {
    commands::authorize_read(
        db,
        reader,
        PERSON_CONTACT_POINTS,
        VIEW,
        ReadTarget::Scope {
            table: PERSON_TABLE,
            id: person_id,
        },
    )?;
    Ok(db.in_transaction(|db| {
        let mut active_stmt = db.conn().prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM person WHERE id = ?1 AND record_state = ?2)",
        )?;
        let active: bool =
            active_stmt.query_row(params![person_id, ACTIVE_STATE], |row| row.get(0))?;
        if !active {
            return Ok(Vec::new());
        }
        let mut statement = db.conn().prepare_cached(
            "SELECT id, person_id, kind, value, use, rank, effective_from, effective_to \
             FROM contact_point \
             WHERE person_id = ?1 \
             ORDER BY rank ASC, effective_from ASC, id ASC",
        )?;
        let points = statement
            .query_map([person_id], |row| {
                Ok(ContactPoint {
                    id: row.get(0)?,
                    person_id: row.get(1)?,
                    kind: row.get(2)?,
                    value: row.get(3)?,
                    use_kind: row.get(4)?,
                    rank: row.get(5)?,
                    effective_from: row.get::<_, SqlDate>(6)?.0,
                    effective_to: row.get::<_, Option<SqlDate>>(7)?.map(|date| date.0),
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let patient_id = patient_of_person(db, person_id)?;
        commands::audit_read(
            db,
            reader.user_id,
            PERSON_CONTACT_POINTS,
            PERSON_TABLE,
            person_id,
            patient_id.as_deref(),
            ReadOutcome::Success,
        )?;
        Ok::<_, rusqlite::Error>(points)
    })?)
}
