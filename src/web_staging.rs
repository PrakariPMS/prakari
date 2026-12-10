pub use prakari_rules::web_staging_lifecycle::{
    WebSubmissionAction, WebSubmissionEvent, WebSubmissionOutcome, WebSubmissionRefusal,
    allowed_actions as web_submission_allowed_actions, transition as web_submission_transition,
};
use rusqlite::{OptionalExtension, params};

use crate::commands::{self, Command, CommandError, CommandRequest, ReadTarget, Reader};
use crate::dates::instant_text;
use crate::db::Db;
use crate::ids::new_ulid;
use crate::lists;
use crate::local_time::ZoneError;
use crate::patients::NewPerson;
use crate::permissions::{Access, Permission};
use crate::preference_zones::{self, ZoneWarning};
use crate::registration::{self, NewRegistration, Registrant, RegistrationError};
use crate::reliability::{
    self, ReliabilityError, ReliabilityOverride, ReliabilitySummary, ReliabilityWarning,
};
use crate::schedule::{self, BookingError, TypedBooking};
use crate::sha256::sha256_hex;

const STAGE_WEB_SUBMISSION: &str = "stage_web_submission";
const LIST_WEB_SUBMISSIONS: &str = "list_web_submissions";
const GET_WEB_SUBMISSION: &str = "get_web_submission";
const PROCESS_WEB_SUBMISSION_MATCH_PERSON: &str = "process_web_submission_match_person";
const PROCESS_WEB_SUBMISSION_CREATE_PATIENT: &str = "process_web_submission_create_patient";
const DECLINE_WEB_SUBMISSION: &str = "decline_web_submission";

const WEB_SUBMISSION_TABLE: &str = "web_submission";
const OFFICE_SCOPE: &str = "office";
const ACTIVE_STATE: &str = "active";

pub const MAX_RAW_JSON_BYTES: usize = 128 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WebSubmissionKind {
    OnlineBooking,
    IntakeForm,
}

impl WebSubmissionKind {
    pub const ALL: [WebSubmissionKind; 2] = [Self::OnlineBooking, Self::IntakeForm];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OnlineBooking => "online_booking",
            Self::IntakeForm => "intake_form",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "online_booking" => Some(Self::OnlineBooking),
            "intake_form" => Some(Self::IntakeForm),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewWebSubmission<'a> {
    pub office_id: &'a str,
    pub source: &'a str,
    pub external_id: &'a str,
    pub kind: WebSubmissionKind,
    pub raw_json: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StagedSubmissionResult {
    pub id: String,
    pub deduplicated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebSubmissionView {
    pub id: String,
    pub office_id: String,
    pub source: String,
    pub external_id: String,
    pub kind: WebSubmissionKind,
    pub raw_json: String,
    pub received_at: String,
    pub processed_command_id: Option<String>,
    pub outcome: WebSubmissionOutcome,
    pub allowed_actions: Vec<WebSubmissionAction>,
    pub matched_person_id: Option<String>,
    pub matched_patient_id: Option<String>,
    pub matched_patient_reliability: Option<ReliabilitySummary>,
    pub booked_appointment_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubmissionBooking<'a> {
    pub appointment_type_id: &'a str,
    pub starts_local: &'a str,
    pub minutes: i64,
    pub operatory_id: &'a str,
    pub provider_id: &'a str,
    pub exam_dentist_id: Option<&'a str>,
    pub double_booking_override: Option<&'a str>,
    pub reliability_override: Option<ReliabilityOverride<'a>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatchPersonSubmission<'a> {
    pub submission_id: &'a str,
    pub person_id: &'a str,
    pub patient_id: Option<&'a str>,
    pub booking: Option<SubmissionBooking<'a>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CreatePatientSubmission<'a> {
    pub submission_id: &'a str,
    pub person: NewPerson<'a>,
    pub responsible_person_id: Option<&'a str>,
    pub duplicate_override: Option<&'a str>,
    pub referral_source_id: Option<&'a str>,
    pub referral_note: Option<&'a str>,
    pub referring_provider_id: Option<&'a str>,
    pub incoming_referral_reason: Option<&'a str>,
    pub booking: Option<SubmissionBooking<'a>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessedWebSubmission {
    pub submission: WebSubmissionView,
    pub command_id: String,
    pub matched_person_id: String,
    pub matched_patient_id: Option<String>,
    pub chart_id: Option<String>,
    pub booked_appointment_id: Option<String>,
    pub warnings: Vec<ZoneWarning>,
    pub reliability_warning: Option<ReliabilityWarning>,
}

#[derive(Debug)]
pub enum WebStagingError {
    UnknownOffice,
    UnknownSubmission,
    UnknownPerson,
    UnknownPatient,
    PatientNotActive,
    PatientPersonMismatch,
    PatientRequiredForBooking,
    SourceRequired,
    ExternalIdRequired,
    InvalidRawJson,
    PayloadTooLarge,
    FirstNameRequired,
    LastNameRequired,
    ReasonRequired,
    SubmissionAlreadyProcessed,
    Booking(Box<BookingError>),
    Registration(Box<RegistrationError>),
    Zone(ZoneError),
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for WebStagingError {
    fn from(failure: rusqlite::Error) -> Self {
        WebStagingError::Database(failure)
    }
}

impl From<ZoneError> for WebStagingError {
    fn from(failure: ZoneError) -> Self {
        match failure {
            ZoneError::Database(database) => WebStagingError::Database(database),
            ZoneError::UnknownOffice => WebStagingError::UnknownOffice,
            other => WebStagingError::Zone(other),
        }
    }
}

impl From<BookingError> for WebStagingError {
    fn from(failure: BookingError) -> Self {
        match failure {
            BookingError::Database(database) => WebStagingError::Database(database),
            other => WebStagingError::Booking(Box::new(other)),
        }
    }
}

impl From<RegistrationError> for WebStagingError {
    fn from(failure: RegistrationError) -> Self {
        match failure {
            RegistrationError::Database(database) => WebStagingError::Database(database),
            RegistrationError::Zone(zone) => WebStagingError::from(zone),
            other => WebStagingError::Registration(Box::new(other)),
        }
    }
}

impl From<WebStagingError> for CommandError {
    fn from(failure: WebStagingError) -> Self {
        match failure {
            WebStagingError::Database(database) => CommandError::Database(database),
            WebStagingError::Booking(booking) => CommandError::Booking(*booking),
            WebStagingError::Registration(registration) => {
                CommandError::Registration(*registration)
            }
            WebStagingError::Zone(zone) => CommandError::Zone(zone),
            other => CommandError::WebStaging(other),
        }
    }
}

struct StoredSubmission {
    id: String,
    office_id: String,
    outcome: WebSubmissionOutcome,
}

pub fn stage_web_submission(
    db: &Db,
    input: &NewWebSubmission,
) -> Result<StagedSubmissionResult, CommandError> {
    let source = require_nonblank(input.source, WebStagingError::SourceRequired)?;
    let external_id = require_nonblank(input.external_id, WebStagingError::ExternalIdRequired)?;
    validate_raw_json(input.raw_json)?;
    require_office_exists(db, input.office_id)?;
    if let Some(existing_id) = find_existing_submission_id(db, source, external_id)? {
        return Ok(StagedSubmissionResult {
            id: existing_id,
            deduplicated: true,
        });
    }
    let key_digest = sha256_hex(format!("{}:{}:{}", source.len(), source, external_id).as_bytes());
    let idempotency_key = format!("web-submission:{key_digest}");
    let request_hash = sha256_hex(
        format!(
            "{}\0{}\0{}\0{}\0{}",
            input.office_id,
            source,
            external_id,
            input.kind.as_str(),
            input.raw_json
        )
        .as_bytes(),
    );
    let mut inserted = false;
    match commands::run_as_system(
        db,
        STAGE_WEB_SUBMISSION,
        &idempotency_key,
        &request_hash,
        |db, request, command| -> Result<String, WebStagingError> {
            if let Some(existing_id) = find_existing_submission_id(db, source, external_id)? {
                return Ok(existing_id);
            }
            let submission_id = new_ulid(db)?;
            let received_at = instant_text(db.now_utc());
            db.conn().execute(
                "INSERT INTO web_submission \
                 (id, office_id, source, external_id, kind, raw_json, received_at, outcome) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    submission_id,
                    input.office_id,
                    source,
                    external_id,
                    input.kind.as_str(),
                    input.raw_json,
                    received_at,
                    WebSubmissionOutcome::Pending.as_str(),
                ],
            )?;
            commands::audit_success(
                db,
                request,
                STAGE_WEB_SUBMISSION,
                WEB_SUBMISSION_TABLE,
                &submission_id,
                None,
                command.id(),
            )?;
            crate::domain_events::append_domain_event(
                db,
                command.id(),
                &crate::domain_events::NewDomainEvent {
                    event_type: crate::domain_events::DomainEventType::WebSubmissionStaged,
                    entity_kind: WEB_SUBMISSION_TABLE,
                    entity_id: &submission_id,
                    office_id: Some(input.office_id),
                    patient_id: None,
                    payload_json: serde_json::json!({
                        "kind": input.kind.as_str(),
                        "source_channel": source,
                    })
                    .to_string(),
                },
            )?;
            inserted = true;
            Ok(submission_id)
        },
    ) {
        Ok(id) if inserted => Ok(StagedSubmissionResult {
            id,
            deduplicated: false,
        }),
        Ok(id) => {
            let resolved = find_existing_submission_id(db, source, external_id)?.unwrap_or(id);
            Ok(StagedSubmissionResult {
                id: resolved,
                deduplicated: true,
            })
        }
        Err(CommandError::IdempotencyKeyReused { stored_command_id }) => {
            if let Some(existing_id) = find_existing_submission_id(db, source, external_id)? {
                Ok(StagedSubmissionResult {
                    id: existing_id,
                    deduplicated: true,
                })
            } else {
                Err(CommandError::IdempotencyKeyReused { stored_command_id })
            }
        }
        Err(failure) => Err(failure),
    }
}

pub fn list_web_submissions(
    db: &Db,
    reader: &Reader,
    office_id: &str,
    outcome_filter: Option<WebSubmissionOutcome>,
) -> Result<Vec<WebSubmissionView>, CommandError> {
    commands::read(
        db,
        reader,
        LIST_WEB_SUBMISSIONS,
        Access {
            permission: Permission::PatientView,
            office_id: Some(office_id),
        },
        ReadTarget::Scope {
            table: OFFICE_SCOPE,
            id: office_id,
        },
        |db| -> Result<Vec<WebSubmissionView>, WebStagingError> {
            require_office_exists(db, office_id)?;
            let rows = load_submissions_for_office(db, office_id, outcome_filter)?;
            for row in &rows {
                if let Some(patient_id) = row.matched_patient_id.as_deref() {
                    commands::audit_read_once(
                        db,
                        reader.user_id,
                        LIST_WEB_SUBMISSIONS,
                        WEB_SUBMISSION_TABLE,
                        &row.id,
                        patient_id,
                    )?;
                }
            }
            Ok(rows)
        },
    )
}

pub fn get_web_submission(
    db: &Db,
    reader: &Reader,
    submission_id: &str,
) -> Result<WebSubmissionView, CommandError> {
    let offices = submission_scope_offices(db, submission_id)?;
    commands::read_at_offices(
        db,
        reader,
        GET_WEB_SUBMISSION,
        Permission::PatientView,
        &offices,
        ReadTarget::Scope {
            table: WEB_SUBMISSION_TABLE,
            id: submission_id,
        },
        |db| -> Result<WebSubmissionView, WebStagingError> {
            let view = load_submission_view(db, submission_id)?;
            if let Some(patient_id) = view.matched_patient_id.as_deref() {
                commands::audit_read_once(
                    db,
                    reader.user_id,
                    GET_WEB_SUBMISSION,
                    WEB_SUBMISSION_TABLE,
                    &view.id,
                    patient_id,
                )?;
            }
            Ok(view)
        },
    )
}

pub fn process_web_submission_match_person(
    db: &Db,
    request: &CommandRequest,
    input: &MatchPersonSubmission,
) -> Result<ProcessedWebSubmission, CommandError> {
    let offices = submission_scope_offices(db, input.submission_id)?;
    let mut accesses = commands::accesses_at(Permission::PatientEdit, &offices);
    if input.booking.is_some() {
        accesses.extend(commands::accesses_at(Permission::ScheduleBook, &offices));
    }
    let processed_id = commands::run_refusable_all(
        db,
        PROCESS_WEB_SUBMISSION_MATCH_PERSON,
        request,
        &accesses,
        None,
        |db, command| match_person_tx(db, request, input, command),
    )?;
    load_processed_result(db, &processed_id).map_err(CommandError::from)
}

pub fn process_web_submission_create_patient(
    db: &Db,
    request: &CommandRequest,
    input: &CreatePatientSubmission,
) -> Result<ProcessedWebSubmission, CommandError> {
    let offices = submission_scope_offices(db, input.submission_id)?;
    let mut accesses = commands::accesses_at(Permission::PatientEdit, &offices);
    if input.booking.is_some() {
        accesses.extend(commands::accesses_at(Permission::ScheduleBook, &offices));
    }
    let processed_id = commands::run_refusable_all(
        db,
        PROCESS_WEB_SUBMISSION_CREATE_PATIENT,
        request,
        &accesses,
        None,
        |db, command| create_patient_tx(db, request, input, command),
    )?;
    load_processed_result(db, &processed_id).map_err(CommandError::from)
}

pub fn decline_web_submission(
    db: &Db,
    request: &CommandRequest,
    submission_id: &str,
    reason: &str,
) -> Result<WebSubmissionView, CommandError> {
    let offices = submission_scope_offices(db, submission_id)?;
    let declined_id = commands::run_refusable_at_offices(
        db,
        DECLINE_WEB_SUBMISSION,
        request,
        Permission::PatientEdit,
        &offices,
        None,
        |db, command| -> Result<String, WebStagingError> {
            let stored = load_stored_submission(db, submission_id)?
                .ok_or(WebStagingError::UnknownSubmission)?;
            let next_outcome =
                web_submission_transition(stored.outcome, WebSubmissionEvent::Decline)
                    .map_err(|_| WebStagingError::SubmissionAlreadyProcessed)?;
            let trimmed_reason = require_nonblank(reason, WebStagingError::ReasonRequired)?;
            db.conn().execute(
                "UPDATE web_submission \
                 SET processed_command_id = ?1, outcome = ?2 \
                 WHERE id = ?3",
                params![command.id(), next_outcome.as_str(), stored.id],
            )?;
            commands::audit_success_with_reason(
                db,
                request,
                DECLINE_WEB_SUBMISSION,
                WEB_SUBMISSION_TABLE,
                &stored.id,
                None,
                command.id(),
                Some(trimmed_reason),
            )?;
            Ok(stored.id)
        },
    )?;
    load_submission_view(db, &declined_id).map_err(CommandError::from)
}

fn match_person_tx(
    db: &Db,
    request: &CommandRequest,
    input: &MatchPersonSubmission,
    command: &Command,
) -> Result<String, WebStagingError> {
    let stored = load_stored_submission(db, input.submission_id)?
        .ok_or(WebStagingError::UnknownSubmission)?;
    let event = if input.booking.is_some() {
        WebSubmissionEvent::Book
    } else {
        WebSubmissionEvent::MatchExisting
    };
    let next_outcome = web_submission_transition(stored.outcome, event)
        .map_err(|_| WebStagingError::SubmissionAlreadyProcessed)?;
    require_active_person(db, input.person_id)?;
    let matched_patient_id = resolve_matched_patient(db, input.person_id, input.patient_id)?;
    let booked_appointment_id = match input.booking {
        Some(booking) => {
            let patient_id = matched_patient_id
                .as_deref()
                .ok_or(WebStagingError::PatientRequiredForBooking)?;
            let appointment_id = schedule::book_typed_in_command_with_override(
                db,
                request,
                &TypedBooking {
                    patient_id,
                    office_id: &stored.office_id,
                    appointment_type_id: booking.appointment_type_id,
                    starts_local: booking.starts_local,
                    minutes: booking.minutes,
                    operatory_id: booking.operatory_id,
                    provider_id: booking.provider_id,
                    exam_dentist_id: booking.exam_dentist_id,
                    double_booking_override: booking.double_booking_override,
                },
                booking.reliability_override.as_ref(),
                command.id(),
            )?;
            Some(appointment_id)
        }
        None => None,
    };
    db.conn().execute(
        "UPDATE web_submission \
         SET processed_command_id = ?1, outcome = ?2, \
             matched_person_id = ?3, matched_patient_id = ?4, booked_appointment_id = ?5 \
         WHERE id = ?6",
        params![
            command.id(),
            next_outcome.as_str(),
            input.person_id,
            matched_patient_id,
            booked_appointment_id,
            stored.id,
        ],
    )?;
    commands::audit_success(
        db,
        request,
        PROCESS_WEB_SUBMISSION_MATCH_PERSON,
        WEB_SUBMISSION_TABLE,
        &stored.id,
        matched_patient_id.as_deref(),
        command.id(),
    )?;
    Ok(stored.id)
}

fn create_patient_tx(
    db: &Db,
    request: &CommandRequest,
    input: &CreatePatientSubmission,
    command: &Command,
) -> Result<String, WebStagingError> {
    let stored = load_stored_submission(db, input.submission_id)?
        .ok_or(WebStagingError::UnknownSubmission)?;
    let event = if input.booking.is_some() {
        WebSubmissionEvent::Book
    } else {
        WebSubmissionEvent::CreatePatient
    };
    let next_outcome = web_submission_transition(stored.outcome, event)
        .map_err(|_| WebStagingError::SubmissionAlreadyProcessed)?;
    let first_name = require_nonblank(input.person.first_name, WebStagingError::FirstNameRequired)?;
    let last_name = require_nonblank(input.person.last_name, WebStagingError::LastNameRequired)?;
    let registration = NewRegistration {
        registrant: Registrant::New(NewPerson {
            first_name,
            last_name,
            birth_date: input.person.birth_date,
            mobile_phone: input.person.mobile_phone,
            email: input.person.email,
        }),
        home_office_id: &stored.office_id,
        responsible_person_id: input.responsible_person_id,
        duplicate_override: input.duplicate_override,
        referral_source_id: input.referral_source_id,
        referral_note: input.referral_note,
        referring_provider_id: input.referring_provider_id,
        incoming_referral_reason: input.incoming_referral_reason,
    };
    let registered = registration::register_in_command(db, request, &registration, command.id())?;
    let booked_appointment_id = match input.booking {
        Some(booking) => {
            let appointment_id = schedule::book_typed_in_command_with_override(
                db,
                request,
                &TypedBooking {
                    patient_id: &registered.patient_id,
                    office_id: &stored.office_id,
                    appointment_type_id: booking.appointment_type_id,
                    starts_local: booking.starts_local,
                    minutes: booking.minutes,
                    operatory_id: booking.operatory_id,
                    provider_id: booking.provider_id,
                    exam_dentist_id: booking.exam_dentist_id,
                    double_booking_override: booking.double_booking_override,
                },
                booking.reliability_override.as_ref(),
                command.id(),
            )?;
            Some(appointment_id)
        }
        None => None,
    };
    db.conn().execute(
        "UPDATE web_submission \
         SET processed_command_id = ?1, outcome = ?2, \
             matched_person_id = ?3, matched_patient_id = ?4, booked_appointment_id = ?5 \
         WHERE id = ?6",
        params![
            command.id(),
            next_outcome.as_str(),
            registered.person_id,
            registered.patient_id,
            booked_appointment_id,
            stored.id,
        ],
    )?;
    commands::audit_success(
        db,
        request,
        PROCESS_WEB_SUBMISSION_CREATE_PATIENT,
        WEB_SUBMISSION_TABLE,
        &stored.id,
        Some(&registered.patient_id),
        command.id(),
    )?;
    Ok(stored.id)
}

fn require_nonblank(text: &str, failure: WebStagingError) -> Result<&str, WebStagingError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        Err(failure)
    } else {
        Ok(trimmed)
    }
}

fn validate_raw_json(raw_json: &str) -> Result<(), WebStagingError> {
    if raw_json.len() > MAX_RAW_JSON_BYTES {
        return Err(WebStagingError::PayloadTooLarge);
    }
    let parsed: serde_json::Value =
        serde_json::from_str(raw_json).map_err(|_| WebStagingError::InvalidRawJson)?;
    if parsed.is_object() {
        Ok(())
    } else {
        Err(WebStagingError::InvalidRawJson)
    }
}

fn require_office_exists(db: &Db, office_id: &str) -> Result<(), WebStagingError> {
    let exists: bool = db.conn().query_row(
        "SELECT EXISTS(SELECT 1 FROM office WHERE id = ?1)",
        [office_id],
        |row| row.get(0),
    )?;
    if exists {
        Ok(())
    } else {
        Err(WebStagingError::UnknownOffice)
    }
}

fn find_existing_submission_id(
    db: &Db,
    source: &str,
    external_id: &str,
) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT id FROM web_submission WHERE source = ?1 AND external_id = ?2",
            params![source, external_id],
            |row| row.get(0),
        )
        .optional()
}

fn submission_scope_offices(db: &Db, submission_id: &str) -> rusqlite::Result<Vec<String>> {
    let found: Option<String> = db
        .conn()
        .query_row(
            "SELECT office_id FROM web_submission WHERE id = ?1",
            [submission_id],
            |row| row.get(0),
        )
        .optional()?;
    match found {
        Some(office_id) => Ok(vec![office_id]),
        None => {
            let mut statement = db.conn().prepare("SELECT id FROM office ORDER BY id")?;
            statement
                .query_map([], |row| row.get(0))?
                .collect::<rusqlite::Result<Vec<_>>>()
        }
    }
}

fn require_active_person(db: &Db, person_id: &str) -> Result<(), WebStagingError> {
    let found: bool = db.conn().query_row(
        "SELECT EXISTS(SELECT 1 FROM person WHERE id = ?1 AND record_state = ?2)",
        params![person_id, ACTIVE_STATE],
        |row| row.get(0),
    )?;
    if found {
        Ok(())
    } else {
        Err(WebStagingError::UnknownPerson)
    }
}

fn resolve_matched_patient(
    db: &Db,
    person_id: &str,
    patient_id: Option<&str>,
) -> Result<Option<String>, WebStagingError> {
    match patient_id {
        Some(patient_id) => {
            let found: Option<(String, String)> = db
                .conn()
                .query_row(
                    "SELECT person_id, record_state FROM patient WHERE id = ?1",
                    [patient_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            let (stored_person_id, record_state) = found.ok_or(WebStagingError::UnknownPatient)?;
            if record_state != ACTIVE_STATE {
                return Err(WebStagingError::PatientNotActive);
            }
            if stored_person_id != person_id {
                return Err(WebStagingError::PatientPersonMismatch);
            }
            Ok(Some(patient_id.to_string()))
        }
        None => db
            .conn()
            .query_row(
                "SELECT id FROM patient WHERE person_id = ?1 AND record_state = ?2 ORDER BY id LIMIT 1",
                params![person_id, ACTIVE_STATE],
                |row| row.get(0),
            )
            .optional()
            .map_err(WebStagingError::from),
    }
}

fn load_stored_submission(
    db: &Db,
    submission_id: &str,
) -> rusqlite::Result<Option<StoredSubmission>> {
    db.conn()
        .query_row(
            "SELECT id, office_id, outcome FROM web_submission WHERE id = ?1",
            [submission_id],
            |row| {
                let outcome_text: String = row.get(2)?;
                let outcome = WebSubmissionOutcome::parse(&outcome_text).ok_or_else(|| {
                    rusqlite::Error::InvalidColumnType(
                        2,
                        "outcome".into(),
                        rusqlite::types::Type::Text,
                    )
                })?;
                Ok(StoredSubmission {
                    id: row.get(0)?,
                    office_id: row.get(1)?,
                    outcome,
                })
            },
        )
        .optional()
}

fn map_staging_reliability_error(err: ReliabilityError) -> WebStagingError {
    match err {
        ReliabilityError::Database(database) => WebStagingError::Database(database),
        ReliabilityError::Zone(zone) => WebStagingError::Zone(zone),
        ReliabilityError::UnknownPatient => WebStagingError::UnknownPatient,
        _ => WebStagingError::InvalidRawJson,
    }
}

fn attach_matched_reliability(
    db: &Db,
    view: &mut WebSubmissionView,
) -> Result<(), WebStagingError> {
    if let Some(patient_id) = view.matched_patient_id.as_deref() {
        view.matched_patient_reliability =
            reliability::active_summary_for_office(db, patient_id, &view.office_id)
                .map_err(map_staging_reliability_error)?;
    }
    Ok(())
}

fn load_submission_view(
    db: &Db,
    submission_id: &str,
) -> Result<WebSubmissionView, WebStagingError> {
    let mut view = db
        .conn()
        .query_row(
            "SELECT id, office_id, source, external_id, kind, raw_json, received_at, \
                    processed_command_id, outcome, matched_person_id, matched_patient_id, \
                    booked_appointment_id \
             FROM web_submission WHERE id = ?1",
            [submission_id],
            row_to_submission_view,
        )
        .optional()?
        .ok_or(WebStagingError::UnknownSubmission)?;
    attach_matched_reliability(db, &mut view)?;
    Ok(view)
}

fn load_submissions_for_office(
    db: &Db,
    office_id: &str,
    outcome_filter: Option<WebSubmissionOutcome>,
) -> Result<Vec<WebSubmissionView>, WebStagingError> {
    let mut views = match outcome_filter {
        Some(outcome) => {
            let mut statement = db.conn().prepare(
                "SELECT id, office_id, source, external_id, kind, raw_json, received_at, \
                        processed_command_id, outcome, matched_person_id, matched_patient_id, \
                        booked_appointment_id \
                 FROM web_submission \
                 WHERE office_id = ?1 AND outcome = ?2 \
                 ORDER BY received_at ASC, id ASC",
            )?;
            let rows = statement
                .query_map(params![office_id, outcome.as_str()], row_to_submission_view)?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        }
        None => {
            let mut statement = db.conn().prepare(
                "SELECT id, office_id, source, external_id, kind, raw_json, received_at, \
                        processed_command_id, outcome, matched_person_id, matched_patient_id, \
                        booked_appointment_id \
                 FROM web_submission \
                 WHERE office_id = ?1 \
                 ORDER BY received_at ASC, id ASC",
            )?;
            let rows = statement.query_map([office_id], row_to_submission_view)?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        }
    };
    for view in &mut views {
        attach_matched_reliability(db, view)?;
    }
    Ok(views)
}

fn row_to_submission_view(row: &rusqlite::Row<'_>) -> rusqlite::Result<WebSubmissionView> {
    let kind_text: String = row.get(4)?;
    let kind = WebSubmissionKind::parse(&kind_text).ok_or_else(|| {
        rusqlite::Error::InvalidColumnType(4, "kind".into(), rusqlite::types::Type::Text)
    })?;
    let outcome_text: String = row.get(8)?;
    let outcome = WebSubmissionOutcome::parse(&outcome_text).ok_or_else(|| {
        rusqlite::Error::InvalidColumnType(8, "outcome".into(), rusqlite::types::Type::Text)
    })?;
    let allowed_actions = web_submission_allowed_actions(outcome);
    Ok(WebSubmissionView {
        id: row.get(0)?,
        office_id: row.get(1)?,
        source: row.get(2)?,
        external_id: row.get(3)?,
        kind,
        raw_json: row.get(5)?,
        received_at: row.get(6)?,
        processed_command_id: row.get(7)?,
        outcome,
        allowed_actions,
        matched_person_id: row.get(9)?,
        matched_patient_id: row.get(10)?,
        matched_patient_reliability: None,
        booked_appointment_id: row.get(11)?,
    })
}

fn load_processed_result(
    db: &Db,
    submission_id: &str,
) -> Result<ProcessedWebSubmission, WebStagingError> {
    let submission = load_submission_view(db, submission_id)?;
    let command_id = submission
        .processed_command_id
        .clone()
        .ok_or(WebStagingError::UnknownSubmission)?;
    let matched_person_id = submission
        .matched_person_id
        .clone()
        .ok_or(WebStagingError::UnknownSubmission)?;
    let matched_patient_id = submission.matched_patient_id.clone();
    let chart_id = match matched_patient_id.as_deref() {
        Some(patient_id) => lists::office_chart_id(db, patient_id)?,
        None => None,
    };
    let booked_appointment_id = submission.booked_appointment_id.clone();
    let warnings = match booked_appointment_id.as_deref() {
        Some(appointment_id) => preference_zones::warnings(db, appointment_id)?,
        None => Vec::new(),
    };
    let reliability_warning = match booked_appointment_id.as_deref() {
        Some(appointment_id) => reliability::booking_warning_for_appointment(db, appointment_id)
            .map_err(map_staging_reliability_error)?,
        None => None,
    };
    Ok(ProcessedWebSubmission {
        submission,
        command_id,
        matched_person_id,
        matched_patient_id,
        chart_id,
        booked_appointment_id,
        warnings,
        reliability_warning,
    })
}
