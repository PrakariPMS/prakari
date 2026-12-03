use chrono::{Duration, NaiveDate, NaiveDateTime};
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};
use rusqlite::{OptionalExtension, params};

use crate::claims::{self, ClaimError};
use crate::commands::{self, CommandError, CommandRequest, ReadOutcome, ReadTarget, Reader};
use crate::communication::{self, CommunicationChannel};
use crate::dates::{SqlDate, SqlInstant};
use crate::db::Db;
use crate::ids::new_ulid;
use crate::local_time::{self, ZoneError};
use crate::outreach::OutreachReason;
use crate::patients;
use crate::permissions::{Access, Permission};
use crate::sha256::sha256_hex;

pub(crate) const CLEARINGHOUSE_DESTINATION: &str = "clearinghouse";
pub(crate) const CLAIM_SUBMISSION_KIND: &str = "claim_submission";
const PATIENT_MESSAGING_DESTINATION: &str = "patient_messaging";
const RECORD_FAILURE_OPERATION: &str = "record_outbox_failure";
const RECORD_MESSAGING_CONSENT: &str = "record_messaging_consent";
const PERSON_MESSAGING_CONSENT_HISTORY: &str = "person_messaging_consent_history";
const CURRENT_MESSAGING_CONSENT: &str = "current_messaging_consent";
const QUEUE_PATIENT_MESSAGE: &str = "queue_patient_message";
const PERSON_TABLE: &str = "person";
const MESSAGING_CONSENT_TABLE: &str = "messaging_consent";
const OUTBOX_MESSAGE_TABLE: &str = "outbox_message";
const ACTIVE_STATE: &str = "active";
const EDIT: Access = Access {
    permission: Permission::PatientEdit,
    office_id: None,
};
const VIEW: Access = Access {
    permission: Permission::PatientView,
    office_id: None,
};
const ACKNOWLEDGEMENT_NOT_RECORDED: &str = "acknowledgement not recorded";
const BASE_BACKOFF_SECONDS: i64 = 60;
const MAX_BACKOFF_DOUBLINGS: u32 = 6;

pub use prakari_rules::delivery_lifecycle::{
    DeliveryEvent, DeliveryRefusal, DeliveryState, transition,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reconciliation {
    ConfirmedSent,
    ConfirmedNotSent,
}

pub fn reconcile(
    db: &Db,
    request: &CommandRequest,
    outbox_message_id: &str,
    reconciliation: Reconciliation,
) -> Result<DeliveryState, CommandError> {
    let result = commands::run(
        db,
        "reconcile",
        request,
        Access {
            permission: Permission::ClaimPrepare,
            office_id: None,
        },
        |db, command_id| {
            let event = match reconciliation {
                Reconciliation::ConfirmedSent => DeliveryEvent::ConfirmedSent,
                Reconciliation::ConfirmedNotSent => DeliveryEvent::ConfirmedNotSent,
            };
            let state = apply_delivery_event(db, outbox_message_id, event)?;
            let sent_at = (state == DeliveryState::Sent).then(|| SqlInstant(db.now_utc()));
            db.conn().execute(
                "UPDATE outbox_message SET sent_at = ?1, last_error = NULL, next_attempt_at = NULL WHERE id = ?2",
                params![sent_at, outbox_message_id],
            )?;
            commands::audit_success(
                db,
                request,
                "reconcile",
                "outbox_message",
                outbox_message_id,
                None,
                command_id,
            )?;
            Ok(state.as_str().to_string())
        },
    )?;
    DeliveryState::parse(&result).ok_or(CommandError::Database(rusqlite::Error::InvalidQuery))
}

fn delivery_state(db: &Db, id: &str) -> rusqlite::Result<DeliveryState> {
    let stored: String = db.conn().query_row(
        "SELECT delivery_state FROM outbox_message WHERE id = ?1",
        [id],
        |row| row.get(0),
    )?;
    DeliveryState::parse(&stored).ok_or(rusqlite::Error::InvalidQuery)
}

fn apply_delivery_event(
    db: &Db,
    id: &str,
    event: DeliveryEvent,
) -> rusqlite::Result<DeliveryState> {
    let next =
        transition(delivery_state(db, id)?, event).map_err(|_| rusqlite::Error::InvalidQuery)?;
    db.conn().execute(
        "UPDATE outbox_message SET delivery_state = ?1 WHERE id = ?2",
        params![next.as_str(), id],
    )?;
    Ok(next)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboundMessage {
    pub outbox_message_id: String,
    pub idempotency_key: String,
    pub payload: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Acknowledgement {
    pub reference: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransportError {
    pub message: String,
    pub timed_out: bool,
}

pub trait ClearinghouseTransport {
    fn send(&self, message: &OutboundMessage) -> Result<Acknowledgement, TransportError>;
}

#[derive(Debug)]
pub struct BookkeepingFailure {
    pub outbox_message_id: String,
    pub error: CommandError,
}

#[derive(Debug, Default)]
pub struct OutboxRun {
    pub acknowledged: usize,
    pub failed: usize,
    pub bookkeeping_failures: Vec<BookkeepingFailure>,
}

impl OutboxRun {
    fn keep_bookkeeping_result(
        &mut self,
        outbox_message_id: String,
        result: Result<(), CommandError>,
    ) {
        if let Err(error) = result {
            self.bookkeeping_failures.push(BookkeepingFailure {
                outbox_message_id,
                error,
            });
        }
    }
}

#[derive(Debug)]
pub enum OutboxError {
    InsideTransaction,
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for OutboxError {
    fn from(failure: rusqlite::Error) -> Self {
        OutboxError::Database(failure)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewInboxMessage<'a> {
    pub source: &'a str,
    pub external_id: &'a str,
    pub kind: &'a str,
    pub body: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredInbox {
    pub id: String,
    pub newly_stored: bool,
}

struct PendingMessage {
    id: String,
    claim_id: String,
    payload: String,
}

pub(crate) fn enqueue(
    db: &Db,
    command_id: &str,
    destination: &str,
    kind: &str,
    payload: &str,
) -> rusqlite::Result<String> {
    let id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO outbox_message (command_id, destination, kind, payload, created_at, id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            command_id,
            destination,
            kind,
            payload,
            SqlInstant(db.now_utc()),
            id
        ],
    )?;
    Ok(id)
}

pub fn run_outbox_once(
    db: &Db,
    transport: &impl ClearinghouseTransport,
) -> Result<OutboxRun, OutboxError> {
    if !db.conn().is_autocommit() {
        return Err(OutboxError::InsideTransaction);
    }
    let mut run = OutboxRun::default();
    for message in due_messages(db)? {
        let ready = db.in_transaction(|db| -> rusqlite::Result<bool> {
            match delivery_state(db, &message.id)? {
                DeliveryState::Failed => {
                    apply_delivery_event(db, &message.id, DeliveryEvent::RetryDue)?;
                    Ok(true)
                }
                DeliveryState::Pending => Ok(true),
                DeliveryState::Sent | DeliveryState::Unknown => Ok(false),
            }
        })?;
        if !ready {
            continue;
        }
        match transport.send(&outbound(&message)) {
            Ok(acknowledgement) => match acknowledge(db, &message, &acknowledgement) {
                Ok(()) => run.acknowledged += 1,
                Err(unrecorded) => {
                    let note = format!("{ACKNOWLEDGEMENT_NOT_RECORDED}: {unrecorded:?}");
                    run.keep_bookkeeping_result(message.id.clone(), Err(unrecorded));
                    run.keep_bookkeeping_result(
                        message.id.clone(),
                        record_failure(db, &message, &note, DeliveryEvent::FailedDefinitely),
                    );
                }
            },
            Err(failure) => {
                run.failed += 1;
                run.keep_bookkeeping_result(
                    message.id.clone(),
                    record_failure(
                        db,
                        &message,
                        &failure.message,
                        if failure.timed_out {
                            DeliveryEvent::TimedOut
                        } else {
                            DeliveryEvent::FailedDefinitely
                        },
                    ),
                );
            }
        }
    }
    Ok(run)
}

pub fn store_inbox(db: &Db, message: &NewInboxMessage) -> rusqlite::Result<StoredInbox> {
    if let Some(existing_id) = db
        .conn()
        .query_row(
            "SELECT id FROM inbox_message WHERE source = ?1 AND external_id = ?2",
            params![message.source, message.external_id],
            |row| row.get::<_, String>(0),
        )
        .optional()?
    {
        return Ok(StoredInbox {
            id: existing_id,
            newly_stored: false,
        });
    }
    let key_digest = sha256_hex(
        format!(
            "{}:{}:{}",
            message.source.len(),
            message.source,
            message.external_id
        )
        .as_bytes(),
    );
    let idempotency_key = format!("store-inbox:{key_digest}");
    let request_hash = sha256_hex(
        format!(
            "{}\0{}\0{}\0{}",
            message.source, message.external_id, message.kind, message.body
        )
        .as_bytes(),
    );
    let mut newly_stored = false;
    match commands::run_as_system(
        db,
        "store_inbox",
        &idempotency_key,
        &request_hash,
        |db, _request, command| -> Result<String, rusqlite::Error> {
            let new_id = new_ulid(db)?;
            let inserted = db.conn().execute(
                "INSERT INTO inbox_message (id, source, external_id, kind, body, received_at) \
                 VALUES (?6, ?1, ?2, ?3, ?4, ?5) \
                 ON CONFLICT (source, external_id) DO NOTHING",
                params![
                    message.source,
                    message.external_id,
                    message.kind,
                    message.body,
                    SqlInstant(db.now_utc()),
                    new_id,
                ],
            )?;
            let id: String = db.conn().query_row(
                "SELECT id FROM inbox_message WHERE source = ?1 AND external_id = ?2",
                params![message.source, message.external_id],
                |row| row.get(0),
            )?;
            if inserted == 1 {
                crate::domain_events::append_domain_event(
                    db,
                    command.id(),
                    &crate::domain_events::NewDomainEvent {
                        event_type: crate::domain_events::DomainEventType::InboxMessageReceived,
                        entity_kind: "inbox_message",
                        entity_id: &id,
                        office_id: None,
                        patient_id: None,
                        payload_json: serde_json::json!({
                            "channel": message.source,
                            "kind": message.kind,
                        })
                        .to_string(),
                    },
                )?;
                newly_stored = true;
            }
            Ok(id)
        },
    ) {
        Ok(id) => Ok(StoredInbox { id, newly_stored }),
        Err(CommandError::Database(error)) => Err(error),
        Err(CommandError::IdempotencyKeyReused { .. }) => {
            let id: String = db.conn().query_row(
                "SELECT id FROM inbox_message WHERE source = ?1 AND external_id = ?2",
                params![message.source, message.external_id],
                |row| row.get(0),
            )?;
            Ok(StoredInbox {
                id,
                newly_stored: false,
            })
        }
        Err(other) => Err(rusqlite::Error::ToSqlConversionFailure(Box::new(
            std::io::Error::other(format!("store_inbox failed: {other:?}")),
        ))),
    }
}

fn due_messages(db: &Db) -> rusqlite::Result<Vec<PendingMessage>> {
    let mut statement = db.conn().prepare(&format!(
        "SELECT id, json_extract(payload, '$.claim_id'), payload FROM outbox_message \
         WHERE destination = ?1 AND kind = ?2 AND delivery_state IN ('{pending}', '{failed}') \
           AND (next_attempt_at IS NULL OR next_attempt_at <= ?3) \
         ORDER BY created_at, id",
        pending = DeliveryState::Pending.as_str(),
        failed = DeliveryState::Failed.as_str(),
    ))?;
    statement
        .query_map(
            params![
                CLEARINGHOUSE_DESTINATION,
                CLAIM_SUBMISSION_KIND,
                SqlInstant(db.now_utc())
            ],
            |row| {
                Ok(PendingMessage {
                    id: row.get(0)?,
                    claim_id: row.get(1)?,
                    payload: row.get(2)?,
                })
            },
        )?
        .collect()
}

fn outbound(message: &PendingMessage) -> OutboundMessage {
    OutboundMessage {
        outbox_message_id: message.id.clone(),
        idempotency_key: format!("outbox-{}", message.id),
        payload: message.payload.clone(),
    }
}

pub(crate) fn acknowledge_claim_outbox(
    db: &Db,
    claim_id: &str,
    reference: &str,
) -> Result<(), CommandError> {
    let message = db.conn().query_row(
        "SELECT id, json_extract(payload, '$.claim_id'), payload FROM outbox_message \
         WHERE destination = ?1 AND kind = ?2 \
           AND json_extract(payload, '$.claim_id') = ?3 \
           AND delivery_state = ?4 \
         ORDER BY created_at, id LIMIT 1",
        params![
            CLEARINGHOUSE_DESTINATION,
            CLAIM_SUBMISSION_KIND,
            claim_id,
            DeliveryState::Pending.as_str(),
        ],
        |row| {
            Ok(PendingMessage {
                id: row.get(0)?,
                claim_id: row.get(1)?,
                payload: row.get(2)?,
            })
        },
    )?;
    acknowledge(
        db,
        &message,
        &Acknowledgement {
            reference: reference.to_string(),
        },
    )
}

fn acknowledge(
    db: &Db,
    message: &PendingMessage,
    acknowledgement: &Acknowledgement,
) -> Result<(), CommandError> {
    let key = format!("outbox-{}-acknowledged", message.id);
    commands::run_as_system(
        db,
        claims::ACKNOWLEDGE_CLAIM_SUBMISSION,
        &key,
        &sha256_hex(key.as_bytes()),
        |db, request, command_id| -> Result<String, ClaimError> {
            let event_id = claims::append_acknowledged(
                db,
                request,
                &message.claim_id,
                &message.id,
                &acknowledgement.reference,
                command_id,
            )?;
            apply_delivery_event(db, &message.id, DeliveryEvent::SentOk)?;
            db.conn().execute(
                "UPDATE outbox_message \
                 SET attempts = attempts + 1, sent_at = ?1, last_error = NULL, \
                     next_attempt_at = NULL \
                 WHERE id = ?2",
                params![SqlInstant(db.now_utc()), message.id],
            )?;
            Ok(event_id)
        },
    )
    .map(|_| ())
}

fn record_failure(
    db: &Db,
    message: &PendingMessage,
    last_error: &str,
    event: DeliveryEvent,
) -> Result<(), CommandError> {
    let attempts: i64 = db.conn().query_row(
        "SELECT attempts + 1 FROM outbox_message WHERE id = ?1",
        [&message.id],
        |row| row.get(0),
    )?;
    let key = format!("outbox-{}-attempt-{attempts}", message.id);
    commands::run_as_system(
        db,
        RECORD_FAILURE_OPERATION,
        &key,
        &sha256_hex(key.as_bytes()),
        |db, _, _| -> rusqlite::Result<String> {
            let state = apply_delivery_event(db, &message.id, event)?;
            let next_attempt = (state == DeliveryState::Failed)
                .then(|| SqlInstant(db.now_utc() + backoff(attempts)));
            db.conn().execute(
                "UPDATE outbox_message \
                 SET attempts = ?1, last_error = ?2, next_attempt_at = ?3 WHERE id = ?4",
                params![attempts, last_error, next_attempt, message.id],
            )?;
            Ok(message.id.to_string())
        },
    )
    .map(|_| ())
}

fn backoff(attempts: i64) -> Duration {
    let doublings = u32::try_from(attempts - 1)
        .unwrap_or(0)
        .min(MAX_BACKOFF_DOUBLINGS);
    Duration::seconds(BASE_BACKOFF_SECONDS << doublings)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum MessagingChannel {
    Sms,
    Email,
    Phone,
}

impl MessagingChannel {
    pub fn as_str(self) -> &'static str {
        match self {
            MessagingChannel::Sms => "sms",
            MessagingChannel::Email => "email",
            MessagingChannel::Phone => "phone",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text {
            "sms" => Some(MessagingChannel::Sms),
            "email" => Some(MessagingChannel::Email),
            "phone" => Some(MessagingChannel::Phone),
            _ => None,
        }
    }

    pub(crate) fn to_communication_channel(self) -> CommunicationChannel {
        match self {
            MessagingChannel::Sms => CommunicationChannel::Text,
            MessagingChannel::Email => CommunicationChannel::Email,
            MessagingChannel::Phone => CommunicationChannel::Phone,
        }
    }
}

impl ToSql for MessagingChannel {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(self.as_str().into())
    }
}

impl FromSql for MessagingChannel {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        value
            .as_str()
            .and_then(|text| Self::parse(text).ok_or(FromSqlError::InvalidType))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum MessagingPurpose {
    AppointmentReminders,
    Recall,
    Marketing,
}

impl MessagingPurpose {
    pub fn as_str(self) -> &'static str {
        match self {
            MessagingPurpose::AppointmentReminders => "appointment_reminders",
            MessagingPurpose::Recall => "recall",
            MessagingPurpose::Marketing => "marketing",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text {
            "appointment_reminders" => Some(MessagingPurpose::AppointmentReminders),
            "recall" => Some(MessagingPurpose::Recall),
            "marketing" => Some(MessagingPurpose::Marketing),
            _ => None,
        }
    }
}

impl ToSql for MessagingPurpose {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(self.as_str().into())
    }
}

impl FromSql for MessagingPurpose {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        value
            .as_str()
            .and_then(|text| Self::parse(text).ok_or(FromSqlError::InvalidType))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsentStatus {
    Granted,
    Revoked,
}

impl ConsentStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            ConsentStatus::Granted => "granted",
            ConsentStatus::Revoked => "revoked",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text {
            "granted" => Some(ConsentStatus::Granted),
            "revoked" => Some(ConsentStatus::Revoked),
            _ => None,
        }
    }
}

impl ToSql for ConsentStatus {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(self.as_str().into())
    }
}

impl FromSql for ConsentStatus {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        value
            .as_str()
            .and_then(|text| Self::parse(text).ok_or(FromSqlError::InvalidType))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsentSource {
    VerbalFrontDesk,
    WebForm,
    SmsReply,
}

impl ConsentSource {
    pub fn as_str(self) -> &'static str {
        match self {
            ConsentSource::VerbalFrontDesk => "verbal_front_desk",
            ConsentSource::WebForm => "web_form",
            ConsentSource::SmsReply => "sms_reply",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text {
            "verbal_front_desk" => Some(ConsentSource::VerbalFrontDesk),
            "web_form" => Some(ConsentSource::WebForm),
            "sms_reply" => Some(ConsentSource::SmsReply),
            _ => None,
        }
    }
}

impl ToSql for ConsentSource {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(self.as_str().into())
    }
}

impl FromSql for ConsentSource {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        value
            .as_str()
            .and_then(|text| Self::parse(text).ok_or(FromSqlError::InvalidType))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewMessagingConsent<'a> {
    pub person_id: &'a str,
    pub channel: MessagingChannel,
    pub purpose: MessagingPurpose,
    pub status: ConsentStatus,
    pub source: ConsentSource,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessagingConsentRecord {
    pub id: String,
    pub position: i64,
    pub person_id: String,
    pub channel: MessagingChannel,
    pub purpose: MessagingPurpose,
    pub status: ConsentStatus,
    pub recorded_at: NaiveDateTime,
    pub source: ConsentSource,
    pub recorded_by_user_id: String,
    pub command_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewPatientMessage<'a> {
    pub person_id: &'a str,
    pub channel: MessagingChannel,
    pub purpose: MessagingPurpose,
    pub payload: &'a str,
}

#[derive(Debug)]
pub enum MessagingError {
    UnknownPerson,
    PersonNotActive,
    PersonDeceased {
        deceased_on: NaiveDate,
    },
    NoConsent {
        channel: MessagingChannel,
        purpose: MessagingPurpose,
    },
    ConsentRevoked {
        channel: MessagingChannel,
        purpose: MessagingPurpose,
        revoked_at: NaiveDateTime,
    },
    MarketingOptedOut {
        opted_out_on: NaiveDate,
    },
    OutreachStopped {
        reason: OutreachReason,
    },
    ChannelNotPermitted {
        preferred: CommunicationChannel,
    },
    EmptyPayload,
    Zone(ZoneError),
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for MessagingError {
    fn from(failure: rusqlite::Error) -> Self {
        MessagingError::Database(failure)
    }
}

impl From<ZoneError> for MessagingError {
    fn from(failure: ZoneError) -> Self {
        match failure {
            ZoneError::Database(database) => MessagingError::Database(database),
            other => MessagingError::Zone(other),
        }
    }
}

impl From<MessagingError> for CommandError {
    fn from(failure: MessagingError) -> Self {
        match failure {
            MessagingError::Database(database) => CommandError::Database(database),
            MessagingError::Zone(zone) => CommandError::Zone(zone),
            other => CommandError::Messaging(other),
        }
    }
}

fn require_active_person(db: &Db, person_id: &str) -> Result<Option<NaiveDate>, MessagingError> {
    let found: Option<(Option<NaiveDate>, String)> = db
        .conn()
        .query_row(
            "SELECT deceased_on, record_state FROM person WHERE id = ?1",
            [person_id],
            |row| {
                Ok((
                    row.get::<_, Option<SqlDate>>(0)?.map(|date| date.0),
                    row.get(1)?,
                ))
            },
        )
        .optional()?;
    let Some((deceased_on, state)) = found else {
        return Err(MessagingError::UnknownPerson);
    };
    if state != ACTIVE_STATE {
        return Err(MessagingError::PersonNotActive);
    }
    Ok(deceased_on)
}

pub fn record_messaging_consent(
    db: &Db,
    request: &CommandRequest,
    input: &NewMessagingConsent,
) -> Result<String, CommandError> {
    let patient_id = patients::patient_of_person(db, input.person_id)?;
    commands::run_refusable(
        db,
        RECORD_MESSAGING_CONSENT,
        request,
        EDIT,
        patient_id.as_deref(),
        |db, command_id| write_messaging_consent(db, request, input, command_id),
    )
}

fn write_messaging_consent(
    db: &Db,
    request: &CommandRequest,
    input: &NewMessagingConsent,
    command_id: &str,
) -> Result<String, MessagingError> {
    require_active_person(db, input.person_id)?;
    let id = new_ulid(db)?;
    let recorded_at = db.now_utc();
    db.conn().execute(
        "INSERT INTO messaging_consent \
         (id, position, person_id, channel, purpose, status, recorded_at, source, recorded_by_user_id, command_id) \
         VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM messaging_consent), ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            id,
            input.person_id,
            input.channel,
            input.purpose,
            input.status,
            SqlInstant(recorded_at),
            input.source,
            request.user_id,
            command_id,
        ],
    )?;
    let patient_id = patients::patient_of_person(db, input.person_id)?;
    commands::audit_success(
        db,
        request,
        RECORD_MESSAGING_CONSENT,
        MESSAGING_CONSENT_TABLE,
        &id,
        patient_id.as_deref(),
        command_id,
    )?;
    Ok(id)
}

fn map_consent_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<MessagingConsentRecord> {
    Ok(MessagingConsentRecord {
        id: row.get(0)?,
        position: row.get(1)?,
        person_id: row.get(2)?,
        channel: row.get(3)?,
        purpose: row.get(4)?,
        status: row.get(5)?,
        recorded_at: row.get::<_, SqlInstant>(6)?.0,
        source: row.get(7)?,
        recorded_by_user_id: row.get(8)?,
        command_id: row.get(9)?,
    })
}

pub fn person_messaging_consent_history(
    db: &Db,
    reader: &Reader,
    person_id: &str,
) -> Result<Vec<MessagingConsentRecord>, CommandError> {
    commands::authorize_read(
        db,
        reader,
        PERSON_MESSAGING_CONSENT_HISTORY,
        VIEW,
        ReadTarget::Scope {
            table: PERSON_TABLE,
            id: person_id,
        },
    )?;
    Ok(db.in_transaction(|db| {
        let active: bool = db.conn().query_row(
            "SELECT EXISTS (SELECT 1 FROM person WHERE id = ?1 AND record_state = ?2)",
            params![person_id, ACTIVE_STATE],
            |row| row.get(0),
        )?;
        if !active {
            return Ok(Vec::new());
        }
        let mut statement = db.conn().prepare(
            "SELECT id, position, person_id, channel, purpose, status, recorded_at, source, \
                    recorded_by_user_id, command_id \
             FROM messaging_consent \
             WHERE person_id = ?1 \
             ORDER BY position ASC",
        )?;
        let rows = statement
            .query_map([person_id], map_consent_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let patient_id = patients::patient_of_person(db, person_id)?;
        commands::audit_read(
            db,
            reader.user_id,
            PERSON_MESSAGING_CONSENT_HISTORY,
            PERSON_TABLE,
            person_id,
            patient_id.as_deref(),
            ReadOutcome::Success,
        )?;
        Ok::<_, rusqlite::Error>(rows)
    })?)
}

pub fn current_messaging_consent(
    db: &Db,
    reader: &Reader,
    person_id: &str,
) -> Result<Vec<MessagingConsentRecord>, CommandError> {
    commands::authorize_read(
        db,
        reader,
        CURRENT_MESSAGING_CONSENT,
        VIEW,
        ReadTarget::Scope {
            table: PERSON_TABLE,
            id: person_id,
        },
    )?;
    Ok(db.in_transaction(|db| {
        let active: bool = db.conn().query_row(
            "SELECT EXISTS (SELECT 1 FROM person WHERE id = ?1 AND record_state = ?2)",
            params![person_id, ACTIVE_STATE],
            |row| row.get(0),
        )?;
        if !active {
            return Ok(Vec::new());
        }
        let mut statement = db.conn().prepare(
            "SELECT mc.id, mc.position, mc.person_id, mc.channel, mc.purpose, mc.status, \
                    mc.recorded_at, mc.source, mc.recorded_by_user_id, mc.command_id \
             FROM messaging_consent mc \
             WHERE mc.person_id = ?1 \
               AND mc.position = ( \
                 SELECT MAX(latest.position) \
                 FROM messaging_consent latest \
                 WHERE latest.person_id = mc.person_id \
                   AND latest.channel = mc.channel \
                   AND latest.purpose = mc.purpose \
               ) \
             ORDER BY mc.channel ASC, mc.purpose ASC",
        )?;
        let rows = statement
            .query_map([person_id], map_consent_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let patient_id = patients::patient_of_person(db, person_id)?;
        commands::audit_read(
            db,
            reader.user_id,
            CURRENT_MESSAGING_CONSENT,
            PERSON_TABLE,
            person_id,
            patient_id.as_deref(),
            ReadOutcome::Success,
        )?;
        Ok::<_, rusqlite::Error>(rows)
    })?)
}

fn outreach_stop_blocks(reason: OutreachReason, purpose: MessagingPurpose) -> bool {
    match purpose {
        MessagingPurpose::Marketing | MessagingPurpose::Recall => true,
        MessagingPurpose::AppointmentReminders => {
            matches!(
                reason,
                OutreachReason::Deceased | OutreachReason::DoNotContact
            )
        }
    }
}

pub(crate) fn latest_consent(
    db: &Db,
    person_id: &str,
    channel: MessagingChannel,
    purpose: MessagingPurpose,
) -> rusqlite::Result<Option<(ConsentStatus, NaiveDateTime)>> {
    db.conn()
        .query_row(
            "SELECT status, recorded_at FROM messaging_consent \
             WHERE person_id = ?1 AND channel = ?2 AND purpose = ?3 \
             ORDER BY position DESC LIMIT 1",
            params![person_id, channel, purpose],
            |row| Ok((row.get(0)?, row.get::<_, SqlInstant>(1)?.0)),
        )
        .optional()
}

pub fn check_message_allowed(
    db: &Db,
    person_id: &str,
    channel: MessagingChannel,
    purpose: MessagingPurpose,
) -> Result<(), MessagingError> {
    if let Some(deceased_on) = require_active_person(db, person_id)? {
        return Err(MessagingError::PersonDeceased { deceased_on });
    }
    match latest_consent(db, person_id, channel, purpose)? {
        None => return Err(MessagingError::NoConsent { channel, purpose }),
        Some((ConsentStatus::Revoked, revoked_at)) => {
            return Err(MessagingError::ConsentRevoked {
                channel,
                purpose,
                revoked_at,
            });
        }
        Some((ConsentStatus::Granted, _)) => {}
    }
    let patient_row: Option<(String, String, Option<OutreachReason>)> = db
        .conn()
        .query_row(
            "SELECT id, home_office_id, outreach_stop FROM patient \
             WHERE person_id = ?1 AND record_state = ?2",
            params![person_id, ACTIVE_STATE],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    if let Some((patient_id, home_office_id, outreach_stop)) = patient_row {
        if purpose == MessagingPurpose::Marketing
            && let Some(consent) =
                communication::marketing_consent_of(db, &patient_id)?.filter(|row| row.opted_out)
        {
            let opted_out_on = local_time::local_date_at(db, &home_office_id, consent.occurred_at)?;
            return Err(MessagingError::MarketingOptedOut { opted_out_on });
        }
        if let Some(reason) = outreach_stop.filter(|reason| outreach_stop_blocks(*reason, purpose))
        {
            return Err(MessagingError::OutreachStopped { reason });
        }
        if let Some(pref) = communication::preference_of(db, &patient_id)?
            && pref.preferred_channel != channel.to_communication_channel()
        {
            return Err(MessagingError::ChannelNotPermitted {
                preferred: pref.preferred_channel,
            });
        }
    }
    Ok(())
}

pub fn queue_patient_message(
    db: &Db,
    request: &CommandRequest,
    message: &NewPatientMessage,
) -> Result<String, CommandError> {
    let patient_id = patients::patient_of_person(db, message.person_id)?;
    commands::run_refusable(
        db,
        QUEUE_PATIENT_MESSAGE,
        request,
        EDIT,
        patient_id.as_deref(),
        |db, command_id| write_patient_message(db, request, message, command_id),
    )
}

pub(crate) fn write_patient_message(
    db: &Db,
    request: &CommandRequest,
    message: &NewPatientMessage,
    command_id: &str,
) -> Result<String, MessagingError> {
    check_message_allowed(db, message.person_id, message.channel, message.purpose)?;
    let payload = message.payload.trim();
    if payload.is_empty() {
        return Err(MessagingError::EmptyPayload);
    }
    let kind = format!("{}:{}", message.channel.as_str(), message.purpose.as_str());
    let outbox_id = enqueue(
        db,
        command_id,
        PATIENT_MESSAGING_DESTINATION,
        &kind,
        payload,
    )?;
    let patient_id = patients::patient_of_person(db, message.person_id)?;
    commands::audit_success(
        db,
        request,
        QUEUE_PATIENT_MESSAGE,
        OUTBOX_MESSAGE_TABLE,
        &outbox_id,
        patient_id.as_deref(),
        command_id,
    )?;
    Ok(outbox_id)
}
