use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use chrono::{Duration, NaiveDate, NaiveTime, TimeZone};
use rusqlite::{OptionalExtension, params};

use crate::availability::{self, Segment};
use crate::commands::{self, Command, CommandError, CommandRequest, ReadTarget, Reader};
use crate::dates::{SqlDate, date_text, instant_text};
use crate::db::Db;
use crate::documents::{self, DocumentError, DocumentKind, NewDocument};
use crate::fee_catalog;
use crate::forms::{self, FormError, FormFiling, FormType};
use crate::ids::new_ulid;
use crate::lists;
use crate::local_time::{self, ZoneError};
use crate::patients::{self, NewPatient, NewPerson};
use crate::permissions::{Access, Permission};
use crate::registration::{
    self, CoverageCardSide, CoverageOrdinal, NewCoverage, RegistrationError, SubscriberRelationship,
};
use crate::reliability::{self, ReliabilityError, ReliabilityOverride, ReliabilitySummary};
use crate::schedule::{self, BookingError, TypedBooking};

const SET_ONLINE_BOOKING_RULE: &str = "set_online_booking_rule";
const LIST_ONLINE_BOOKING_RULES: &str = "list_online_booking_rules";
const ONLINE_BOOKING_OPENINGS: &str = "online_booking_openings";
const SUBMIT_WEB_INTAKE_REQUEST: &str = "submit_web_intake_request";
const LIST_WEB_INTAKE_REQUESTS: &str = "list_web_intake_requests";
const WEB_INTAKE_REQUEST_OPENINGS: &str = "web_intake_request_openings";
const ACCEPT_WEB_INTAKE_REQUEST: &str = "accept_web_intake_request";
const DECLINE_WEB_INTAKE_REQUEST: &str = "decline_web_intake_request";
const CREATE_ONLINE_BOOKING: &str = "create_online_booking";

const ONLINE_BOOKING_RULE_TABLE: &str = "online_booking_rule";
const WEB_INTAKE_REQUEST_TABLE: &str = "web_intake_request";
const APPOINTMENT_TABLE: &str = "appointment";
const OFFICE_SCOPE: &str = "office";
const WEB_INTAKE_FOLDER: &str = "web-intake";
const DEFAULT_VISIT_MINUTES: i64 = 60;
const ONLINE_OPENING_LIMIT: usize = 50;
const DEFAULT_PORTAL_SOURCE: &str = "online_booking_portal";
const MAX_CARD_IMAGE_BYTES: usize = 10 * 1024 * 1024;
const REQUIRED_FORM_TYPES: [FormType; 3] = FormType::ALL;

const EDIT_PATIENT: Access = Access {
    permission: Permission::PatientEdit,
    office_id: None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebIntakeRequestState {
    Pending,
    Accepted,
    Declined,
}

impl WebIntakeRequestState {
    pub const fn as_str(self) -> &'static str {
        match self {
            WebIntakeRequestState::Pending => "pending",
            WebIntakeRequestState::Accepted => "accepted",
            WebIntakeRequestState::Declined => "declined",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "pending" => Some(WebIntakeRequestState::Pending),
            "accepted" => Some(WebIntakeRequestState::Accepted),
            "declined" => Some(WebIntakeRequestState::Declined),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebIntakeRequestEvent {
    Accept,
    Decline,
}

pub fn web_intake_transition(
    state: WebIntakeRequestState,
    event: WebIntakeRequestEvent,
) -> Result<WebIntakeRequestState, OnlineIntakeError> {
    match (state, event) {
        (WebIntakeRequestState::Pending, WebIntakeRequestEvent::Accept) => {
            Ok(WebIntakeRequestState::Accepted)
        }
        (WebIntakeRequestState::Pending, WebIntakeRequestEvent::Decline) => {
            Ok(WebIntakeRequestState::Declined)
        }
        (WebIntakeRequestState::Accepted | WebIntakeRequestState::Declined, _) => {
            Err(OnlineIntakeError::RequestAlreadyDecided)
        }
    }
}

pub fn web_intake_allowed_actions(state: WebIntakeRequestState) -> &'static [&'static str] {
    match state {
        WebIntakeRequestState::Pending => &["accept", "decline"],
        WebIntakeRequestState::Accepted | WebIntakeRequestState::Declined => &[],
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OnlineBookingRuleInput<'a> {
    pub office_id: &'a str,
    pub appointment_type_id: &'a str,
    pub enabled: bool,
    pub earliest_time: &'a str,
    pub latest_time: &'a str,
    pub require_in_network: bool,
    pub require_pre_arrival_forms: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnlineBookingRule {
    pub id: String,
    pub office_id: String,
    pub appointment_type_id: String,
    pub appointment_type_name: String,
    pub default_minutes: Option<i64>,
    pub enabled: bool,
    pub earliest_time: String,
    pub latest_time: String,
    pub require_in_network: bool,
    pub require_pre_arrival_forms: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct OnlineBookingOpeningsQuery<'a> {
    pub office_id: &'a str,
    pub from: NaiveDate,
    pub through: NaiveDate,
    pub appointment_type_id: Option<&'a str>,
    pub provider_id: Option<&'a str>,
    pub insurance_plan_id: Option<&'a str>,
    pub minutes: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnlineBookingSlot {
    pub appointment_type_id: String,
    pub appointment_type_name: String,
    pub starts_local: String,
    pub minutes: i64,
    pub provider_id: String,
    pub provider_name: String,
    pub operatory_id: String,
    pub operatory_name: String,
    pub exam_dentist_id: Option<String>,
    pub in_network: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnlineBookingOpenings {
    pub released_types: Vec<OnlineBookingRule>,
    pub slots: Vec<OnlineBookingSlot>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct WebIntakeSubmission<'a> {
    pub office_id: &'a str,
    pub first_name: &'a str,
    pub last_name: &'a str,
    pub birth_date: NaiveDate,
    pub mobile_phone: Option<&'a str>,
    pub email: Option<&'a str>,
    pub chief_concern: Option<&'a str>,
    pub requested_appointment_type_id: &'a str,
    pub requested_provider_id: Option<&'a str>,
    pub requested_starts_local: Option<&'a str>,
    pub insurance_plan_id: Option<&'a str>,
    pub member_id: Option<&'a str>,
    pub group_number: Option<&'a str>,
    pub card_front_base64: Option<&'a str>,
    pub card_back_base64: Option<&'a str>,
    pub pre_arrival_forms_completed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebIntakeRequestView {
    pub id: String,
    pub office_id: String,
    pub first_name: String,
    pub last_name: String,
    pub birth_date: NaiveDate,
    pub mobile_phone: Option<String>,
    pub email: Option<String>,
    pub chief_concern: Option<String>,
    pub requested_appointment_type_id: String,
    pub requested_appointment_type_name: String,
    pub default_minutes: Option<i64>,
    pub requested_provider_id: Option<String>,
    pub requested_provider_name: Option<String>,
    pub requested_starts_local: Option<String>,
    pub insurance_plan_id: Option<String>,
    pub insurance_plan_name: Option<String>,
    pub member_id: Option<String>,
    pub group_number: Option<String>,
    pub has_card_front: bool,
    pub has_card_back: bool,
    pub pre_arrival_forms_completed: bool,
    pub status: WebIntakeRequestState,
    pub allowed_actions: Vec<String>,
    pub submitted_at: String,
    pub patient_id: Option<String>,
    pub matched_patient_reliability: Option<ReliabilitySummary>,
    pub appointment_id: Option<String>,
    pub decided_at: Option<String>,
    pub decided_by: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct AcceptWebIntakeRequest<'a> {
    pub request_id: &'a str,
    pub starts_local: &'a str,
    pub minutes: i64,
    pub operatory_id: &'a str,
    pub provider_id: Option<&'a str>,
    pub exam_dentist_id: Option<&'a str>,
    pub double_booking_override: Option<&'a str>,
    pub reliability_override: Option<ReliabilityOverride<'a>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcceptedWebIntakeRequest {
    pub request_id: String,
    pub patient_id: String,
    pub person_id: String,
    pub chart_id: String,
    pub appointment_id: String,
    pub coverage_id: Option<String>,
    pub card_document_ids: Vec<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct OnlineFormAttestation<'a> {
    pub form_type: FormType,
    pub signer_name: &'a str,
    pub signed_on: Option<NaiveDate>,
    pub filed_from: Option<&'a str>,
    pub document_base64: Option<&'a str>,
}

#[derive(Debug, Clone, Copy)]
pub struct OnlineBookingInput<'a> {
    pub office_id: &'a str,
    pub appointment_type_id: &'a str,
    pub starts_local: &'a str,
    pub minutes: Option<i64>,
    pub provider_id: &'a str,
    pub operatory_id: &'a str,
    pub exam_dentist_id: Option<&'a str>,
    pub first_name: &'a str,
    pub last_name: &'a str,
    pub birth_date: NaiveDate,
    pub mobile_phone: Option<&'a str>,
    pub email: Option<&'a str>,
    pub chief_concern: Option<&'a str>,
    pub insurance_plan_id: Option<&'a str>,
    pub member_id: Option<&'a str>,
    pub group_number: Option<&'a str>,
    pub card_front_base64: Option<&'a str>,
    pub card_back_base64: Option<&'a str>,
    pub completed_forms: &'a [OnlineFormAttestation<'a>],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatedOnlineBooking {
    pub request_id: String,
    pub patient_id: String,
    pub person_id: String,
    pub chart_id: String,
    pub appointment_id: String,
    pub coverage_id: Option<String>,
    pub card_document_ids: Vec<String>,
    pub form_signature_ids: Vec<String>,
    pub missing_forms_count: u8,
}

#[derive(Debug)]
pub enum OnlineIntakeError {
    UnknownAppointmentType,
    UnknownProvider,
    UnknownPlan,
    UnknownRequest,
    InvalidTimeWindow,
    InvalidSearch,
    FirstNameRequired,
    LastNameRequired,
    BirthDateInFuture,
    InvalidMobilePhone,
    InvalidCardImage,
    UnsupportedCardMediaType,
    RequestAlreadyDecided,
    ProviderRequired,
    AppointmentTypeNotReleased,
    TimeNotReleased,
    ProviderUnavailable,
    OperatoryUnavailable,
    ProviderOutOfNetwork,
    RequiredFormsIncomplete,
    Booking(Box<BookingError>),
    Registration(Box<RegistrationError>),
    Document(Box<DocumentError>),
    Form(Box<FormError>),
    Zone(ZoneError),
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for OnlineIntakeError {
    fn from(failure: rusqlite::Error) -> Self {
        OnlineIntakeError::Database(failure)
    }
}

impl From<ZoneError> for OnlineIntakeError {
    fn from(failure: ZoneError) -> Self {
        match failure {
            ZoneError::Database(database) => OnlineIntakeError::Database(database),
            other => OnlineIntakeError::Zone(other),
        }
    }
}

impl From<BookingError> for OnlineIntakeError {
    fn from(failure: BookingError) -> Self {
        match failure {
            BookingError::Database(database) => OnlineIntakeError::Database(database),
            other => OnlineIntakeError::Booking(Box::new(other)),
        }
    }
}

impl From<RegistrationError> for OnlineIntakeError {
    fn from(failure: RegistrationError) -> Self {
        match failure {
            RegistrationError::Database(database) => OnlineIntakeError::Database(database),
            RegistrationError::Zone(zone) => OnlineIntakeError::Zone(zone),
            RegistrationError::Document(document) => {
                OnlineIntakeError::Document(Box::new(document))
            }
            other => OnlineIntakeError::Registration(Box::new(other)),
        }
    }
}

impl From<DocumentError> for OnlineIntakeError {
    fn from(failure: DocumentError) -> Self {
        match failure {
            DocumentError::Database(database) => OnlineIntakeError::Database(database),
            other => OnlineIntakeError::Document(Box::new(other)),
        }
    }
}

impl From<FormError> for OnlineIntakeError {
    fn from(failure: FormError) -> Self {
        match failure {
            FormError::Database(database) => OnlineIntakeError::Database(database),
            FormError::Zone(zone) => OnlineIntakeError::Zone(zone),
            FormError::Document(document) => OnlineIntakeError::Document(Box::new(document)),
            other => OnlineIntakeError::Form(Box::new(other)),
        }
    }
}

impl From<OnlineIntakeError> for CommandError {
    fn from(failure: OnlineIntakeError) -> Self {
        match failure {
            OnlineIntakeError::Database(database) => CommandError::Database(database),
            OnlineIntakeError::Zone(zone) => CommandError::Zone(zone),
            OnlineIntakeError::Booking(booking) => CommandError::Booking(*booking),
            OnlineIntakeError::Registration(registration) => {
                CommandError::Registration(*registration)
            }
            OnlineIntakeError::Document(document) => CommandError::Document(*document),
            OnlineIntakeError::Form(form) => CommandError::Form(*form),
            other => CommandError::OnlineIntake(other),
        }
    }
}

struct StoredRequest {
    id: String,
    office_id: String,
    first_name: String,
    last_name: String,
    birth_date: NaiveDate,
    mobile_phone: Option<String>,
    email: Option<String>,
    requested_appointment_type_id: String,
    requested_provider_id: Option<String>,
    insurance_plan_id: Option<String>,
    member_id: Option<String>,
    group_number: Option<String>,
    card_front_relative_path: Option<String>,
    card_back_relative_path: Option<String>,
    status: WebIntakeRequestState,
    patient_id: Option<String>,
    appointment_id: Option<String>,
}

struct DecodedImage {
    bytes: Vec<u8>,
    extension: &'static str,
}

struct CreatedFiles {
    paths: Vec<PathBuf>,
}

impl CreatedFiles {
    fn new() -> Self {
        CreatedFiles { paths: Vec::new() }
    }

    fn record(&mut self, path: PathBuf) {
        self.paths.push(path);
    }

    fn remove_all(self) {
        for path in self.paths.into_iter().rev() {
            let _ = fs::remove_file(path);
        }
    }
}

pub fn set_online_booking_rule(
    db: &Db,
    request: &CommandRequest,
    rule: &OnlineBookingRuleInput,
) -> Result<OnlineBookingRule, CommandError> {
    let access = Access {
        permission: Permission::SetupCatalog,
        office_id: Some(rule.office_id),
    };
    let rule_id = commands::run_refusable(
        db,
        SET_ONLINE_BOOKING_RULE,
        request,
        access,
        None,
        |db, command_id| -> Result<String, OnlineIntakeError> {
            let practice_id = office_practice(db, rule.office_id)?;
            require_visible_appointment_type(db, &practice_id, rule.appointment_type_id)?;
            let earliest = parse_hhmm(rule.earliest_time)?;
            let latest = parse_hhmm(rule.latest_time)?;
            if earliest >= latest {
                return Err(OnlineIntakeError::InvalidTimeWindow);
            }
            let existing: Option<String> = db
                .conn()
                .query_row(
                    "SELECT id FROM online_booking_rule \
                     WHERE office_id = ?1 AND appointment_type_id = ?2",
                    params![rule.office_id, rule.appointment_type_id],
                    |row| row.get(0),
                )
                .optional()?;
            let id = match existing {
                Some(existing_id) => {
                    db.conn().execute(
                        "UPDATE online_booking_rule \
                         SET enabled = ?1, earliest_time = ?2, latest_time = ?3, \
                             require_in_network = ?4, require_pre_arrival_forms = ?5 \
                         WHERE id = ?6",
                        params![
                            i64::from(rule.enabled),
                            rule.earliest_time,
                            rule.latest_time,
                            i64::from(rule.require_in_network),
                            i64::from(rule.require_pre_arrival_forms),
                            existing_id,
                        ],
                    )?;
                    existing_id
                }
                None => {
                    let new_id = new_ulid(db)?;
                    db.conn().execute(
                        "INSERT INTO online_booking_rule \
                         (id, office_id, appointment_type_id, enabled, earliest_time, \
                          latest_time, require_in_network, require_pre_arrival_forms) \
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                        params![
                            new_id,
                            rule.office_id,
                            rule.appointment_type_id,
                            i64::from(rule.enabled),
                            rule.earliest_time,
                            rule.latest_time,
                            i64::from(rule.require_in_network),
                            i64::from(rule.require_pre_arrival_forms),
                        ],
                    )?;
                    new_id
                }
            };
            commands::audit_success(
                db,
                request,
                SET_ONLINE_BOOKING_RULE,
                ONLINE_BOOKING_RULE_TABLE,
                &id,
                None,
                command_id.id(),
            )?;
            Ok(id)
        },
    )?;
    load_rule_by_id(db, &rule_id).map_err(CommandError::from)
}

pub fn list_online_booking_rules(
    db: &Db,
    reader: &Reader,
    office_id: &str,
) -> Result<Vec<OnlineBookingRule>, CommandError> {
    commands::read(
        db,
        reader,
        LIST_ONLINE_BOOKING_RULES,
        Access {
            permission: Permission::SetupCatalog,
            office_id: Some(office_id),
        },
        ReadTarget::Scope {
            table: OFFICE_SCOPE,
            id: office_id,
        },
        |db| load_rules_for_office(db, office_id, false),
    )
}

pub fn online_booking_openings(
    db: &Db,
    reader: &Reader,
    query: &OnlineBookingOpeningsQuery,
) -> Result<OnlineBookingOpenings, CommandError> {
    commands::read(
        db,
        reader,
        ONLINE_BOOKING_OPENINGS,
        Access {
            permission: Permission::ScheduleView,
            office_id: Some(query.office_id),
        },
        ReadTarget::Scope {
            table: OFFICE_SCOPE,
            id: query.office_id,
        },
        |db| search_online_openings(db, query),
    )
}

pub fn submit_web_intake_request(
    db: &Db,
    request: &CommandRequest,
    submission: &WebIntakeSubmission,
) -> Result<WebIntakeRequestView, CommandError> {
    let access = Access {
        permission: Permission::ScheduleBook,
        office_id: Some(submission.office_id),
    };
    let request_id = commands::run_refusable(
        db,
        SUBMIT_WEB_INTAKE_REQUEST,
        request,
        access,
        None,
        |db, command_id| write_web_intake_submission(db, request, submission, command_id),
    )?;
    load_request_view_by_id(db, &request_id).map_err(CommandError::from)
}

pub fn list_web_intake_requests(
    db: &Db,
    reader: &Reader,
    office_id: &str,
) -> Result<Vec<WebIntakeRequestView>, CommandError> {
    let target = ReadTarget::Scope {
        table: OFFICE_SCOPE,
        id: office_id,
    };
    commands::authorize_read(db, reader, LIST_WEB_INTAKE_REQUESTS, EDIT_PATIENT, target)?;
    commands::read(
        db,
        reader,
        LIST_WEB_INTAKE_REQUESTS,
        Access {
            permission: Permission::ScheduleBook,
            office_id: Some(office_id),
        },
        target,
        |db| {
            let views = load_request_views_for_office(db, office_id)?;
            for view in &views {
                if let Some(patient_id) = view.patient_id.as_deref() {
                    commands::audit_read_once(
                        db,
                        reader.user_id,
                        LIST_WEB_INTAKE_REQUESTS,
                        WEB_INTAKE_REQUEST_TABLE,
                        &view.id,
                        patient_id,
                    )?;
                }
            }
            Ok::<Vec<WebIntakeRequestView>, OnlineIntakeError>(views)
        },
    )
}

pub fn web_intake_request_openings(
    db: &Db,
    reader: &Reader,
    request_id: &str,
    from: NaiveDate,
    through: NaiveDate,
    minutes: Option<i64>,
) -> Result<Vec<OnlineBookingSlot>, CommandError> {
    let offices = request_scope_offices(db, request_id)?;
    commands::read_at_offices(
        db,
        reader,
        WEB_INTAKE_REQUEST_OPENINGS,
        Permission::ScheduleBook,
        &offices,
        ReadTarget::Scope {
            table: WEB_INTAKE_REQUEST_TABLE,
            id: request_id,
        },
        |db| load_request_openings(db, request_id, from, through, minutes),
    )
}

pub fn accept_web_intake_request(
    db: &Db,
    request: &CommandRequest,
    input: &AcceptWebIntakeRequest,
) -> Result<AcceptedWebIntakeRequest, CommandError> {
    let offices = request_scope_offices(db, input.request_id)?;
    let mut accesses = vec![EDIT_PATIENT];
    accesses.extend(commands::accesses_at(Permission::ScheduleBook, &offices));
    let accepted_request_id = commands::run_refusable_all(
        db,
        ACCEPT_WEB_INTAKE_REQUEST,
        request,
        &accesses,
        None,
        |db, command_id| accept_request_tx(db, request, input, command_id),
    )?;
    read_accepted_summary(db, &accepted_request_id).map_err(CommandError::from)
}

pub fn decline_web_intake_request(
    db: &Db,
    request: &CommandRequest,
    request_id: &str,
) -> Result<WebIntakeRequestView, CommandError> {
    let offices = request_scope_offices(db, request_id)?;
    let declined_id = commands::run_refusable_at_offices(
        db,
        DECLINE_WEB_INTAKE_REQUEST,
        request,
        Permission::ScheduleBook,
        &offices,
        None,
        |db, command_id| -> Result<String, OnlineIntakeError> {
            let stored =
                load_stored_request(db, request_id)?.ok_or(OnlineIntakeError::UnknownRequest)?;
            let next_state = web_intake_transition(stored.status, WebIntakeRequestEvent::Decline)?;
            let now = instant_text(db.now_utc());
            db.conn().execute(
                "UPDATE web_intake_request \
                 SET status = ?1, decided_at = ?2, decided_by = ?3, command_id = ?4 \
                 WHERE id = ?5",
                params![
                    next_state.as_str(),
                    now,
                    request.user_id,
                    command_id.id(),
                    stored.id,
                ],
            )?;
            commands::audit_success(
                db,
                request,
                DECLINE_WEB_INTAKE_REQUEST,
                WEB_INTAKE_REQUEST_TABLE,
                &stored.id,
                None,
                command_id.id(),
            )?;
            Ok(stored.id)
        },
    )?;
    load_request_view_by_id(db, &declined_id).map_err(CommandError::from)
}

pub fn create_online_booking(
    db: &Db,
    request: &CommandRequest,
    booking: &OnlineBookingInput,
) -> Result<CreatedOnlineBooking, CommandError> {
    let accesses = [
        EDIT_PATIENT,
        Access {
            permission: Permission::ScheduleBook,
            office_id: Some(booking.office_id),
        },
    ];
    let request_id = commands::run_refusable_all(
        db,
        CREATE_ONLINE_BOOKING,
        request,
        &accesses,
        None,
        |db, command_id| create_online_booking_tx(db, request, booking, command_id),
    )?;
    read_created_online_booking(db, &request_id).map_err(CommandError::from)
}

fn write_web_intake_submission(
    db: &Db,
    request: &CommandRequest,
    submission: &WebIntakeSubmission,
    command_id: &Command,
) -> Result<String, OnlineIntakeError> {
    let practice_id = office_practice(db, submission.office_id)?;
    let today = local_time::local_today(db, submission.office_id)?;
    let first_name = require_nonblank(submission.first_name, OnlineIntakeError::FirstNameRequired)?;
    let last_name = require_nonblank(submission.last_name, OnlineIntakeError::LastNameRequired)?;
    if submission.birth_date > today {
        return Err(OnlineIntakeError::BirthDateInFuture);
    }
    let mobile_phone = normalize_mobile_phone(submission.mobile_phone)?;
    let email = trim_optional(submission.email);
    let chief_concern = trim_optional(submission.chief_concern);
    let member_id = trim_optional(submission.member_id);
    let group_number = trim_optional(submission.group_number);
    require_visible_appointment_type(db, &practice_id, submission.requested_appointment_type_id)?;
    if let Some(provider_id) = submission.requested_provider_id {
        require_provider_in_practice(db, &practice_id, provider_id)?;
    }
    if let Some(plan_id) = submission.insurance_plan_id {
        require_plan_in_practice(db, &practice_id, plan_id)?;
    }
    let front_image = submission
        .card_front_base64
        .map(decode_card_image)
        .transpose()?;
    let back_image = submission
        .card_back_base64
        .map(decode_card_image)
        .transpose()?;
    let request_id = new_ulid(db)?;
    let mut created_files = CreatedFiles::new();
    let result = (|| -> Result<String, OnlineIntakeError> {
        let front_path = match &front_image {
            Some(image) => Some(write_staged_card_file(
                db,
                &request_id,
                "front",
                image,
                &mut created_files,
            )?),
            None => None,
        };
        let back_path = match &back_image {
            Some(image) => Some(write_staged_card_file(
                db,
                &request_id,
                "back",
                image,
                &mut created_files,
            )?),
            None => None,
        };
        let submitted_at = instant_text(db.now_utc());
        db.conn().execute(
            "INSERT INTO web_intake_request \
             (id, office_id, first_name, last_name, birth_date, mobile_phone, email, \
              chief_concern, requested_appointment_type_id, requested_provider_id, \
              requested_starts_local, insurance_plan_id, member_id, group_number, \
              card_front_relative_path, card_back_relative_path, \
              pre_arrival_forms_completed, status, submitted_at, command_id) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)",
            params![
                request_id,
                submission.office_id,
                first_name,
                last_name,
                date_text(submission.birth_date),
                mobile_phone,
                email,
                chief_concern,
                submission.requested_appointment_type_id,
                submission.requested_provider_id,
                trim_optional(submission.requested_starts_local),
                submission.insurance_plan_id,
                member_id,
                group_number,
                front_path,
                back_path,
                i64::from(submission.pre_arrival_forms_completed),
                WebIntakeRequestState::Pending.as_str(),
                submitted_at,
                command_id.id(),
            ],
        )?;
        commands::audit_success(
            db,
            request,
            SUBMIT_WEB_INTAKE_REQUEST,
            WEB_INTAKE_REQUEST_TABLE,
            &request_id,
            None,
            command_id.id(),
        )?;
        Ok(request_id.clone())
    })();
    if result.is_err() {
        created_files.remove_all();
    }
    result
}

fn accept_request_tx(
    db: &Db,
    request: &CommandRequest,
    input: &AcceptWebIntakeRequest,
    command_id: &Command,
) -> Result<String, OnlineIntakeError> {
    let stored =
        load_stored_request(db, input.request_id)?.ok_or(OnlineIntakeError::UnknownRequest)?;
    let next_state = web_intake_transition(stored.status, WebIntakeRequestEvent::Accept)?;
    let provider_id = input
        .provider_id
        .or(stored.requested_provider_id.as_deref())
        .ok_or(OnlineIntakeError::ProviderRequired)?;
    let practice_id = office_practice(db, &stored.office_id)?;
    let today = local_time::local_today(db, &stored.office_id)?;
    let staged_front = stored
        .card_front_relative_path
        .as_deref()
        .map(|relative| read_staged_card_bytes(db, relative))
        .transpose()?;
    let staged_back = stored
        .card_back_relative_path
        .as_deref()
        .map(|relative| read_staged_card_bytes(db, relative))
        .transpose()?;
    let mut created_files = CreatedFiles::new();
    let result = (|| -> Result<String, OnlineIntakeError> {
        let person_id = patients::insert_person(
            db,
            &NewPerson {
                first_name: &stored.first_name,
                last_name: &stored.last_name,
                birth_date: Some(stored.birth_date),
                mobile_phone: stored.mobile_phone.as_deref(),
                email: stored.email.as_deref(),
            },
        )?;
        let patient_id = new_ulid(db)?;
        patients::insert_patient(
            db,
            &patient_id,
            &NewPatient {
                person_id: &person_id,
                practice_id: &practice_id,
                home_office_id: &stored.office_id,
            },
        )?;
        patients::insert_office_chart(db, &patient_id)?;
        let chart_id =
            lists::office_chart_id(db, &patient_id)?.ok_or(RegistrationError::UnknownPatient)?;
        registration::insert_opening_responsible_party(db, &patient_id, &person_id, today)?;
        let coverage_id = match stored.insurance_plan_id.as_deref() {
            Some(plan_id) => {
                let (cov_id, _) = registration::insert_coverage_row(
                    db,
                    &NewCoverage {
                        patient_id: &patient_id,
                        insurance_plan_id: plan_id,
                        subscriber_person_id: &person_id,
                        subscriber_relationship: SubscriberRelationship::SelfSubscriber,
                        member_id: stored.member_id.as_deref(),
                        group_number: stored.group_number.as_deref(),
                        ordinal: CoverageOrdinal::Primary,
                        effective_from: today,
                        demote_existing_primary: false,
                    },
                )?;
                Some(cov_id)
            }
            None => None,
        };
        let appointment_id = schedule::book_typed_in_command_with_override(
            db,
            request,
            &TypedBooking {
                patient_id: &patient_id,
                office_id: &stored.office_id,
                appointment_type_id: &stored.requested_appointment_type_id,
                starts_local: input.starts_local,
                minutes: input.minutes,
                operatory_id: input.operatory_id,
                provider_id,
                exam_dentist_id: input.exam_dentist_id,
                double_booking_override: input.double_booking_override,
            },
            input.reliability_override.as_ref(),
            command_id.id(),
        )?;
        for (maybe_bytes, side) in [
            (staged_front.as_ref(), CoverageCardSide::Front),
            (staged_back.as_ref(), CoverageCardSide::Back),
        ] {
            if let Some((bytes, extension)) = maybe_bytes {
                attach_card_image_to_chart(
                    db,
                    request,
                    &chart_id,
                    coverage_id.as_deref(),
                    bytes,
                    extension,
                    side,
                    today,
                    command_id,
                    &mut created_files,
                )?;
            }
        }
        let now = instant_text(db.now_utc());
        db.conn().execute(
            "UPDATE web_intake_request \
             SET status = ?1, patient_id = ?2, appointment_id = ?3, \
                 decided_at = ?4, decided_by = ?5, command_id = ?6 \
             WHERE id = ?7",
            params![
                next_state.as_str(),
                patient_id,
                appointment_id,
                now,
                request.user_id,
                command_id.id(),
                stored.id,
            ],
        )?;
        commands::audit_success(
            db,
            request,
            ACCEPT_WEB_INTAKE_REQUEST,
            WEB_INTAKE_REQUEST_TABLE,
            &stored.id,
            Some(&patient_id),
            command_id.id(),
        )?;
        Ok(stored.id.clone())
    })();
    if result.is_err() {
        created_files.remove_all();
    }
    result
}

fn create_online_booking_tx(
    db: &Db,
    request: &CommandRequest,
    booking: &OnlineBookingInput,
    command_id: &Command,
) -> Result<String, OnlineIntakeError> {
    let practice_id = office_practice(db, booking.office_id)?;
    let today = local_time::local_today(db, booking.office_id)?;
    let default_minutes =
        require_visible_appointment_type(db, &practice_id, booking.appointment_type_id)?;
    let rule = load_rule_for_office_and_type(db, booking.office_id, booking.appointment_type_id)?
        .filter(|rule| rule.enabled)
        .ok_or(OnlineIntakeError::AppointmentTypeNotReleased)?;
    let minutes = booking
        .minutes
        .or(default_minutes)
        .unwrap_or(DEFAULT_VISIT_MINUTES);
    if minutes <= 0 {
        return Err(BookingError::VisitTooShort.into());
    }
    let starts_at = local_time::resolve_local_instant(db, booking.office_id, booking.starts_local)
        .map_err(BookingError::LocalTime)?;
    let ends_at = starts_at + Duration::minutes(minutes);
    let zone = local_time::building_zone(db, booking.office_id)?;
    let starts_local_dt = zone.from_utc_datetime(&starts_at).naive_local();
    let ends_local_dt = zone.from_utc_datetime(&ends_at).naive_local();
    let earliest = parse_hhmm(&rule.earliest_time)?;
    let latest = parse_hhmm(&rule.latest_time)?;
    if starts_local_dt.date() != ends_local_dt.date()
        || starts_local_dt.time() < earliest
        || ends_local_dt.time() > latest
    {
        return Err(OnlineIntakeError::TimeNotReleased);
    }
    let on = starts_local_dt.date();
    require_provider_in_practice(db, &practice_id, booking.provider_id)?;
    let segment = Segment { starts_at, ends_at };
    if !availability::covers_segment(db, booking.provider_id, booking.office_id, on, &segment)? {
        return Err(OnlineIntakeError::ProviderUnavailable);
    }
    require_active_chair(db, booking.office_id, booking.operatory_id, on)?;
    schedule::check_operatory_capability(db, booking.appointment_type_id, booking.operatory_id)?;
    if !availability::covers_operatory_segment(
        db,
        booking.operatory_id,
        booking.office_id,
        on,
        &segment,
    )? {
        return Err(OnlineIntakeError::OperatoryUnavailable);
    }
    if let Some(plan_id) = booking.insurance_plan_id {
        let allowed_schedule = require_plan_in_practice(db, &practice_id, plan_id)?;
        if rule.require_in_network
            && !fee_catalog::provider_is_in_network(
                db,
                booking.provider_id,
                plan_id,
                allowed_schedule.as_deref(),
            )?
        {
            return Err(OnlineIntakeError::ProviderOutOfNetwork);
        }
    }
    let forms_complete = has_all_required_forms(booking.completed_forms, today)?;
    if rule.require_pre_arrival_forms && !forms_complete {
        return Err(OnlineIntakeError::RequiredFormsIncomplete);
    }
    let first_name = require_nonblank(booking.first_name, OnlineIntakeError::FirstNameRequired)?;
    let last_name = require_nonblank(booking.last_name, OnlineIntakeError::LastNameRequired)?;
    if booking.birth_date > today {
        return Err(OnlineIntakeError::BirthDateInFuture);
    }
    let mobile_phone = normalize_mobile_phone(booking.mobile_phone)?;
    let email = trim_optional(booking.email);
    let chief_concern = trim_optional(booking.chief_concern);
    let member_id = trim_optional(booking.member_id);
    let group_number = trim_optional(booking.group_number);
    let front_image = booking
        .card_front_base64
        .map(decode_card_image)
        .transpose()?;
    let back_image = booking
        .card_back_base64
        .map(decode_card_image)
        .transpose()?;
    let mut created_files = CreatedFiles::new();
    let result = (|| -> Result<String, OnlineIntakeError> {
        let person_id = patients::insert_person(
            db,
            &NewPerson {
                first_name,
                last_name,
                birth_date: Some(booking.birth_date),
                mobile_phone: mobile_phone.as_deref(),
                email,
            },
        )?;
        let patient_id = new_ulid(db)?;
        patients::insert_patient(
            db,
            &patient_id,
            &NewPatient {
                person_id: &person_id,
                practice_id: &practice_id,
                home_office_id: booking.office_id,
            },
        )?;
        patients::insert_office_chart(db, &patient_id)?;
        let chart_id =
            lists::office_chart_id(db, &patient_id)?.ok_or(RegistrationError::UnknownPatient)?;
        registration::insert_opening_responsible_party(db, &patient_id, &person_id, today)?;
        let coverage_id = match booking.insurance_plan_id {
            Some(plan_id) => {
                let (cov_id, _) = registration::insert_coverage_row(
                    db,
                    &NewCoverage {
                        patient_id: &patient_id,
                        insurance_plan_id: plan_id,
                        subscriber_person_id: &person_id,
                        subscriber_relationship: SubscriberRelationship::SelfSubscriber,
                        member_id,
                        group_number,
                        ordinal: CoverageOrdinal::Primary,
                        effective_from: today,
                        demote_existing_primary: false,
                    },
                )?;
                Some(cov_id)
            }
            None => None,
        };
        let appointment_id = schedule::book_typed_in_command(
            db,
            request,
            &TypedBooking {
                patient_id: &patient_id,
                office_id: booking.office_id,
                appointment_type_id: booking.appointment_type_id,
                starts_local: booking.starts_local,
                minutes,
                operatory_id: booking.operatory_id,
                provider_id: booking.provider_id,
                exam_dentist_id: booking.exam_dentist_id,
                double_booking_override: None,
            },
            command_id.id(),
        )?;
        for (maybe_image, side) in [
            (front_image.as_ref(), CoverageCardSide::Front),
            (back_image.as_ref(), CoverageCardSide::Back),
        ] {
            if let Some(image) = maybe_image {
                attach_card_image_to_chart(
                    db,
                    request,
                    &chart_id,
                    coverage_id.as_deref(),
                    &image.bytes,
                    image.extension,
                    side,
                    today,
                    command_id,
                    &mut created_files,
                )?;
            }
        }
        for attestation in booking.completed_forms {
            file_online_form_attestation(
                db,
                request,
                &patient_id,
                &chart_id,
                &person_id,
                attestation,
                today,
                command_id,
                &mut created_files,
            )?;
        }
        let request_id = new_ulid(db)?;
        let now = instant_text(db.now_utc());
        db.conn().execute(
            "INSERT INTO web_intake_request \
             (id, office_id, first_name, last_name, birth_date, mobile_phone, email, \
              chief_concern, requested_appointment_type_id, requested_provider_id, \
              requested_starts_local, insurance_plan_id, member_id, group_number, \
              card_front_relative_path, card_back_relative_path, \
              pre_arrival_forms_completed, status, submitted_at, patient_id, \
              appointment_id, decided_at, decided_by, command_id) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, NULL, NULL, ?15, ?16, ?17, ?18, ?19, ?17, ?20, ?21)",
            params![
                request_id,
                booking.office_id,
                first_name,
                last_name,
                date_text(booking.birth_date),
                mobile_phone,
                email,
                chief_concern,
                booking.appointment_type_id,
                booking.provider_id,
                booking.starts_local,
                booking.insurance_plan_id,
                member_id,
                group_number,
                i64::from(forms_complete),
                WebIntakeRequestState::Accepted.as_str(),
                now,
                patient_id,
                appointment_id,
                request.user_id,
                command_id.id(),
            ],
        )?;
        commands::audit_success(
            db,
            request,
            CREATE_ONLINE_BOOKING,
            APPOINTMENT_TABLE,
            &appointment_id,
            Some(&patient_id),
            command_id.id(),
        )?;
        Ok(request_id)
    })();
    if result.is_err() {
        created_files.remove_all();
    }
    result
}

fn search_online_openings(
    db: &Db,
    query: &OnlineBookingOpeningsQuery,
) -> Result<OnlineBookingOpenings, OnlineIntakeError> {
    if query.from > query.through {
        return Err(OnlineIntakeError::InvalidSearch);
    }
    let practice_id = office_practice(db, query.office_id)?;
    let plan_allowed = match query.insurance_plan_id {
        Some(plan_id) => Some((
            plan_id,
            require_plan_in_practice(db, &practice_id, plan_id)?,
        )),
        None => None,
    };
    let released_types = load_rules_for_office(db, query.office_id, true)?;
    let provider_names = load_provider_names(db, &practice_id)?;
    let operatory_names = load_operatory_names(db, query.office_id)?;
    let zone = local_time::building_zone(db, query.office_id)?;
    let mut slots = Vec::new();
    for rule in &released_types {
        if let Some(wanted_type) = query.appointment_type_id
            && rule.appointment_type_id != wanted_type
        {
            continue;
        }
        let minutes = query
            .minutes
            .or(rule.default_minutes)
            .unwrap_or(DEFAULT_VISIT_MINUTES);
        if minutes <= 0 {
            return Err(BookingError::VisitTooShort.into());
        }
        let earliest = parse_hhmm(&rule.earliest_time)?;
        let latest = parse_hhmm(&rule.latest_time)?;
        let candidates = schedule::online_openings_for_type(
            db,
            query.office_id,
            &rule.appointment_type_id,
            minutes,
            query.from,
            query.through,
            query.provider_id,
        )?;
        for candidate in candidates {
            let starts_local_dt = zone.from_utc_datetime(&candidate.starts_at).naive_local();
            let ends_local_dt = zone
                .from_utc_datetime(&(candidate.starts_at + Duration::minutes(minutes)))
                .naive_local();
            if starts_local_dt.date() != ends_local_dt.date()
                || starts_local_dt.time() < earliest
                || ends_local_dt.time() > latest
            {
                continue;
            }
            let in_network = match &plan_allowed {
                Some((plan_id, allowed)) => Some(fee_catalog::provider_is_in_network(
                    db,
                    &candidate.provider_id,
                    plan_id,
                    allowed.as_deref(),
                )?),
                None => None,
            };
            if rule.require_in_network && in_network == Some(false) {
                continue;
            }
            let provider_name = provider_names
                .get(&candidate.provider_id)
                .cloned()
                .unwrap_or_default();
            let operatory_name = operatory_names
                .get(&candidate.operatory_id)
                .cloned()
                .unwrap_or_default();
            slots.push(OnlineBookingSlot {
                appointment_type_id: rule.appointment_type_id.clone(),
                appointment_type_name: rule.appointment_type_name.clone(),
                starts_local: candidate.starts_local,
                minutes,
                provider_id: candidate.provider_id,
                provider_name,
                operatory_id: candidate.operatory_id,
                operatory_name,
                exam_dentist_id: candidate.exam_dentist_id,
                in_network,
            });
        }
    }
    slots.sort_by(|left, right| {
        (
            &left.starts_local,
            &left.appointment_type_name,
            &left.provider_name,
            &left.operatory_name,
        )
            .cmp(&(
                &right.starts_local,
                &right.appointment_type_name,
                &right.provider_name,
                &right.operatory_name,
            ))
    });
    let truncated = slots.len() > ONLINE_OPENING_LIMIT;
    slots.truncate(ONLINE_OPENING_LIMIT);
    Ok(OnlineBookingOpenings {
        released_types,
        slots,
        truncated,
    })
}

fn load_request_openings(
    db: &Db,
    request_id: &str,
    from: NaiveDate,
    through: NaiveDate,
    minutes: Option<i64>,
) -> Result<Vec<OnlineBookingSlot>, OnlineIntakeError> {
    if from > through {
        return Err(OnlineIntakeError::InvalidSearch);
    }
    let stored = load_stored_request(db, request_id)?.ok_or(OnlineIntakeError::UnknownRequest)?;
    let practice_id = office_practice(db, &stored.office_id)?;
    let (type_name, default_minutes): (String, Option<i64>) = db.conn().query_row(
        "SELECT name, default_minutes FROM appointment_type WHERE id = ?1",
        [&stored.requested_appointment_type_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let visit_minutes = minutes.or(default_minutes).unwrap_or(DEFAULT_VISIT_MINUTES);
    let candidates = schedule::online_openings_for_type(
        db,
        &stored.office_id,
        &stored.requested_appointment_type_id,
        visit_minutes,
        from,
        through,
        stored.requested_provider_id.as_deref(),
    )?;
    let provider_names = load_provider_names(db, &practice_id)?;
    let operatory_names = load_operatory_names(db, &stored.office_id)?;
    let plan_allowed = match stored.insurance_plan_id.as_deref() {
        Some(plan_id) => Some((
            plan_id,
            require_plan_in_practice(db, &practice_id, plan_id)?,
        )),
        None => None,
    };
    let mut slots = Vec::with_capacity(candidates.len().min(ONLINE_OPENING_LIMIT));
    for candidate in candidates.into_iter().take(ONLINE_OPENING_LIMIT) {
        let in_network = match &plan_allowed {
            Some((plan_id, allowed)) => Some(fee_catalog::provider_is_in_network(
                db,
                &candidate.provider_id,
                plan_id,
                allowed.as_deref(),
            )?),
            None => None,
        };
        let provider_name = provider_names
            .get(&candidate.provider_id)
            .cloned()
            .unwrap_or_default();
        let operatory_name = operatory_names
            .get(&candidate.operatory_id)
            .cloned()
            .unwrap_or_default();
        slots.push(OnlineBookingSlot {
            appointment_type_id: stored.requested_appointment_type_id.clone(),
            appointment_type_name: type_name.clone(),
            starts_local: candidate.starts_local,
            minutes: visit_minutes,
            provider_id: candidate.provider_id,
            provider_name,
            operatory_id: candidate.operatory_id,
            operatory_name,
            exam_dentist_id: candidate.exam_dentist_id,
            in_network,
        });
    }
    Ok(slots)
}

fn has_all_required_forms(
    forms: &[OnlineFormAttestation],
    today: NaiveDate,
) -> Result<bool, OnlineIntakeError> {
    let mut seen: Vec<FormType> = Vec::new();
    for attestation in forms {
        if attestation.signer_name.trim().is_empty() {
            return Err(FormError::SignerNameBlank.into());
        }
        if let Some(signed_on) = attestation.signed_on
            && signed_on > today
        {
            return Err(FormError::SignedOnInFuture.into());
        }
        if let Some(filed_from) = attestation.filed_from
            && filed_from.trim().is_empty()
        {
            return Err(FormError::FiledFromBlank.into());
        }
        if !seen.contains(&attestation.form_type) {
            seen.push(attestation.form_type);
        }
    }
    Ok(REQUIRED_FORM_TYPES.iter().all(|kind| seen.contains(kind)))
}

#[allow(clippy::too_many_arguments)]
fn file_online_form_attestation(
    db: &Db,
    request: &CommandRequest,
    patient_id: &str,
    chart_id: &str,
    person_id: &str,
    attestation: &OnlineFormAttestation,
    today: NaiveDate,
    command_id: &Command,
    created_files: &mut CreatedFiles,
) -> Result<(), OnlineIntakeError> {
    let signed_on = attestation.signed_on.unwrap_or(today);
    let filed_from = attestation
        .filed_from
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .unwrap_or(DEFAULT_PORTAL_SOURCE);
    let signer_name = attestation.signer_name.trim();
    let (bytes, extension) = match attestation.document_base64 {
        Some(encoded) => {
            let decoded = decode_card_image(encoded)?;
            (decoded.bytes, decoded.extension)
        }
        None => {
            let text = format!(
                "Signed online: {}\nSigner: {}\nSigned on: {}\nSource: {}\n",
                attestation.form_type.as_str(),
                signer_name,
                date_text(signed_on),
                filed_from,
            );
            (text.into_bytes(), "txt")
        }
    };
    let file_id = new_ulid(db)?;
    let file_name = format!(
        "online-form-{}-{file_id}.{extension}",
        attestation.form_type.as_str()
    );
    let relative_path = write_chart_file(db, chart_id, &file_name, &bytes, created_files)?;
    forms::write_signed_form_row(
        db,
        request,
        &FormFiling {
            patient_id,
            relative_path: &relative_path,
            form_type: attestation.form_type,
            signer_name,
            signer_person_id: Some(person_id),
            signed_on,
            filed_from,
        },
        command_id,
    )?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn attach_card_image_to_chart(
    db: &Db,
    request: &CommandRequest,
    chart_id: &str,
    coverage_id: Option<&str>,
    bytes: &[u8],
    extension: &str,
    side: CoverageCardSide,
    today: NaiveDate,
    command_id: &Command,
    created_files: &mut CreatedFiles,
) -> Result<String, OnlineIntakeError> {
    let file_id = new_ulid(db)?;
    let file_name = format!("insurance-card-{}-{file_id}.{extension}", side.as_str());
    let relative_path = write_chart_file(db, chart_id, &file_name, bytes, created_files)?;
    let registered = documents::append_registered_document(
        db,
        &NewDocument {
            chart_id,
            relative_path: &relative_path,
            kind: DocumentKind::InsuranceCard,
            teeth: &[],
            procedure_id: None,
            provider_id: None,
            acquired_on: Some(today),
        },
        command_id,
    )?;
    if let Some(coverage_id) = coverage_id {
        let coverage_document_id = new_ulid(db)?;
        let scanned_at = instant_text(db.now_utc());
        db.conn().execute(
            "INSERT INTO coverage_document \
             (id, coverage_id, chart_id, document_id, side, scanned_at, scanned_by, command_id) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                coverage_document_id,
                coverage_id,
                chart_id,
                registered.document_id,
                side.as_str(),
                scanned_at,
                request.user_id,
                command_id.id(),
            ],
        )?;
    }
    Ok(registered.document_id)
}

fn write_staged_card_file(
    db: &Db,
    request_id: &str,
    side: &str,
    image: &DecodedImage,
    created_files: &mut CreatedFiles,
) -> Result<String, OnlineIntakeError> {
    let root = documents::share_root(db)?;
    let relative_dir = format!("{WEB_INTAKE_FOLDER}/{request_id}");
    let target_dir = root.join(&relative_dir);
    fs::create_dir_all(&target_dir)
        .map_err(|failure| DocumentError::FileUnreadable(failure.kind()))?;
    let real_dir = fs::canonicalize(&target_dir)
        .map_err(|failure| DocumentError::FileUnreadable(failure.kind()))?;
    if !real_dir.starts_with(&root) {
        return Err(DocumentError::PathEscapesShare.into());
    }
    let file_name = format!("{side}.{}", image.extension);
    let full_path = real_dir.join(&file_name);
    fs::write(&full_path, &image.bytes)
        .map_err(|failure| DocumentError::FileUnreadable(failure.kind()))?;
    created_files.record(full_path);
    Ok(format!("{relative_dir}/{file_name}"))
}

fn read_staged_card_bytes(
    db: &Db,
    relative_path: &str,
) -> Result<(Vec<u8>, &'static str), OnlineIntakeError> {
    if relative_path.is_empty()
        || relative_path.starts_with('/')
        || relative_path.contains("..")
        || relative_path.contains('\\')
        || relative_path.contains('\0')
    {
        return Err(DocumentError::PathNotRelativeToShare.into());
    }
    let root = documents::share_root(db)?;
    let full_path = fs::canonicalize(root.join(relative_path))
        .map_err(|failure| DocumentError::FileUnreadable(failure.kind()))?;
    if !full_path.starts_with(&root) {
        return Err(DocumentError::PathEscapesShare.into());
    }
    let bytes =
        fs::read(&full_path).map_err(|failure| DocumentError::FileUnreadable(failure.kind()))?;
    let extension = card_image_extension(&bytes)?;
    Ok((bytes, extension))
}

fn write_chart_file(
    db: &Db,
    chart_id: &str,
    file_name: &str,
    bytes: &[u8],
    created_files: &mut CreatedFiles,
) -> Result<String, OnlineIntakeError> {
    let root = documents::share_root(db)?;
    let folder = documents::folder_of_chart(db, chart_id)?;
    let target_dir = root.join(&folder);
    fs::create_dir_all(&target_dir)
        .map_err(|failure| DocumentError::FileUnreadable(failure.kind()))?;
    let real_dir = fs::canonicalize(&target_dir)
        .map_err(|failure| DocumentError::FileUnreadable(failure.kind()))?;
    if real_dir != target_dir || !real_dir.starts_with(&root) {
        return Err(DocumentError::PathOutsideChartFolder.into());
    }
    let full_path = real_dir.join(file_name);
    fs::write(&full_path, bytes)
        .map_err(|failure| DocumentError::FileUnreadable(failure.kind()))?;
    created_files.record(full_path);
    Ok(format!("{folder}/{file_name}"))
}

fn decode_card_image(encoded: &str) -> Result<DecodedImage, OnlineIntakeError> {
    let bytes = decode_base64(encoded).ok_or(OnlineIntakeError::InvalidCardImage)?;
    if bytes.is_empty() || bytes.len() > MAX_CARD_IMAGE_BYTES {
        return Err(OnlineIntakeError::InvalidCardImage);
    }
    let extension = card_image_extension(&bytes)?;
    Ok(DecodedImage { bytes, extension })
}

fn card_image_extension(bytes: &[u8]) -> Result<&'static str, OnlineIntakeError> {
    let Some(kind) = infer::get(bytes) else {
        return Err(OnlineIntakeError::UnsupportedCardMediaType);
    };
    match kind.mime_type() {
        "image/png" => Ok("png"),
        "image/jpeg" => Ok("jpg"),
        "image/webp" => Ok("webp"),
        "application/pdf" => Ok("pdf"),
        _ => Err(OnlineIntakeError::UnsupportedCardMediaType),
    }
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let filtered: Vec<u8> = input
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect();
    if filtered.is_empty() || !filtered.len().is_multiple_of(4) {
        return None;
    }
    let mut output = Vec::with_capacity((filtered.len() / 4) * 3);
    for (index, chunk) in filtered.as_chunks::<4>().0.iter().enumerate() {
        let is_last = (index + 1) * 4 == filtered.len();
        let a = base64_value(chunk[0])?;
        let b = base64_value(chunk[1])?;
        output.push((a << 2) | (b >> 4));
        if chunk[2] == b'=' {
            if !is_last || chunk[3] != b'=' {
                return None;
            }
            continue;
        }
        let c = base64_value(chunk[2])?;
        output.push((b << 4) | (c >> 2));
        if chunk[3] == b'=' {
            if !is_last {
                return None;
            }
            continue;
        }
        let d = base64_value(chunk[3])?;
        output.push((c << 6) | d);
    }
    Some(output)
}

fn base64_value(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

fn parse_hhmm(text: &str) -> Result<NaiveTime, OnlineIntakeError> {
    if text.len() != 5 {
        return Err(OnlineIntakeError::InvalidTimeWindow);
    }
    NaiveTime::parse_from_str(text, "%H:%M").map_err(|_| OnlineIntakeError::InvalidTimeWindow)
}

fn require_nonblank(text: &str, failure: OnlineIntakeError) -> Result<&str, OnlineIntakeError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        Err(failure)
    } else {
        Ok(trimmed)
    }
}

fn trim_optional(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|text| !text.is_empty())
}

fn normalize_mobile_phone(value: Option<&str>) -> Result<Option<String>, OnlineIntakeError> {
    let Some(raw) = trim_optional(value) else {
        return Ok(None);
    };
    let digits = patients::phone_digits(raw).ok_or(OnlineIntakeError::InvalidMobilePhone)?;
    Ok(Some(digits))
}

fn office_practice(db: &Db, office_id: &str) -> Result<String, OnlineIntakeError> {
    db.conn()
        .query_row(
            "SELECT practice_id FROM office WHERE id = ?1",
            [office_id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(OnlineIntakeError::Zone(ZoneError::UnknownOffice))
}

fn require_visible_appointment_type(
    db: &Db,
    practice_id: &str,
    appointment_type_id: &str,
) -> Result<Option<i64>, OnlineIntakeError> {
    db.conn()
        .query_row(
            "SELECT default_minutes FROM appointment_type \
             WHERE id = ?1 AND practice_id = ?2 AND is_hidden = 0",
            params![appointment_type_id, practice_id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(OnlineIntakeError::UnknownAppointmentType)
}

fn require_provider_in_practice(
    db: &Db,
    practice_id: &str,
    provider_id: &str,
) -> Result<(), OnlineIntakeError> {
    let found: bool = db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM provider WHERE id = ?1 AND practice_id = ?2)",
        params![provider_id, practice_id],
        |row| row.get(0),
    )?;
    if found {
        Ok(())
    } else {
        Err(OnlineIntakeError::UnknownProvider)
    }
}

fn require_plan_in_practice(
    db: &Db,
    practice_id: &str,
    insurance_plan_id: &str,
) -> Result<Option<String>, OnlineIntakeError> {
    db.conn()
        .query_row(
            "SELECT allowed_fee_schedule_id FROM insurance_plan \
             WHERE id = ?1 AND practice_id = ?2",
            params![insurance_plan_id, practice_id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(OnlineIntakeError::UnknownPlan)
}

fn require_active_chair(
    db: &Db,
    office_id: &str,
    operatory_id: &str,
    on: NaiveDate,
) -> Result<(), OnlineIntakeError> {
    let found: bool = db.conn().query_row(
        "SELECT EXISTS ( \
             SELECT 1 FROM operatory \
             WHERE id = ?1 AND office_id = ?2 AND kind = 'chair' \
               AND (terminated_on IS NULL OR ?3 <= terminated_on) \
         )",
        params![operatory_id, office_id, SqlDate(on)],
        |row| row.get(0),
    )?;
    if found {
        Ok(())
    } else {
        Err(OnlineIntakeError::OperatoryUnavailable)
    }
}

fn load_rule_by_id(db: &Db, rule_id: &str) -> Result<OnlineBookingRule, OnlineIntakeError> {
    db.conn()
        .query_row(
            "SELECT r.id, r.office_id, r.appointment_type_id, t.name, t.default_minutes, \
                    r.enabled, r.earliest_time, r.latest_time, \
                    r.require_in_network, r.require_pre_arrival_forms \
             FROM online_booking_rule r \
             JOIN appointment_type t ON t.id = r.appointment_type_id \
             WHERE r.id = ?1",
            [rule_id],
            row_to_rule,
        )
        .optional()?
        .ok_or(OnlineIntakeError::UnknownAppointmentType)
}

fn load_rule_for_office_and_type(
    db: &Db,
    office_id: &str,
    appointment_type_id: &str,
) -> rusqlite::Result<Option<OnlineBookingRule>> {
    db.conn()
        .query_row(
            "SELECT r.id, r.office_id, r.appointment_type_id, t.name, t.default_minutes, \
                    r.enabled, r.earliest_time, r.latest_time, \
                    r.require_in_network, r.require_pre_arrival_forms \
             FROM online_booking_rule r \
             JOIN appointment_type t ON t.id = r.appointment_type_id \
             WHERE r.office_id = ?1 AND r.appointment_type_id = ?2 AND t.is_hidden = 0",
            params![office_id, appointment_type_id],
            row_to_rule,
        )
        .optional()
}

fn load_rules_for_office(
    db: &Db,
    office_id: &str,
    enabled_only: bool,
) -> Result<Vec<OnlineBookingRule>, OnlineIntakeError> {
    office_practice(db, office_id)?;
    let sql = if enabled_only {
        "SELECT r.id, r.office_id, r.appointment_type_id, t.name, t.default_minutes, \
                r.enabled, r.earliest_time, r.latest_time, \
                r.require_in_network, r.require_pre_arrival_forms \
         FROM online_booking_rule r \
         JOIN appointment_type t ON t.id = r.appointment_type_id \
         WHERE r.office_id = ?1 AND t.is_hidden = 0 AND r.enabled = 1 \
         ORDER BY t.name, t.id"
    } else {
        "SELECT r.id, r.office_id, r.appointment_type_id, t.name, t.default_minutes, \
                r.enabled, r.earliest_time, r.latest_time, \
                r.require_in_network, r.require_pre_arrival_forms \
         FROM online_booking_rule r \
         JOIN appointment_type t ON t.id = r.appointment_type_id \
         WHERE r.office_id = ?1 AND t.is_hidden = 0 \
         ORDER BY t.name, t.id"
    };
    let mut statement = db.conn().prepare(sql)?;
    let rows = statement.query_map([office_id], row_to_rule)?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(OnlineIntakeError::from)
}

fn row_to_rule(row: &rusqlite::Row<'_>) -> rusqlite::Result<OnlineBookingRule> {
    Ok(OnlineBookingRule {
        id: row.get(0)?,
        office_id: row.get(1)?,
        appointment_type_id: row.get(2)?,
        appointment_type_name: row.get(3)?,
        default_minutes: row.get(4)?,
        enabled: row.get::<_, i64>(5)? != 0,
        earliest_time: row.get(6)?,
        latest_time: row.get(7)?,
        require_in_network: row.get::<_, i64>(8)? != 0,
        require_pre_arrival_forms: row.get::<_, i64>(9)? != 0,
    })
}

fn load_provider_names(db: &Db, practice_id: &str) -> rusqlite::Result<BTreeMap<String, String>> {
    let mut statement = db
        .conn()
        .prepare("SELECT id, name FROM provider WHERE practice_id = ?1")?;
    statement
        .query_map([practice_id], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect()
}

fn load_operatory_names(db: &Db, office_id: &str) -> rusqlite::Result<BTreeMap<String, String>> {
    let mut statement = db
        .conn()
        .prepare("SELECT id, name FROM operatory WHERE office_id = ?1")?;
    statement
        .query_map([office_id], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect()
}

fn request_scope_offices(db: &Db, request_id: &str) -> rusqlite::Result<Vec<String>> {
    let found: Option<String> = db
        .conn()
        .query_row(
            "SELECT office_id FROM web_intake_request WHERE id = ?1",
            [request_id],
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

fn load_stored_request(db: &Db, request_id: &str) -> rusqlite::Result<Option<StoredRequest>> {
    db.conn()
        .query_row(
            "SELECT id, office_id, first_name, last_name, birth_date, mobile_phone, email, \
                    requested_appointment_type_id, requested_provider_id, \
                    insurance_plan_id, member_id, group_number, \
                    card_front_relative_path, card_back_relative_path, \
                    status, patient_id, appointment_id \
             FROM web_intake_request WHERE id = ?1",
            [request_id],
            |row| {
                let status_text: String = row.get(14)?;
                let status = WebIntakeRequestState::parse(&status_text).ok_or_else(|| {
                    rusqlite::Error::InvalidColumnType(
                        14,
                        "status".into(),
                        rusqlite::types::Type::Text,
                    )
                })?;
                Ok(StoredRequest {
                    id: row.get(0)?,
                    office_id: row.get(1)?,
                    first_name: row.get(2)?,
                    last_name: row.get(3)?,
                    birth_date: row.get::<_, SqlDate>(4)?.0,
                    mobile_phone: row.get(5)?,
                    email: row.get(6)?,
                    requested_appointment_type_id: row.get(7)?,
                    requested_provider_id: row.get(8)?,
                    insurance_plan_id: row.get(9)?,
                    member_id: row.get(10)?,
                    group_number: row.get(11)?,
                    card_front_relative_path: row.get(12)?,
                    card_back_relative_path: row.get(13)?,
                    status,
                    patient_id: row.get(15)?,
                    appointment_id: row.get(16)?,
                })
            },
        )
        .optional()
}

fn matching_patient_id_for_request(
    db: &Db,
    view: &WebIntakeRequestView,
) -> Result<Option<String>, OnlineIntakeError> {
    if let Some(pid) = view.patient_id.as_deref() {
        return Ok(Some(pid.to_string()));
    }
    let practice_id = office_practice(db, &view.office_id)?;
    let birth = date_text(view.birth_date);
    db.conn()
        .query_row(
            "SELECT patient.id
             FROM patient
             JOIN person ON person.id = patient.person_id
             WHERE patient.practice_id = ?1
               AND LOWER(person.first_name) = LOWER(?2)
               AND LOWER(person.last_name) = LOWER(?3)
               AND person.birth_date = ?4
             ORDER BY patient.id
             LIMIT 1",
            params![practice_id, view.first_name, view.last_name, birth],
            |row| row.get(0),
        )
        .optional()
        .map_err(OnlineIntakeError::from)
}

fn attach_request_reliability(
    db: &Db,
    view: &mut WebIntakeRequestView,
) -> Result<(), OnlineIntakeError> {
    let Some(patient_id) = matching_patient_id_for_request(db, view)? else {
        return Ok(());
    };
    view.matched_patient_reliability =
        reliability::active_summary_for_office(db, &patient_id, &view.office_id).map_err(
            |err| match err {
                ReliabilityError::Database(database) => OnlineIntakeError::Database(database),
                ReliabilityError::Zone(zone) => OnlineIntakeError::Zone(zone),
                _ => OnlineIntakeError::UnknownRequest,
            },
        )?;
    Ok(())
}

fn load_request_view_by_id(
    db: &Db,
    request_id: &str,
) -> Result<WebIntakeRequestView, OnlineIntakeError> {
    let mut view = db
        .conn()
        .query_row(
            "SELECT r.id, r.office_id, r.first_name, r.last_name, r.birth_date, \
                    r.mobile_phone, r.email, r.chief_concern, \
                    r.requested_appointment_type_id, t.name, t.default_minutes, \
                    r.requested_provider_id, p.name, r.requested_starts_local, \
                    r.insurance_plan_id, c.name, ip.name, r.member_id, r.group_number, \
                    r.card_front_relative_path, r.card_back_relative_path, \
                    r.pre_arrival_forms_completed, r.status, r.submitted_at, \
                    r.patient_id, r.appointment_id, r.decided_at, r.decided_by \
             FROM web_intake_request r \
             JOIN appointment_type t ON t.id = r.requested_appointment_type_id \
             LEFT JOIN provider p ON p.id = r.requested_provider_id \
             LEFT JOIN insurance_plan ip ON ip.id = r.insurance_plan_id \
             LEFT JOIN carrier c ON c.id = ip.carrier_id \
             WHERE r.id = ?1",
            [request_id],
            row_to_request_view,
        )
        .optional()?
        .ok_or(OnlineIntakeError::UnknownRequest)?;
    attach_request_reliability(db, &mut view)?;
    Ok(view)
}

fn load_request_views_for_office(
    db: &Db,
    office_id: &str,
) -> Result<Vec<WebIntakeRequestView>, OnlineIntakeError> {
    office_practice(db, office_id)?;
    let mut statement = db.conn().prepare(
        "SELECT r.id, r.office_id, r.first_name, r.last_name, r.birth_date, \
                r.mobile_phone, r.email, r.chief_concern, \
                r.requested_appointment_type_id, t.name, t.default_minutes, \
                r.requested_provider_id, p.name, r.requested_starts_local, \
                r.insurance_plan_id, c.name, ip.name, r.member_id, r.group_number, \
                r.card_front_relative_path, r.card_back_relative_path, \
                r.pre_arrival_forms_completed, r.status, r.submitted_at, \
                r.patient_id, r.appointment_id, r.decided_at, r.decided_by \
         FROM web_intake_request r \
         JOIN appointment_type t ON t.id = r.requested_appointment_type_id \
         LEFT JOIN provider p ON p.id = r.requested_provider_id \
         LEFT JOIN insurance_plan ip ON ip.id = r.insurance_plan_id \
         LEFT JOIN carrier c ON c.id = ip.carrier_id \
         WHERE r.office_id = ?1 AND r.status = ?2 \
         ORDER BY r.submitted_at ASC, r.id ASC",
    )?;
    let rows = statement.query_map(
        params![office_id, WebIntakeRequestState::Pending.as_str()],
        row_to_request_view,
    )?;
    let mut views = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    for view in &mut views {
        attach_request_reliability(db, view)?;
    }
    Ok(views)
}

fn row_to_request_view(row: &rusqlite::Row<'_>) -> rusqlite::Result<WebIntakeRequestView> {
    let carrier_name: Option<String> = row.get(15)?;
    let plan_name: Option<String> = row.get(16)?;
    let insurance_plan_name = match (carrier_name, plan_name) {
        (Some(carrier), Some(plan)) => Some(fee_catalog::plan_display_name(&carrier, &plan)),
        (_, Some(plan)) => Some(plan),
        _ => None,
    };
    let front_path: Option<String> = row.get(19)?;
    let back_path: Option<String> = row.get(20)?;
    let status_text: String = row.get(22)?;
    let status = WebIntakeRequestState::parse(&status_text).ok_or_else(|| {
        rusqlite::Error::InvalidColumnType(22, "status".into(), rusqlite::types::Type::Text)
    })?;
    let allowed_actions = web_intake_allowed_actions(status)
        .iter()
        .map(|action| (*action).to_string())
        .collect();
    Ok(WebIntakeRequestView {
        id: row.get(0)?,
        office_id: row.get(1)?,
        first_name: row.get(2)?,
        last_name: row.get(3)?,
        birth_date: row.get::<_, SqlDate>(4)?.0,
        mobile_phone: row.get(5)?,
        email: row.get(6)?,
        chief_concern: row.get(7)?,
        requested_appointment_type_id: row.get(8)?,
        requested_appointment_type_name: row.get(9)?,
        default_minutes: row.get(10)?,
        requested_provider_id: row.get(11)?,
        requested_provider_name: row.get(12)?,
        requested_starts_local: row.get(13)?,
        insurance_plan_id: row.get(14)?,
        insurance_plan_name,
        member_id: row.get(17)?,
        group_number: row.get(18)?,
        has_card_front: front_path.is_some(),
        has_card_back: back_path.is_some(),
        pre_arrival_forms_completed: row.get::<_, i64>(21)? != 0,
        status,
        allowed_actions,
        submitted_at: row.get(23)?,
        patient_id: row.get(24)?,
        matched_patient_reliability: None,
        appointment_id: row.get(25)?,
        decided_at: row.get(26)?,
        decided_by: row.get(27)?,
    })
}

fn read_accepted_summary(
    db: &Db,
    request_id: &str,
) -> Result<AcceptedWebIntakeRequest, OnlineIntakeError> {
    let stored = load_stored_request(db, request_id)?.ok_or(OnlineIntakeError::UnknownRequest)?;
    let patient_id = stored.patient_id.ok_or(OnlineIntakeError::UnknownRequest)?;
    let appointment_id = stored
        .appointment_id
        .ok_or(OnlineIntakeError::UnknownRequest)?;
    let person_id: String = db.conn().query_row(
        "SELECT person_id FROM patient WHERE id = ?1",
        [&patient_id],
        |row| row.get(0),
    )?;
    let chart_id =
        lists::office_chart_id(db, &patient_id)?.ok_or(RegistrationError::UnknownPatient)?;
    let coverage_id: Option<String> = db
        .conn()
        .query_row(
            "SELECT id FROM coverage WHERE chart_id = ?1 ORDER BY id LIMIT 1",
            [&chart_id],
            |row| row.get(0),
        )
        .optional()?;
    let card_document_ids = card_document_ids_of_chart(db, &chart_id)?;
    Ok(AcceptedWebIntakeRequest {
        request_id: stored.id,
        patient_id,
        person_id,
        chart_id,
        appointment_id,
        coverage_id,
        card_document_ids,
    })
}

fn read_created_online_booking(
    db: &Db,
    request_id: &str,
) -> Result<CreatedOnlineBooking, OnlineIntakeError> {
    let accepted = read_accepted_summary(db, request_id)?;
    let mut stmt = db
        .conn()
        .prepare("SELECT id FROM form_signature WHERE patient_id = ?1 ORDER BY position ASC")?;
    let form_signature_ids = stmt
        .query_map([&accepted.patient_id], |row| row.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    let missing_forms_count = forms::missing_forms_count(db, &accepted.patient_id)?;
    Ok(CreatedOnlineBooking {
        request_id: accepted.request_id,
        patient_id: accepted.patient_id,
        person_id: accepted.person_id,
        chart_id: accepted.chart_id,
        appointment_id: accepted.appointment_id,
        coverage_id: accepted.coverage_id,
        card_document_ids: accepted.card_document_ids,
        form_signature_ids,
        missing_forms_count,
    })
}

fn card_document_ids_of_chart(db: &Db, chart_id: &str) -> rusqlite::Result<Vec<String>> {
    let mut stmt = db
        .conn()
        .prepare("SELECT id FROM document WHERE chart_id = ?1 AND kind = ?2 ORDER BY id ASC")?;
    stmt.query_map(
        params![chart_id, DocumentKind::InsuranceCard.as_str()],
        |row| row.get(0),
    )?
    .collect()
}
