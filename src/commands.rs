use std::collections::BTreeSet;
use std::ops::Deref;

use rusqlite::{OptionalExtension, params};

use crate::access::AccessError;
use crate::adjustments::AdjustmentError;
use crate::api_clients::ApiClientError;
use crate::benefit_year::AccumulatorError;
use crate::breakglass::{self, BreakglassError};
use crate::charges::ChargeError;
use crate::claims::ClaimError;
use crate::clinical::{self, ClinicalError};
use crate::close::CloseError;
use crate::coverage::CoverageError;
use crate::credentials::CredentialError;
use crate::dates::SqlInstant;
use crate::db::{Db, SYSTEM_USER_ID};
use crate::documents::DocumentError;
use crate::exceptions::ExceptionError;
use crate::fee_catalog::FeeCatalogError;
use crate::forms::FormError;
use crate::good_faith::GoodFaithError;
use crate::hours::HoursError;
use crate::ids::new_ulid;
use crate::imaging_bridge::ImagingBridgeError;
use crate::imports::ImportError;
use crate::integrations::IntegrationError;
use crate::journal::JournalError;
use crate::local_time::ZoneError;
use crate::membership::MembershipError;
use crate::messaging::MessagingError;
use crate::offline_clock::{self, OfflineClockError};
use crate::online_intake::OnlineIntakeError;
use crate::organization::SetupError;
use crate::patient_merge::PatientMergeError;
use crate::patients::PersonError;
use crate::payment_plans::PaymentPlanError;
use crate::perio::PerioError;
use crate::permissions::{self, Access, Original, Permission};
use crate::practice_preferences::PracticePreferenceError;
use crate::predeterminations::PredeterminationError;
use crate::prescriptions::PrescriptionError;
use crate::procedure_codes::EditionError;
use crate::recall_types::RecallTypeError;
use crate::receipts::ReceiptError;
use crate::record_bundle::RecordBundleError;
use crate::referrals::ReferralError;
use crate::registration::RegistrationError;
use crate::reliability::ReliabilityError;
use crate::reports::DepositError;
use crate::saved_worklists::SavedWorklistError;
use crate::schedule::BookingError;
use crate::second_factor::SecondFactorError;
use crate::sessions::SessionError;
use crate::tasks::TaskError;
use crate::users::{self, SignInError};
use crate::verifications::VerificationError;
use crate::waitlist_policy::WaitlistPolicyError;
use crate::web_staging::WebStagingError;
use crate::workflows::WorkflowError;
use crate::worklist_batch::WorklistBatchError;

const COMMAND_TABLE: &str = "command";
const CHART_TABLE: &str = "chart";
const PATIENT_TABLE: &str = "patient";
const PERSON_TABLE: &str = "person";
const STAFF_TASK_TABLE: &str = "staff_task";
const QUERY_TARGET_TABLE: &str = "query";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandRequest<'a> {
    pub user_id: &'a str,
    pub idempotency_key: &'a str,
    pub request_hash: &'a str,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Command {
    id: String,
    user_id: String,
}

impl Command {
    fn new(id: String, user_id: &str) -> Self {
        Command {
            id,
            user_id: user_id.to_string(),
        }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn user_id(&self) -> &str {
        &self.user_id
    }
}

impl Deref for Command {
    type Target = str;

    fn deref(&self) -> &str {
        &self.id
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reader<'a> {
    pub user_id: &'a str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadTarget<'a> {
    Chart(&'a str),
    ChartRow { table: &'a str, id: &'a str },
    Scope { table: &'a str, id: &'a str },
    Query,
}

impl ReadTarget<'_> {
    fn patient_id(self, db: &Db) -> rusqlite::Result<Option<String>> {
        match self {
            ReadTarget::Chart(chart_id) => db
                .conn()
                .query_row(
                    "SELECT patient_id FROM chart WHERE id = ?1",
                    [chart_id],
                    |row| row.get(0),
                )
                .optional(),
            ReadTarget::ChartRow { table, id } => db
                .conn()
                .query_row(
                    &format!(
                        "SELECT chart.patient_id FROM {table} \
                         JOIN chart ON chart.id = {table}.chart_id WHERE {table}.id = ?1"
                    ),
                    [id],
                    |row| row.get(0),
                )
                .optional(),
            ReadTarget::Scope { table, id } if table == PATIENT_TABLE => db
                .conn()
                .query_row("SELECT id FROM patient WHERE id = ?1", [id], |row| {
                    row.get(0)
                })
                .optional(),
            ReadTarget::Scope { table, id } if table == PERSON_TABLE => db
                .conn()
                .query_row("SELECT id FROM patient WHERE person_id = ?1", [id], |row| {
                    row.get(0)
                })
                .optional(),
            ReadTarget::Scope { table, id } if table == STAFF_TASK_TABLE => db
                .conn()
                .query_row(
                    "SELECT patient_id FROM staff_task WHERE id = ?1",
                    [id],
                    |row| row.get::<_, Option<String>>(0),
                )
                .optional()
                .map(Option::flatten),
            ReadTarget::Scope { .. } | ReadTarget::Query => Ok(None),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadOutcome {
    Success,
    Failed,
    Denied(Permission),
}

impl ReadOutcome {
    fn as_str(self) -> &'static str {
        match self {
            ReadOutcome::Success => "success",
            ReadOutcome::Failed => "failed",
            ReadOutcome::Denied(_) => "denied",
        }
    }

    fn missing_permission(self) -> Option<&'static str> {
        match self {
            ReadOutcome::Success | ReadOutcome::Failed => None,
            ReadOutcome::Denied(permission) => Some(permission.as_str()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Caller<'a> {
    User {
        accesses: &'a [Access<'a>],
        original: Option<Original<'a>>,
    },
    PracticeWide {
        permission: Permission,
    },
    System,
}

#[derive(Debug)]
pub enum CommandError {
    SystemUser,
    UnknownUser,
    Deactivated,
    Forbidden {
        permission: Permission,
    },
    IdempotencyKeyReused {
        stored_command_id: String,
    },
    OfflineClockSkewExceeded {
        office_pc_id: String,
        skew_ms: i64,
        limit_ms: i64,
    },
    OfflineClock(OfflineClockError),
    Booking(BookingError),
    Clinical(ClinicalError),
    Charge(ChargeError),
    Adjustment(AdjustmentError),
    PatientMerge(PatientMergeError),
    Journal(JournalError),
    Receipt(ReceiptError),
    RecordBundle(RecordBundleError),
    Deposit(DepositError),
    Close(CloseError),
    PaymentPlan(PaymentPlanError),
    Coverage(CoverageError),
    Registration(RegistrationError),
    Referral(ReferralError),
    Person(PersonError),
    Claim(ClaimError),
    Predetermination(PredeterminationError),
    Prescription(PrescriptionError),
    Verification(VerificationError),
    Accumulator(AccumulatorError),
    Document(DocumentError),
    Form(FormError),
    Perio(PerioError),
    Import(ImportError),
    Edition(EditionError),
    FeeCatalog(FeeCatalogError),
    GoodFaith(GoodFaithError),
    Membership(MembershipError),
    Messaging(MessagingError),
    Zone(ZoneError),
    Credential(CredentialError),
    Access(AccessError),
    Setup(SetupError),
    Hours(HoursError),
    Breakglass(BreakglassError),
    SecondFactor(SecondFactorError),
    Session(SessionError),
    WaitlistPolicy(WaitlistPolicyError),
    OnlineIntake(OnlineIntakeError),
    ApiClient(ApiClientError),
    ImagingBridge(ImagingBridgeError),
    Integration(IntegrationError),
    PracticePreference(PracticePreferenceError),
    WebStaging(WebStagingError),
    RecallType(RecallTypeError),
    Reliability(ReliabilityError),
    Task(TaskError),
    Exception(ExceptionError),
    SavedWorklist(SavedWorklistError),
    Workflow(WorkflowError),
    WorklistBatch(WorklistBatchError),
    Database(rusqlite::Error),
    FailureNotAudited {
        failure: Box<CommandError>,
        audit: rusqlite::Error,
    },
}

macro_rules! command_error_impl {
    (db: $err:ty $(,)?) => {
        impl From<rusqlite::Error> for $err {
            fn from(failure: rusqlite::Error) -> Self {
                Self::Database(failure)
            }
        }
    };

    (zone: $err:ty $(,)?) => {
        impl From<crate::local_time::ZoneError> for $err {
            fn from(failure: crate::local_time::ZoneError) -> Self {
                match failure {
                    crate::local_time::ZoneError::Database(inner) => Self::Database(inner),
                    other => Self::Zone(other),
                }
            }
        }
    };

    (zone_wrap: $err:ty $(,)?) => {
        impl From<crate::local_time::ZoneError> for $err {
            fn from(failure: crate::local_time::ZoneError) -> Self {
                Self::Zone(failure)
            }
        }
    };

    (zone_office: $err:ty $(,)?) => {
        impl From<crate::local_time::ZoneError> for $err {
            fn from(failure: crate::local_time::ZoneError) -> Self {
                match failure {
                    crate::local_time::ZoneError::Database(inner) => Self::Database(inner),
                    crate::local_time::ZoneError::UnknownOffice => Self::UnknownOffice,
                    other => Self::Zone(other),
                }
            }
        }
    };

    (direct: $err:ty => $variant:ident $(,)?) => {
        impl From<$err> for crate::commands::CommandError {
            fn from(failure: $err) -> Self {
                crate::commands::CommandError::$variant(failure)
            }
        }
    };

    (
        $err:ident => $variant:ident
        $(, zone: $zone_mode:ident)?
        $(, into: [$($into_var:ident),+ $(,)?])?
        $(, boxed_into: [$($box_var:ident),+ $(,)?])?
        $(,)?
    ) => {
        crate::commands::command_error_impl!(db: $err);
        $(crate::commands::command_error_impl!($zone_mode: $err);)?

        impl From<$err> for crate::commands::CommandError {
            fn from(failure: $err) -> Self {
                match failure {
                    $err::Database(inner) => crate::commands::CommandError::Database(inner),
                    $($($err::$into_var(inner) => inner.into(),)+)?
                    $($($err::$box_var(inner) => (*inner).into(),)+)?
                    other => crate::commands::CommandError::$variant(other),
                }
            }
        }
    };
}
pub(crate) use command_error_impl;

command_error_impl!(db: CommandError);
command_error_impl!(zone: CommandError);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FailureOutcome {
    Failed,
    Denied,
}

impl FailureOutcome {
    fn as_str(self) -> &'static str {
        match self {
            FailureOutcome::Failed => "failed",
            FailureOutcome::Denied => "denied",
        }
    }
}

struct StoredCommand {
    id: String,
    request_hash: String,
    result: String,
}

enum EntryError {
    Command(&'static str, CommandError),
    Database(rusqlite::Error),
}

command_error_impl!(db: EntryError);

pub fn run_chart_entry<T>(
    db: &Db,
    request: &CommandRequest,
    chart_id: &str,
    entry: impl FnOnce(&Db) -> Result<T, (&'static str, CommandError)>,
) -> Result<T, CommandError> {
    let patient_id = clinical::patient_of_chart(db, chart_id)?;
    run_entry(db, request, patient_id.as_deref(), entry)
}

pub fn require_before_chart_lookup(
    db: &Db,
    operation: &str,
    request: &CommandRequest,
    access: Access,
    chart_id: &str,
) -> Result<(), CommandError> {
    let patient_id = clinical::patient_of_chart(db, chart_id)?;
    let patient_id = patient_id.as_deref();
    sign_in(db, request.user_id)
        .and_then(|()| require_permission(db, request.user_id, &access))
        .map_err(|failure| match new_ulid(db) {
            Ok(attempted_command_id) => audit_failure(
                db,
                operation,
                request,
                patient_id,
                &attempted_command_id,
                failure,
            ),
            Err(unwritten) => CommandError::Database(unwritten),
        })
}

pub fn missing_command_error() -> CommandError {
    CommandError::Database(rusqlite::Error::QueryReturnedNoRows)
}

pub fn run_entry<T>(
    db: &Db,
    request: &CommandRequest,
    patient_id: Option<&str>,
    entry: impl FnOnce(&Db) -> Result<T, (&'static str, CommandError)>,
) -> Result<T, CommandError> {
    match db
        .in_transaction(|db| entry(db).map_err(|failure| EntryError::Command(failure.0, failure.1)))
    {
        Ok(value) => Ok(value),
        Err(EntryError::Command(operation, failure)) => Err(audit_failure(
            db,
            operation,
            request,
            patient_id,
            &new_ulid(db)?,
            failure,
        )),
        Err(EntryError::Database(failure)) => Err(CommandError::Database(failure)),
    }
}

pub fn run(
    db: &Db,
    operation: &str,
    request: &CommandRequest,
    access: Access,
    write: impl FnOnce(&Db, &Command) -> rusqlite::Result<String>,
) -> Result<String, CommandError> {
    run_for_patient(db, operation, request, access, None, write)
}

pub fn run_for_patient(
    db: &Db,
    operation: &str,
    request: &CommandRequest,
    access: Access,
    patient_id: Option<&str>,
    write: impl FnOnce(&Db, &Command) -> rusqlite::Result<String>,
) -> Result<String, CommandError> {
    run_refusable(db, operation, request, access, patient_id, write)
}

pub fn run_refusable<E: Into<CommandError>>(
    db: &Db,
    operation: &str,
    request: &CommandRequest,
    access: Access,
    patient_id: Option<&str>,
    write: impl FnOnce(&Db, &Command) -> Result<String, E>,
) -> Result<String, CommandError> {
    run_refusable_all(db, operation, request, &[access], patient_id, write)
}

pub fn run_refusable_practice_wide<E: Into<CommandError>>(
    db: &Db,
    operation: &str,
    request: &CommandRequest,
    permission: Permission,
    patient_id: Option<&str>,
    write: impl FnOnce(&Db, &Command) -> Result<String, E>,
) -> Result<String, CommandError> {
    run_as(
        db,
        Caller::PracticeWide { permission },
        operation,
        request,
        patient_id,
        write,
    )
}

pub fn run_refusable_all<E: Into<CommandError>>(
    db: &Db,
    operation: &str,
    request: &CommandRequest,
    accesses: &[Access],
    patient_id: Option<&str>,
    write: impl FnOnce(&Db, &Command) -> Result<String, E>,
) -> Result<String, CommandError> {
    run_as(
        db,
        Caller::User {
            accesses,
            original: None,
        },
        operation,
        request,
        patient_id,
        write,
    )
}

pub fn run_authenticated<E: Into<CommandError>>(
    db: &Db,
    operation: &str,
    request: &CommandRequest,
    write: impl FnOnce(&Db, &Command) -> Result<String, E>,
) -> Result<String, CommandError> {
    run_as(
        db,
        Caller::User {
            accesses: &[],
            original: None,
        },
        operation,
        request,
        None,
        write,
    )
}

pub fn run_refusable_at_offices<E: Into<CommandError>>(
    db: &Db,
    operation: &str,
    request: &CommandRequest,
    permission: Permission,
    office_ids: &[String],
    patient_id: Option<&str>,
    write: impl FnOnce(&Db, &Command) -> Result<String, E>,
) -> Result<String, CommandError> {
    run_as(
        db,
        Caller::User {
            accesses: &accesses_at(permission, office_ids),
            original: None,
        },
        operation,
        request,
        patient_id,
        write,
    )
}

pub fn run_on_original<E: Into<CommandError>>(
    db: &Db,
    operation: &str,
    request: &CommandRequest,
    accesses: &[Access],
    original: Original,
    patient_id: Option<&str>,
    write: impl FnOnce(&Db, &Command) -> Result<String, E>,
) -> Result<String, CommandError> {
    run_as(
        db,
        Caller::User {
            accesses,
            original: Some(original),
        },
        operation,
        request,
        patient_id,
        write,
    )
}

pub fn accesses_at(permission: Permission, office_ids: &[String]) -> Vec<Access<'_>> {
    let mut accesses: Vec<Access> = office_ids
        .iter()
        .map(|office_id| Access {
            permission,
            office_id: Some(office_id),
        })
        .collect();
    if accesses.is_empty() {
        accesses.push(Access {
            permission,
            office_id: None,
        });
    }
    accesses
}

pub fn run_as_system<E: Into<CommandError>>(
    db: &Db,
    operation: &str,
    idempotency_key: &str,
    request_hash: &str,
    write: impl FnOnce(&Db, &CommandRequest, &Command) -> Result<String, E>,
) -> Result<String, CommandError> {
    let request = CommandRequest {
        user_id: SYSTEM_USER_ID,
        idempotency_key,
        request_hash,
    };
    run_as(
        db,
        Caller::System,
        operation,
        &request,
        None,
        |db, command_id| write(db, &request, command_id),
    )
}

fn run_as<E: Into<CommandError>>(
    db: &Db,
    caller: Caller,
    operation: &str,
    request: &CommandRequest,
    patient_id: Option<&str>,
    write: impl FnOnce(&Db, &Command) -> Result<String, E>,
) -> Result<String, CommandError> {
    let command = Command::new(new_ulid(db)?, request.user_id);
    db.in_transaction(|db| execute(db, caller, operation, request, &command, write))
        .map_err(|failure| audit_failure(db, operation, request, patient_id, command.id(), failure))
}

pub fn sign_in(db: &Db, user_id: &str) -> Result<(), CommandError> {
    users::sign_in(db, user_id)
        .map(|_| ())
        .map_err(|refusal| match refusal {
            SignInError::SystemUser => CommandError::SystemUser,
            SignInError::UnknownUser => CommandError::UnknownUser,
            SignInError::Deactivated => CommandError::Deactivated,
            SignInError::Database(failure) => CommandError::Database(failure),
        })
}

fn execute<E: Into<CommandError>>(
    db: &Db,
    caller: Caller,
    operation: &str,
    request: &CommandRequest,
    command: &Command,
    write: impl FnOnce(&Db, &Command) -> Result<String, E>,
) -> Result<String, CommandError> {
    match caller {
        Caller::User { accesses, original } => {
            sign_in(db, request.user_id)?;
            for access in accesses {
                match original {
                    None => require_permission(db, request.user_id, access)?,
                    Some(original) => require_permission_on(db, request.user_id, access, original)?,
                }
            }
        }
        Caller::PracticeWide { permission } => {
            sign_in(db, request.user_id)?;
            if !permissions::permits_practice_wide(db, request.user_id, permission)? {
                return Err(CommandError::Forbidden { permission });
            }
        }
        Caller::System => {}
    }
    if let Some(stored) = stored_command(db, operation, request)? {
        if stored.request_hash == request.request_hash {
            return Ok(stored.result);
        }
        return Err(CommandError::IdempotencyKeyReused {
            stored_command_id: stored.id,
        });
    }
    let offline_clock_skew_ms = match db.offline_mode() {
        Some(mode) if offline_clock::exceeds_limit(mode.skew_ms, mode.limit_ms) => {
            return Err(CommandError::OfflineClockSkewExceeded {
                office_pc_id: mode.office_pc_id,
                skew_ms: mode.skew_ms,
                limit_ms: mode.limit_ms,
            });
        }
        Some(mode) => Some(mode.skew_ms),
        None => None,
    };
    db.conn().execute(
        "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at, offline_clock_skew_ms) \
         VALUES (?1, ?2, ?3, ?4, ?5, '', ?6, ?7)",
        params![
            command.id(),
            request.user_id,
            operation,
            request.idempotency_key,
            request.request_hash,
            SqlInstant(db.now_utc()),
            offline_clock_skew_ms,
        ],
    )?;
    let result = write(db, command).map_err(Into::<CommandError>::into)?;
    db.conn().execute(
        "UPDATE command SET result = ?1 WHERE id = ?2",
        params![result, command.id()],
    )?;
    db.mark_command_written();
    Ok(result)
}

pub fn require_permission(db: &Db, user_id: &str, access: &Access) -> Result<(), CommandError> {
    if permissions::permits(db, user_id, access)? {
        Ok(())
    } else {
        Err(CommandError::Forbidden {
            permission: access.permission,
        })
    }
}

fn require_permission_on(
    db: &Db,
    user_id: &str,
    access: &Access,
    original: Original,
) -> Result<(), CommandError> {
    match permissions::missing_on_original(db, user_id, access, original)? {
        None => Ok(()),
        Some(permission) => Err(CommandError::Forbidden { permission }),
    }
}

pub fn audit_success(
    db: &Db,
    request: &CommandRequest,
    action: &str,
    target_table: &str,
    target_id: &str,
    patient_id: Option<&str>,
    command_id: &str,
) -> rusqlite::Result<()> {
    audit_success_with_reason(
        db,
        request,
        action,
        target_table,
        target_id,
        patient_id,
        command_id,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn audit_success_with_reason(
    db: &Db,
    request: &CommandRequest,
    action: &str,
    target_table: &str,
    target_id: &str,
    patient_id: Option<&str>,
    command_id: &str,
    reason: Option<&str>,
) -> rusqlite::Result<()> {
    let reason = reason.map(str::trim).filter(|text| !text.is_empty());
    let mut statement = db.conn().prepare_cached(
        "INSERT INTO audit_event \
         (id, position, occurred_at, user_id, action, target_table, target_id, patient_id, command_id, outcome, reason) \
         VALUES (?8, (SELECT COALESCE(MAX(position), 0) + 1 FROM audit_event), ?1, ?2, ?3, ?4, ?5, ?6, ?7, 'success', ?9)",
    )?;
    statement.execute(params![
        SqlInstant(db.now_utc()),
        request.user_id,
        action,
        target_table,
        target_id,
        patient_id,
        command_id,
        new_ulid(db)?,
        reason,
    ])?;
    Ok(())
}

pub fn read<T, E: Into<CommandError>>(
    db: &Db,
    reader: &Reader,
    operation: &str,
    access: Access,
    target: ReadTarget,
    read: impl FnOnce(&Db) -> Result<T, E>,
) -> Result<T, CommandError> {
    authorize_read(db, reader, operation, access, target)?;
    db.in_transaction(|db| {
        let value = read(db).map_err(Into::into)?;
        audit_opened(db, reader, operation, target, ReadOutcome::Success)?;
        Ok(value)
    })
}

pub fn read_at_offices<T, E: Into<CommandError>>(
    db: &Db,
    reader: &Reader,
    operation: &str,
    permission: Permission,
    office_ids: &[String],
    target: ReadTarget,
    read: impl FnOnce(&Db) -> Result<T, E>,
) -> Result<T, CommandError> {
    for access in accesses_at(permission, office_ids) {
        authorize_read(db, reader, operation, access, target)?;
    }
    db.in_transaction(|db| {
        let value = read(db).map_err(Into::into)?;
        audit_opened(db, reader, operation, target, ReadOutcome::Success)?;
        Ok(value)
    })
}

pub fn read_or_audit_failure<T, E: Into<CommandError>>(
    db: &Db,
    reader: &Reader,
    operation: &str,
    access: Access,
    target: ReadTarget,
    read: impl FnOnce(&Db) -> Result<T, E>,
    audited_as_failed: impl FnOnce(&CommandError) -> bool,
) -> Result<T, CommandError> {
    let result = self::read(db, reader, operation, access, target, read);
    if let Err(failure) = &result
        && audited_as_failed(failure)
    {
        db.in_transaction(|db| audit_opened(db, reader, operation, target, ReadOutcome::Failed))?;
    }
    result
}

pub fn read_at_held_offices<T, E: Into<CommandError>>(
    db: &Db,
    reader: &Reader,
    operation: &str,
    access: Access,
    target: ReadTarget,
    read_rows: impl FnOnce(&Db, &BTreeSet<String>) -> Result<T, E>,
) -> Result<T, CommandError> {
    read(db, reader, operation, access, target, |db| {
        let held = match target.patient_id(db)? {
            Some(patient_id) => {
                PatientSight::of(db, reader.user_id, &patient_id)?.offices(db, access.permission)?
            }
            None => permissions::offices_permitting(db, reader.user_id, access.permission)?,
        };
        read_rows(db, &held).map_err(Into::<CommandError>::into)
    })
}

pub fn authorize_read(
    db: &Db,
    reader: &Reader,
    operation: &str,
    access: Access,
    target: ReadTarget,
) -> Result<(), CommandError> {
    if read_permitted(db, reader, access, target)? {
        return Ok(());
    }
    let denied = ReadOutcome::Denied(access.permission);
    db.in_transaction(|db| audit_opened(db, reader, operation, target, denied))?;
    Err(CommandError::Forbidden {
        permission: access.permission,
    })
}

pub(crate) fn read_permitted(
    db: &Db,
    reader: &Reader,
    access: Access,
    target: ReadTarget,
) -> Result<bool, CommandError> {
    sign_in(db, reader.user_id)?;
    let permitted = if access.office_id.is_none()
        && access.permission == Permission::PatientView
        && !permissions::permits_practice_wide(db, reader.user_id, access.permission)?
    {
        match target.patient_id(db)? {
            Some(patient_id) => {
                let held = permissions::offices_permitting(db, reader.user_id, access.permission)?;
                !held.is_empty() && permissions::patient_visible_in_offices(db, &patient_id, &held)?
            }
            None => match target {
                ReadTarget::Scope {
                    table: "patient", ..
                } => false,
                _ => permissions::permits(db, reader.user_id, &access)?,
            },
        }
    } else {
        permissions::permits(db, reader.user_id, &access)?
    };
    Ok(permitted || opened_by_breakglass(db, reader, access, target)?)
}

fn opened_by_breakglass(
    db: &Db,
    reader: &Reader,
    access: Access,
    target: ReadTarget,
) -> rusqlite::Result<bool> {
    if !breakglass::window_grants(access.permission) {
        return Ok(false);
    }
    match target.patient_id(db)? {
        Some(patient_id) => breakglass::window_open(db, reader.user_id, &patient_id),
        None => Ok(false),
    }
}

pub(crate) struct PatientSight<'a> {
    user_id: &'a str,
    window_open: bool,
}

impl<'a> PatientSight<'a> {
    pub(crate) fn of(db: &Db, user_id: &'a str, patient_id: &str) -> rusqlite::Result<Self> {
        Ok(PatientSight {
            user_id,
            window_open: breakglass::window_open(db, user_id, patient_id)?,
        })
    }

    pub(crate) fn holds(&self, db: &Db, permission: Permission) -> rusqlite::Result<bool> {
        if self.window_open && breakglass::window_grants(permission) {
            return Ok(true);
        }
        permissions::permits(
            db,
            self.user_id,
            &Access {
                permission,
                office_id: None,
            },
        )
    }

    pub(crate) fn offices(
        &self,
        db: &Db,
        permission: Permission,
    ) -> rusqlite::Result<BTreeSet<String>> {
        if self.window_open && breakglass::window_grants(permission) {
            return all_office_ids(db);
        }
        permissions::offices_permitting(db, self.user_id, permission)
    }
}

fn all_office_ids(db: &Db) -> rusqlite::Result<BTreeSet<String>> {
    let mut statement = db.conn().prepare("SELECT id FROM office ORDER BY id")?;
    statement.query_map([], |row| row.get(0))?.collect()
}

fn audit_opened(
    db: &Db,
    reader: &Reader,
    operation: &str,
    target: ReadTarget,
    outcome: ReadOutcome,
) -> rusqlite::Result<()> {
    let (table, id) = match target {
        ReadTarget::Chart(chart_id) => (CHART_TABLE, chart_id),
        ReadTarget::ChartRow { table, id } | ReadTarget::Scope { table, id } => (table, id),
        ReadTarget::Query => (QUERY_TARGET_TABLE, operation),
    };
    let patient_id = target.patient_id(db)?;
    audit_read(
        db,
        reader.user_id,
        operation,
        table,
        id,
        patient_id.as_deref(),
        outcome,
    )
}

pub fn audit_read_once(
    db: &Db,
    user_id: &str,
    action: &str,
    target_table: &str,
    target_id: &str,
    patient_id: &str,
) -> rusqlite::Result<bool> {
    let today = db.now_utc().date().and_time(chrono::NaiveTime::MIN);
    let exists: bool = db.conn().query_row(
        "SELECT EXISTS(SELECT 1 FROM audit_event \
         WHERE user_id = ?1 AND action = ?2 AND patient_id = ?3 \
           AND command_id IS NULL AND outcome = 'success' AND occurred_at >= ?4)",
        params![user_id, action, patient_id, SqlInstant(today)],
        |row| row.get(0),
    )?;
    if exists {
        return Ok(false);
    }
    audit_read(
        db,
        user_id,
        action,
        target_table,
        target_id,
        Some(patient_id),
        ReadOutcome::Success,
    )?;
    Ok(true)
}

pub fn audit_read(
    db: &Db,
    user_id: &str,
    action: &str,
    target_table: &str,
    target_id: &str,
    patient_id: Option<&str>,
    outcome: ReadOutcome,
) -> rusqlite::Result<()> {
    audit_read_with_reason(
        db,
        user_id,
        action,
        target_table,
        target_id,
        patient_id,
        outcome,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn audit_read_with_reason(
    db: &Db,
    user_id: &str,
    action: &str,
    target_table: &str,
    target_id: &str,
    patient_id: Option<&str>,
    outcome: ReadOutcome,
    reason: Option<&str>,
) -> rusqlite::Result<()> {
    db.conn().execute(
        "INSERT INTO audit_event \
         (id, position, occurred_at, user_id, action, target_table, target_id, patient_id, outcome, permission, reason) \
         VALUES (?9, (SELECT COALESCE(MAX(position), 0) + 1 FROM audit_event), ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?10)",
        params![
            SqlInstant(db.now_utc()),
            user_id,
            action,
            target_table,
            target_id,
            patient_id,
            outcome.as_str(),
            outcome.missing_permission(),
            new_ulid(db)?,
            reason,
        ],
    )?;
    Ok(())
}

pub(crate) struct Change {
    pub field: &'static str,
    pub prior: Option<String>,
    pub new: Option<String>,
}

impl Change {
    pub(crate) fn of(
        field: &'static str,
        prior: Option<impl ToString>,
        new: Option<impl ToString>,
    ) -> Self {
        Change {
            field,
            prior: prior.map(|value| value.to_string()),
            new: new.map(|value| value.to_string()),
        }
    }
}

pub(crate) fn changes_between(
    fields: &[&'static str],
    prior: &[Option<String>],
    new: &[Option<String>],
) -> Vec<Change> {
    fields
        .iter()
        .zip(prior.iter().zip(new))
        .map(|(field, (prior, new))| Change::of(field, prior.as_deref(), new.as_deref()))
        .collect()
}

pub(crate) fn record_changes(
    db: &Db,
    command_id: &str,
    changes: &[Change],
) -> rusqlite::Result<()> {
    for change in changes.iter().filter(|change| change.prior != change.new) {
        db.conn().execute(
            "INSERT INTO audit_change (command_id, position, field, prior_value, new_value) \
             VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM audit_change WHERE command_id = ?1), ?2, ?3, ?4)",
            params![command_id, change.field, change.prior, change.new],
        )?;
    }
    Ok(())
}

pub(crate) fn record_field_changes(
    db: &Db,
    command_id: &str,
    changes: &[(String, Option<String>, Option<String>)],
) -> rusqlite::Result<()> {
    for (field, prior, new) in changes.iter().filter(|(_, prior, new)| prior != new) {
        db.conn().execute(
            "INSERT INTO audit_change (command_id, position, field, prior_value, new_value) \
             VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM audit_change WHERE command_id = ?1), ?2, ?3, ?4)",
            params![command_id, field, prior, new],
        )?;
    }
    Ok(())
}

pub(crate) struct ReportExportAudit<'a> {
    pub user_id: &'a str,
    pub patient_id: Option<&'a str>,
    pub practice_id: &'a str,
    pub report: &'a str,
    pub query: &'a str,
    pub row_count: i64,
    pub columns: &'a [String],
    pub phi: bool,
}

pub(crate) fn audit_report_export(db: &Db, record: &ReportExportAudit) -> rusqlite::Result<()> {
    let now = SqlInstant(db.now_utc());
    let audit_id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO audit_event \
         (id, position, occurred_at, user_id, action, target_table, target_id, patient_id, outcome, permission) \
         VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM audit_event), ?2, ?3, 'export_report', 'practice', ?4, NULL, 'success', NULL)",
        params![audit_id, now, record.user_id, record.practice_id],
    )?;
    record_report_export(db, now, record)?;
    Ok(())
}

pub(crate) fn record_report_export(
    db: &Db,
    now: SqlInstant,
    record: &ReportExportAudit,
) -> rusqlite::Result<String> {
    let export_id = new_ulid(db)?;
    let columns_json = json_array_text(db, record.columns)?;
    db.conn().execute(
        "INSERT INTO report_export \
         (id, position, occurred_at, user_id, report, query, row_count, columns, phi, patient_id) \
         VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM report_export), ?2, ?3, ?4, ?5, ?6, ?7, ?8, \
                 (SELECT id FROM patient WHERE id = ?9))",
        params![
            export_id,
            now,
            record.user_id,
            record.report,
            record.query,
            record.row_count,
            columns_json,
            i64::from(record.phi),
            record.patient_id,
        ],
    )?;
    Ok(export_id)
}

fn json_array_text(_db: &Db, items: &[String]) -> rusqlite::Result<String> {
    crate::db::to_json(items)
}

pub fn stored_command_id(
    db: &Db,
    operation: &str,
    request: &CommandRequest,
) -> Result<Option<String>, CommandError> {
    Ok(stored_command(db, operation, request)?.map(|stored| stored.id))
}

fn stored_command(
    db: &Db,
    operation: &str,
    request: &CommandRequest,
) -> rusqlite::Result<Option<StoredCommand>> {
    db.conn()
        .query_row(
            "SELECT id, request_hash, result FROM command \
             WHERE user_id = ?1 AND operation = ?2 AND idempotency_key = ?3",
            params![request.user_id, operation, request.idempotency_key],
            |row| {
                Ok(StoredCommand {
                    id: row.get(0)?,
                    request_hash: row.get(1)?,
                    result: row.get(2)?,
                })
            },
        )
        .optional()
}

fn audit_failure(
    db: &Db,
    operation: &str,
    request: &CommandRequest,
    patient_id: Option<&str>,
    attempted_command_id: &str,
    failure: CommandError,
) -> CommandError {
    let outcome = match &failure {
        CommandError::SystemUser | CommandError::Deactivated | CommandError::Forbidden { .. } => {
            FailureOutcome::Denied
        }
        CommandError::UnknownUser | CommandError::FailureNotAudited { .. } => return failure,
        CommandError::IdempotencyKeyReused { .. }
        | CommandError::OfflineClockSkewExceeded { .. }
        | CommandError::OfflineClock(_)
        | CommandError::Booking(_)
        | CommandError::Clinical(_)
        | CommandError::Charge(_)
        | CommandError::Journal(_)
        | CommandError::Receipt(_)
        | CommandError::RecordBundle(_)
        | CommandError::Deposit(_)
        | CommandError::Close(_)
        | CommandError::PaymentPlan(_)
        | CommandError::Coverage(_)
        | CommandError::Registration(_)
        | CommandError::Referral(_)
        | CommandError::Person(_)
        | CommandError::Claim(_)
        | CommandError::Predetermination(_)
        | CommandError::Prescription(_)
        | CommandError::Verification(_)
        | CommandError::Accumulator(_)
        | CommandError::Document(_)
        | CommandError::Form(_)
        | CommandError::Perio(_)
        | CommandError::Import(_)
        | CommandError::Edition(_)
        | CommandError::FeeCatalog(_)
        | CommandError::GoodFaith(_)
        | CommandError::Membership(_)
        | CommandError::Messaging(_)
        | CommandError::Zone(_)
        | CommandError::Credential(_)
        | CommandError::Access(_)
        | CommandError::Setup(_)
        | CommandError::Hours(_)
        | CommandError::Breakglass(_)
        | CommandError::SecondFactor(_)
        | CommandError::Session(_)
        | CommandError::WaitlistPolicy(_)
        | CommandError::OnlineIntake(_)
        | CommandError::ApiClient(_)
        | CommandError::ImagingBridge(_)
        | CommandError::Integration(_)
        | CommandError::PracticePreference(_)
        | CommandError::Adjustment(_)
        | CommandError::WebStaging(_)
        | CommandError::RecallType(_)
        | CommandError::Reliability(_)
        | CommandError::PatientMerge(_)
        | CommandError::Task(_)
        | CommandError::Exception(_)
        | CommandError::SavedWorklist(_)
        | CommandError::Workflow(_)
        | CommandError::WorklistBatch(_)
        | CommandError::Database(_) => FailureOutcome::Failed,
    };
    let target_command_id = match &failure {
        CommandError::IdempotencyKeyReused { stored_command_id } => stored_command_id.as_str(),
        _ => attempted_command_id,
    };
    let missing_permission = match &failure {
        CommandError::Forbidden { permission } => Some(permission.as_str()),
        _ => None,
    };
    let written = new_ulid(db).and_then(|id| {
        db.conn().execute(
            "INSERT INTO audit_event \
             (id, position, occurred_at, user_id, action, target_table, target_id, patient_id, outcome, permission) \
             VALUES (?9, (SELECT COALESCE(MAX(position), 0) + 1 FROM audit_event), ?1, ?2, ?3, ?4, ?5, (SELECT id FROM patient WHERE id = ?6), ?7, ?8)",
            params![
                SqlInstant(db.now_utc()),
                request.user_id,
                operation,
                COMMAND_TABLE,
                target_command_id,
                patient_id,
                outcome.as_str(),
                missing_permission,
                id,
            ],
        )
    });
    match written {
        Ok(_) => failure,
        Err(audit) => CommandError::FailureNotAudited {
            failure: Box::new(failure),
            audit,
        },
    }
}
