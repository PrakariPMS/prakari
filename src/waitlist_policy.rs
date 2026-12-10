use std::collections::BTreeSet;

use chrono::{Duration, NaiveDateTime};
use rusqlite::{OptionalExtension, params};

use crate::commands::{self, CommandError, CommandRequest, ReadTarget, Reader};
use crate::dates::{SqlInstant, instant_text, local_datetime_text, parse_local_datetime};
use crate::db::Db;
use crate::ids::new_ulid;
use crate::journal::{self, JournalError, NewEntry, NewLine};
use crate::local_time::{self, ZoneError};
use crate::messaging::{self, MessagingChannel, MessagingPurpose};
use crate::permissions::{Access, Permission};
use crate::receipts::{self, ReceiptError, Tender};
use crate::schedule::{self, BookingError, CancelReason};

const SET_PRACTICE_POLICIES: &str = "set_practice_policies";
const ADD_WAITLIST_ENTRY: &str = "add_waitlist_entry";
const REMOVE_WAITLIST_ENTRY: &str = "remove_waitlist_entry";
const ACCEPT_WAITLIST_OFFER: &str = "accept_waitlist_offer";
const DECLINE_WAITLIST_OFFER: &str = "decline_waitlist_offer";
const WAIVE_LATE_CANCEL_FEE: &str = "waive_late_cancel_fee";
const COLLECT_APPOINTMENT_DEPOSIT: &str = "collect_appointment_deposit";
const APPLY_APPOINTMENT_DEPOSIT: &str = "apply_appointment_deposit";
const LIST_WAITLIST: &str = "list_waitlist";
const PRACTICE_POLICIES: &str = "practice_policies";

const PRACTICE_TABLE: &str = "practice";
const WAITLIST_ENTRY_TABLE: &str = "waitlist_entry";
const WAITLIST_OFFER_TABLE: &str = "waitlist_offer";
const LATE_CANCEL_FEE_TABLE: &str = "late_cancel_fee";
const APPOINTMENT_DEPOSIT_TABLE: &str = "appointment_deposit";

const ACCOUNTS_RECEIVABLE: &str = "accounts_receivable";
const FEE_INCOME: &str = "fee_income";
const OFFICE_CHART_ROLE: &str = "office";
const DEFAULT_WAITLIST_DESTINATION: &str = "waitlist";
const WAITLIST_OFFER_OUTBOX_KIND: &str = "waitlist_offer";
const APPOINTMENT_CONFIRMATION_OUTBOX_KIND: &str = "appointment_confirmation";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitlistEntryState {
    Waiting,
    Booked,
    Removed,
}

impl WaitlistEntryState {
    pub const fn as_str(self) -> &'static str {
        match self {
            WaitlistEntryState::Waiting => "waiting",
            WaitlistEntryState::Booked => "booked",
            WaitlistEntryState::Removed => "removed",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "waiting" => Some(WaitlistEntryState::Waiting),
            "booked" => Some(WaitlistEntryState::Booked),
            "removed" => Some(WaitlistEntryState::Removed),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitlistEntryEvent {
    Book,
    Remove,
}

pub fn waitlist_entry_transition(
    state: WaitlistEntryState,
    event: WaitlistEntryEvent,
) -> Result<WaitlistEntryState, WaitlistPolicyError> {
    match (state, event) {
        (WaitlistEntryState::Waiting, WaitlistEntryEvent::Book) => Ok(WaitlistEntryState::Booked),
        (WaitlistEntryState::Waiting, WaitlistEntryEvent::Remove) => {
            Ok(WaitlistEntryState::Removed)
        }
        (WaitlistEntryState::Booked | WaitlistEntryState::Removed, _) => {
            Err(WaitlistPolicyError::EntryAlreadyClosed)
        }
    }
}

pub fn waitlist_entry_allowed_actions(state: WaitlistEntryState) -> &'static [&'static str] {
    match state {
        WaitlistEntryState::Waiting => &["remove"],
        WaitlistEntryState::Booked | WaitlistEntryState::Removed => &[],
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitlistOfferState {
    Queued,
    Offered,
    Accepted,
    Declined,
    Superseded,
}

impl WaitlistOfferState {
    pub const fn as_str(self) -> &'static str {
        match self {
            WaitlistOfferState::Queued => "queued",
            WaitlistOfferState::Offered => "offered",
            WaitlistOfferState::Accepted => "accepted",
            WaitlistOfferState::Declined => "declined",
            WaitlistOfferState::Superseded => "superseded",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "queued" => Some(WaitlistOfferState::Queued),
            "offered" => Some(WaitlistOfferState::Offered),
            "accepted" => Some(WaitlistOfferState::Accepted),
            "declined" => Some(WaitlistOfferState::Declined),
            "superseded" => Some(WaitlistOfferState::Superseded),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitlistOfferEvent {
    Promote,
    Accept,
    Decline,
    Supersede,
}

pub fn waitlist_offer_transition(
    state: WaitlistOfferState,
    event: WaitlistOfferEvent,
) -> Result<WaitlistOfferState, WaitlistPolicyError> {
    match (state, event) {
        (WaitlistOfferState::Queued, WaitlistOfferEvent::Promote) => {
            Ok(WaitlistOfferState::Offered)
        }
        (WaitlistOfferState::Offered, WaitlistOfferEvent::Accept) => {
            Ok(WaitlistOfferState::Accepted)
        }
        (WaitlistOfferState::Offered, WaitlistOfferEvent::Decline) => {
            Ok(WaitlistOfferState::Declined)
        }
        (
            WaitlistOfferState::Offered | WaitlistOfferState::Queued,
            WaitlistOfferEvent::Supersede,
        ) => Ok(WaitlistOfferState::Superseded),
        (WaitlistOfferState::Accepted | WaitlistOfferState::Superseded, _) => {
            Err(WaitlistPolicyError::SlotAlreadyFilled)
        }
        _ => Err(WaitlistPolicyError::OfferNotOffered),
    }
}

pub fn waitlist_offer_allowed_actions(state: WaitlistOfferState) -> &'static [&'static str] {
    match state {
        WaitlistOfferState::Offered => &["accept", "decline"],
        WaitlistOfferState::Queued
        | WaitlistOfferState::Accepted
        | WaitlistOfferState::Declined
        | WaitlistOfferState::Superseded => &[],
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppointmentDepositState {
    PendingDeposit,
    Held,
    Applied,
    Refunded,
}

impl AppointmentDepositState {
    pub const fn as_str(self) -> &'static str {
        match self {
            AppointmentDepositState::PendingDeposit => "pending_deposit",
            AppointmentDepositState::Held => "held",
            AppointmentDepositState::Applied => "applied",
            AppointmentDepositState::Refunded => "refunded",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "pending_deposit" => Some(AppointmentDepositState::PendingDeposit),
            "held" => Some(AppointmentDepositState::Held),
            "applied" => Some(AppointmentDepositState::Applied),
            "refunded" => Some(AppointmentDepositState::Refunded),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppointmentDepositEvent {
    Collect,
    Apply,
    Refund,
}

pub fn deposit_transition(
    state: AppointmentDepositState,
    event: AppointmentDepositEvent,
) -> Result<AppointmentDepositState, WaitlistPolicyError> {
    match (state, event) {
        (AppointmentDepositState::PendingDeposit, AppointmentDepositEvent::Collect) => {
            Ok(AppointmentDepositState::Held)
        }
        (AppointmentDepositState::Held, AppointmentDepositEvent::Apply) => {
            Ok(AppointmentDepositState::Applied)
        }
        (
            AppointmentDepositState::Held | AppointmentDepositState::Applied,
            AppointmentDepositEvent::Refund,
        ) => Ok(AppointmentDepositState::Refunded),
        (_, AppointmentDepositEvent::Collect) => Err(WaitlistPolicyError::DepositAlreadyCollected),
        _ => Err(WaitlistPolicyError::DepositNotHeld),
    }
}

pub fn deposit_allowed_actions(state: AppointmentDepositState) -> &'static [&'static str] {
    match state {
        AppointmentDepositState::PendingDeposit => &["collect"],
        AppointmentDepositState::Held => &["apply"],
        AppointmentDepositState::Applied | AppointmentDepositState::Refunded => &[],
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitlistPriority {
    Urgent,
    Normal,
}

impl WaitlistPriority {
    pub const fn as_str(self) -> &'static str {
        match self {
            WaitlistPriority::Urgent => "urgent",
            WaitlistPriority::Normal => "normal",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "urgent" => Some(WaitlistPriority::Urgent),
            "normal" => Some(WaitlistPriority::Normal),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PracticePolicies {
    pub late_cancel_hours: i64,
    pub late_cancel_fee_cents: i64,
    pub late_cancel_fee_code: String,
    pub long_visit_threshold_minutes: i64,
    pub long_visit_deposit_cents: i64,
    pub forbid_delete_finalized_perio: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct NewWaitlistEntry<'a> {
    pub office_id: &'a str,
    pub patient_id: &'a str,
    pub provider_id: Option<&'a str>,
    pub appointment_type_id: Option<&'a str>,
    pub needed_minutes: i64,
    pub priority: WaitlistPriority,
    pub notes: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitlistEntryView {
    pub id: String,
    pub position: i64,
    pub office_id: String,
    pub patient_id: String,
    pub patient_name: String,
    pub chart_id: String,
    pub provider_id: Option<String>,
    pub provider_name: Option<String>,
    pub appointment_type_id: Option<String>,
    pub appointment_type_name: Option<String>,
    pub needed_minutes: i64,
    pub priority: WaitlistPriority,
    pub notes: Option<String>,
    pub status: String,
    pub added_at: String,
    pub booked_appointment_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitlistOfferView {
    pub id: String,
    pub waitlist_entry_id: String,
    pub source_appointment_id: String,
    pub office_id: String,
    pub patient_id: String,
    pub patient_name: String,
    pub starts_local: String,
    pub ends_local: String,
    pub operatory_id: Option<String>,
    pub operatory_name: Option<String>,
    pub provider_id: Option<String>,
    pub provider_name: Option<String>,
    pub offer_order: i64,
    pub status: String,
    pub allowed_actions: Vec<String>,
    pub offered_at: Option<String>,
    pub responded_at: Option<String>,
    pub booked_appointment_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitlistBoard {
    pub office_id: String,
    pub entries: Vec<WaitlistEntryView>,
    pub offers: Vec<WaitlistOfferView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcceptedWaitlistOffer {
    pub offer_id: String,
    pub waitlist_entry_id: String,
    pub appointment_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeclinedWaitlistOffer {
    pub offer_id: String,
    pub next_offer_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LateCancelFeeView {
    pub id: String,
    pub appointment_id: String,
    pub patient_id: String,
    pub office_id: String,
    pub journal_entry_id: String,
    pub amount_cents: i64,
    pub code: String,
    pub note: String,
    pub waived_at: Option<String>,
    pub waived_by: Option<String>,
    pub waive_reason: Option<String>,
    pub waive_journal_entry_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppointmentDepositSummary {
    pub id: String,
    pub appointment_id: String,
    pub status: String,
    pub allowed_actions: Vec<String>,
    pub held: bool,
    pub required_cents: i64,
    pub collected_cents: i64,
    pub receipt_id: Option<String>,
    pub policy_notice: String,
    pub confirmation_text: Option<String>,
    pub collected_at: Option<String>,
    pub applied_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CancelPolicyOutcome {
    pub late_cancel_fee_id: Option<String>,
    pub late_cancel_fee_cents: Option<i64>,
    pub waitlist_offers_created: i64,
}

#[derive(Debug)]
pub enum WaitlistPolicyError {
    InvalidLateCancelHours,
    InvalidLateCancelFee,
    BlankLateCancelFeeCode,
    InvalidLongVisitThreshold,
    InvalidLongVisitDeposit,
    UnknownOffice,
    UnknownPatient,
    UnknownProvider,
    UnknownAppointmentType,
    InvalidNeededMinutes,
    UnknownWaitlistEntry,
    EntryAlreadyClosed,
    UnknownOffer,
    SlotAlreadyFilled,
    OfferNotOffered,
    EntryNoLongerWaiting,
    UnknownLateCancelFee,
    FeeAlreadyWaived,
    BlankWaiveReason,
    UnknownAppointment,
    NoDepositRequired,
    DepositAlreadyCollected,
    DepositAmountTooLow { required_cents: i64 },
    DepositNotHeld,
    NothingToApply,
    MissingAccount { role: &'static str },
    Booking(Box<BookingError>),
    Journal(JournalError),
    Receipt(ReceiptError),
    Zone(ZoneError),
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for WaitlistPolicyError {
    fn from(failure: rusqlite::Error) -> Self {
        WaitlistPolicyError::Database(failure)
    }
}

impl From<ZoneError> for WaitlistPolicyError {
    fn from(failure: ZoneError) -> Self {
        match failure {
            ZoneError::Database(inner) => WaitlistPolicyError::Database(inner),
            other => WaitlistPolicyError::Zone(other),
        }
    }
}

impl From<JournalError> for WaitlistPolicyError {
    fn from(failure: JournalError) -> Self {
        match failure {
            JournalError::Database(inner) => WaitlistPolicyError::Database(inner),
            JournalError::Zone(inner) => WaitlistPolicyError::Zone(inner),
            other => WaitlistPolicyError::Journal(other),
        }
    }
}

impl From<ReceiptError> for WaitlistPolicyError {
    fn from(failure: ReceiptError) -> Self {
        match failure {
            ReceiptError::Database(inner) => WaitlistPolicyError::Database(inner),
            ReceiptError::Journal(inner) => WaitlistPolicyError::from(inner),
            ReceiptError::Zone(inner) => WaitlistPolicyError::Zone(inner),
            other => WaitlistPolicyError::Receipt(other),
        }
    }
}

impl From<BookingError> for WaitlistPolicyError {
    fn from(failure: BookingError) -> Self {
        match failure {
            BookingError::Database(inner) => WaitlistPolicyError::Database(inner),
            other => WaitlistPolicyError::Booking(Box::new(other)),
        }
    }
}

impl From<WaitlistPolicyError> for CommandError {
    fn from(failure: WaitlistPolicyError) -> Self {
        match failure {
            WaitlistPolicyError::Database(inner) => CommandError::Database(inner),
            WaitlistPolicyError::Zone(inner) => CommandError::from(inner),
            WaitlistPolicyError::Journal(inner) => inner.into(),
            WaitlistPolicyError::Receipt(inner) => inner.into(),
            WaitlistPolicyError::Booking(inner) => (*inner).into(),
            other => CommandError::WaitlistPolicy(other),
        }
    }
}

pub(crate) struct CancelledSlot {
    pub appointment_id: String,
    pub office_id: String,
    pub patient_id: String,
    pub chart_id: String,
    pub starts_local: String,
    pub ends_local: String,
    pub starts_at_utc: NaiveDateTime,
    pub operatory_id: Option<String>,
    pub provider_ids: Vec<String>,
    pub primary_provider_id: Option<String>,
}

pub fn practice_policies(db: &Db, reader: &Reader) -> Result<PracticePolicies, CommandError> {
    commands::read(
        db,
        reader,
        PRACTICE_POLICIES,
        Access {
            permission: Permission::SetupCatalog,
            office_id: None,
        },
        ReadTarget::Query,
        read_practice_policies_raw,
    )
}

pub(crate) fn forbid_delete_finalized_perio(db: &Db) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT forbid_delete_finalized_perio FROM practice LIMIT 1",
        [],
        |row| row.get(0),
    )
}

fn read_practice_policies_raw(db: &Db) -> Result<PracticePolicies, WaitlistPolicyError> {
    db.conn()
        .query_row(
            "SELECT late_cancel_hours, late_cancel_fee_cents, late_cancel_fee_code, \
                    long_visit_threshold_minutes, long_visit_deposit_cents, \
                    forbid_delete_finalized_perio \
             FROM practice LIMIT 1",
            [],
            |row| {
                Ok(PracticePolicies {
                    late_cancel_hours: row.get(0)?,
                    late_cancel_fee_cents: row.get(1)?,
                    late_cancel_fee_code: row.get(2)?,
                    long_visit_threshold_minutes: row.get(3)?,
                    long_visit_deposit_cents: row.get(4)?,
                    forbid_delete_finalized_perio: row.get(5)?,
                })
            },
        )
        .map_err(WaitlistPolicyError::from)
}

pub fn set_practice_policies(
    db: &Db,
    request: &CommandRequest,
    update: &PracticePolicies,
) -> Result<PracticePolicies, CommandError> {
    let stored = commands::run_refusable(
        db,
        SET_PRACTICE_POLICIES,
        request,
        Access {
            permission: Permission::SetupCatalog,
            office_id: None,
        },
        None,
        |db, command_id| {
            validate_policies(update)?;
            let code = update.late_cancel_fee_code.trim();
            let practice_id: String =
                db.conn()
                    .query_row("SELECT id FROM practice LIMIT 1", [], |row| row.get(0))?;
            db.conn().execute(
                "UPDATE practice \
                 SET late_cancel_hours = ?1, late_cancel_fee_cents = ?2, \
                     late_cancel_fee_code = ?3, long_visit_threshold_minutes = ?4, \
                     long_visit_deposit_cents = ?5, forbid_delete_finalized_perio = ?6 \
                 WHERE id = ?7",
                params![
                    update.late_cancel_hours,
                    update.late_cancel_fee_cents,
                    code,
                    update.long_visit_threshold_minutes,
                    update.long_visit_deposit_cents,
                    i64::from(update.forbid_delete_finalized_perio),
                    practice_id,
                ],
            )?;
            commands::audit_success(
                db,
                request,
                SET_PRACTICE_POLICIES,
                PRACTICE_TABLE,
                &practice_id,
                None,
                command_id.id(),
            )?;
            Ok::<String, WaitlistPolicyError>(practice_id)
        },
    )?;
    let _ = stored;
    read_practice_policies_raw(db).map_err(CommandError::from)
}

fn validate_policies(update: &PracticePolicies) -> Result<(), WaitlistPolicyError> {
    if update.late_cancel_hours < 0 {
        return Err(WaitlistPolicyError::InvalidLateCancelHours);
    }
    if update.late_cancel_fee_cents < 0 {
        return Err(WaitlistPolicyError::InvalidLateCancelFee);
    }
    if update.late_cancel_fee_code.trim().is_empty() {
        return Err(WaitlistPolicyError::BlankLateCancelFeeCode);
    }
    if update.long_visit_threshold_minutes <= 0 {
        return Err(WaitlistPolicyError::InvalidLongVisitThreshold);
    }
    if update.long_visit_deposit_cents < 0 {
        return Err(WaitlistPolicyError::InvalidLongVisitDeposit);
    }
    Ok(())
}

pub fn add_waitlist_entry(
    db: &Db,
    request: &CommandRequest,
    entry: &NewWaitlistEntry,
) -> Result<String, CommandError> {
    let offices = office_scope_for_id(db, entry.office_id)?;
    commands::run_refusable_at_offices(
        db,
        ADD_WAITLIST_ENTRY,
        request,
        Permission::ScheduleBook,
        &offices,
        Some(entry.patient_id),
        |db, command_id| {
            if !office_exists(db, entry.office_id)? {
                return Err(WaitlistPolicyError::UnknownOffice);
            }
            if entry.needed_minutes <= 0 {
                return Err(WaitlistPolicyError::InvalidNeededMinutes);
            }
            let chart_id = office_chart_of_patient(db, entry.patient_id)?
                .ok_or(WaitlistPolicyError::UnknownPatient)?;
            if let Some(provider_id) = entry.provider_id
                && !provider_exists(db, provider_id)?
            {
                return Err(WaitlistPolicyError::UnknownProvider);
            }
            if let Some(appointment_type_id) = entry.appointment_type_id
                && !appointment_type_exists(db, appointment_type_id)?
            {
                return Err(WaitlistPolicyError::UnknownAppointmentType);
            }
            let notes = entry.notes.map(str::trim).filter(|value| !value.is_empty());
            let id = new_ulid(db)?;
            let position: i64 = db.conn().query_row(
                "SELECT COALESCE(MAX(position), 0) + 1 FROM waitlist_entry",
                [],
                |row| row.get(0),
            )?;
            let now = instant_text(db.now_utc());
            db.conn().execute(
                "INSERT INTO waitlist_entry \
                 (id, position, office_id, patient_id, chart_id, provider_id, \
                  appointment_type_id, needed_minutes, priority, notes, status, \
                  added_at, added_by, command_id) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'waiting', ?11, ?12, ?13)",
                params![
                    id,
                    position,
                    entry.office_id,
                    entry.patient_id,
                    chart_id,
                    entry.provider_id,
                    entry.appointment_type_id,
                    entry.needed_minutes,
                    entry.priority.as_str(),
                    notes,
                    now,
                    request.user_id,
                    command_id.id(),
                ],
            )?;
            commands::audit_success(
                db,
                request,
                ADD_WAITLIST_ENTRY,
                WAITLIST_ENTRY_TABLE,
                &id,
                Some(entry.patient_id),
                command_id.id(),
            )?;
            Ok::<String, WaitlistPolicyError>(id)
        },
    )
}

pub fn remove_waitlist_entry(
    db: &Db,
    request: &CommandRequest,
    entry_id: &str,
) -> Result<String, CommandError> {
    let scope = waitlist_entry_scope(db, entry_id)?;
    let offices = scope_offices(db, scope.as_ref().map(|row| row.0.as_str()))?;
    commands::run_refusable_at_offices(
        db,
        REMOVE_WAITLIST_ENTRY,
        request,
        Permission::ScheduleBook,
        &offices,
        scope.as_ref().map(|row| row.1.as_str()),
        |db, command_id| {
            let (office_id, patient_id, status): (String, String, String) = db
                .conn()
                .query_row(
                    "SELECT office_id, patient_id, status FROM waitlist_entry WHERE id = ?1",
                    [entry_id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()?
                .ok_or(WaitlistPolicyError::UnknownWaitlistEntry)?;
            let _ = office_id;
            let current_state = WaitlistEntryState::parse(&status)
                .ok_or(WaitlistPolicyError::EntryAlreadyClosed)?;
            let next_state = waitlist_entry_transition(current_state, WaitlistEntryEvent::Remove)?;
            db.conn().execute(
                "UPDATE waitlist_entry SET status = ?1 WHERE id = ?2",
                params![next_state.as_str(), entry_id],
            )?;
            let affected_sources = open_offer_sources_for_entry(db, entry_id)?;
            let now = instant_text(db.now_utc());
            db.conn().execute(
                "UPDATE waitlist_offer \
                 SET status = 'superseded', responded_at = COALESCE(responded_at, ?1) \
                 WHERE waitlist_entry_id = ?2 AND status IN ('offered', 'queued')",
                params![now, entry_id],
            )?;
            for source_id in affected_sources {
                promote_next_queued_offer(db, &source_id, command_id.id())?;
            }
            commands::audit_success(
                db,
                request,
                REMOVE_WAITLIST_ENTRY,
                WAITLIST_ENTRY_TABLE,
                entry_id,
                Some(&patient_id),
                command_id.id(),
            )?;
            Ok::<String, WaitlistPolicyError>(entry_id.to_string())
        },
    )
}

pub fn list_waitlist(
    db: &Db,
    reader: &Reader,
    office_id: &str,
) -> Result<WaitlistBoard, CommandError> {
    let offices = office_scope_for_id(db, office_id)?;
    let access_office = offices.first().map(String::as_str);
    commands::read(
        db,
        reader,
        LIST_WAITLIST,
        Access {
            permission: Permission::ScheduleView,
            office_id: access_office,
        },
        ReadTarget::Scope {
            table: "office",
            id: office_id,
        },
        |db| {
            if !office_exists(db, office_id)? {
                return Err(WaitlistPolicyError::UnknownOffice);
            }
            let entries = read_waitlist_entries(db, office_id)?;
            let offers = read_waitlist_offers(db, office_id)?;
            let patient_ids: BTreeSet<&str> = entries
                .iter()
                .map(|entry| entry.patient_id.as_str())
                .chain(offers.iter().map(|offer| offer.patient_id.as_str()))
                .collect();
            for patient_id in patient_ids {
                commands::audit_read_once(
                    db,
                    reader.user_id,
                    LIST_WAITLIST,
                    WAITLIST_ENTRY_TABLE,
                    office_id,
                    patient_id,
                )?;
            }
            Ok(WaitlistBoard {
                office_id: office_id.to_string(),
                entries,
                offers,
            })
        },
    )
}

pub fn accept_waitlist_offer(
    db: &Db,
    request: &CommandRequest,
    offer_id: &str,
) -> Result<AcceptedWaitlistOffer, CommandError> {
    let scope = waitlist_offer_scope(db, offer_id)?;
    let offices = scope_offices(db, scope.as_ref().map(|row| row.0.as_str()))?;
    let booked_id = commands::run_refusable_at_offices(
        db,
        ACCEPT_WAITLIST_OFFER,
        request,
        Permission::ScheduleBook,
        &offices,
        scope.as_ref().map(|row| row.1.as_str()),
        |db, command_id| {
            let offer = load_offer(db, offer_id)?.ok_or(WaitlistPolicyError::UnknownOffer)?;
            let already_filled: bool = db.conn().query_row(
                "SELECT EXISTS ( \
                     SELECT 1 FROM waitlist_offer \
                     WHERE source_appointment_id = ?1 AND status = 'accepted')",
                [&offer.source_appointment_id],
                |row| row.get(0),
            )?;
            if already_filled {
                return Err(WaitlistPolicyError::SlotAlreadyFilled);
            }
            let offer_state = WaitlistOfferState::parse(&offer.status)
                .ok_or(WaitlistPolicyError::OfferNotOffered)?;
            let next_offer_state =
                waitlist_offer_transition(offer_state, WaitlistOfferEvent::Accept)?;
            let entry = load_entry(db, &offer.waitlist_entry_id)?
                .ok_or(WaitlistPolicyError::UnknownWaitlistEntry)?;
            let entry_state = WaitlistEntryState::parse(&entry.status)
                .ok_or(WaitlistPolicyError::EntryNoLongerWaiting)?;
            let next_entry_state = waitlist_entry_transition(entry_state, WaitlistEntryEvent::Book)
                .map_err(|_| WaitlistPolicyError::EntryNoLongerWaiting)?;
            let start_dt = parse_local_datetime(&offer.starts_local)
                .ok_or(WaitlistPolicyError::UnknownOffer)?;
            let offer_end_dt =
                parse_local_datetime(&offer.ends_local).ok_or(WaitlistPolicyError::UnknownOffer)?;
            let desired_end = start_dt + Duration::minutes(entry.needed_minutes);
            let booked_end = if desired_end <= offer_end_dt {
                desired_end
            } else {
                offer_end_dt
            };
            let ends_local = local_datetime_text(booked_end);
            let provider_id = entry
                .provider_id
                .as_deref()
                .or(offer.provider_id.as_deref());
            let appointment_id = schedule::book_from_waitlist(
                db,
                request,
                &offer.office_id,
                &entry.patient_id,
                offer.operatory_id.as_deref(),
                provider_id,
                entry.appointment_type_id.as_deref(),
                &offer.starts_local,
                &ends_local,
                command_id.id(),
            )?;
            let now = instant_text(db.now_utc());
            db.conn().execute(
                "UPDATE waitlist_offer \
                 SET status = ?1, responded_at = ?2, booked_appointment_id = ?3 \
                 WHERE id = ?4",
                params![next_offer_state.as_str(), now, appointment_id, offer.id],
            )?;
            db.conn().execute(
                "UPDATE waitlist_offer \
                 SET status = 'superseded' \
                 WHERE source_appointment_id = ?1 AND id <> ?2 \
                   AND status IN ('offered', 'queued')",
                params![offer.source_appointment_id, offer.id],
            )?;
            db.conn().execute(
                "UPDATE waitlist_entry \
                 SET status = ?1, booked_appointment_id = ?2 \
                 WHERE id = ?3",
                params![next_entry_state.as_str(), appointment_id, entry.id],
            )?;
            let other_sources =
                other_open_offer_sources_for_entry(db, &entry.id, &offer.source_appointment_id)?;
            db.conn().execute(
                "UPDATE waitlist_offer \
                 SET status = 'superseded' \
                 WHERE waitlist_entry_id = ?1 AND source_appointment_id <> ?2 \
                   AND status IN ('offered', 'queued')",
                params![entry.id, offer.source_appointment_id],
            )?;
            for source_id in other_sources {
                promote_next_queued_offer(db, &source_id, command_id.id())?;
            }
            commands::audit_success(
                db,
                request,
                ACCEPT_WAITLIST_OFFER,
                WAITLIST_OFFER_TABLE,
                &offer.id,
                Some(&entry.patient_id),
                command_id.id(),
            )?;
            Ok::<String, WaitlistPolicyError>(appointment_id)
        },
    )?;
    let offer = load_offer(db, offer_id)?.ok_or(WaitlistPolicyError::UnknownOffer)?;
    Ok(AcceptedWaitlistOffer {
        offer_id: offer.id,
        waitlist_entry_id: offer.waitlist_entry_id,
        appointment_id: booked_id,
    })
}

pub fn decline_waitlist_offer(
    db: &Db,
    request: &CommandRequest,
    offer_id: &str,
) -> Result<DeclinedWaitlistOffer, CommandError> {
    let scope = waitlist_offer_scope(db, offer_id)?;
    let offices = scope_offices(db, scope.as_ref().map(|row| row.0.as_str()))?;
    let next_text = commands::run_refusable_at_offices(
        db,
        DECLINE_WAITLIST_OFFER,
        request,
        Permission::ScheduleBook,
        &offices,
        scope.as_ref().map(|row| row.1.as_str()),
        |db, command_id| {
            let offer = load_offer(db, offer_id)?.ok_or(WaitlistPolicyError::UnknownOffer)?;
            let offer_state = WaitlistOfferState::parse(&offer.status)
                .ok_or(WaitlistPolicyError::OfferNotOffered)?;
            let next_offer_state =
                waitlist_offer_transition(offer_state, WaitlistOfferEvent::Decline)?;
            let entry = load_entry(db, &offer.waitlist_entry_id)?
                .ok_or(WaitlistPolicyError::UnknownWaitlistEntry)?;
            let now = instant_text(db.now_utc());
            db.conn().execute(
                "UPDATE waitlist_offer \
                 SET status = ?1, responded_at = ?2 \
                 WHERE id = ?3",
                params![next_offer_state.as_str(), now, offer.id],
            )?;
            let next_offer_id =
                promote_next_queued_offer(db, &offer.source_appointment_id, command_id.id())?;
            commands::audit_success(
                db,
                request,
                DECLINE_WAITLIST_OFFER,
                WAITLIST_OFFER_TABLE,
                &offer.id,
                Some(&entry.patient_id),
                command_id.id(),
            )?;
            Ok::<String, WaitlistPolicyError>(next_offer_id.unwrap_or_default())
        },
    )?;
    Ok(DeclinedWaitlistOffer {
        offer_id: offer_id.to_string(),
        next_offer_id: if next_text.is_empty() {
            None
        } else {
            Some(next_text)
        },
    })
}

pub fn waive_late_cancel_fee(
    db: &Db,
    request: &CommandRequest,
    fee_id: &str,
    reason: &str,
) -> Result<LateCancelFeeView, CommandError> {
    let patient_id: Option<String> = db
        .conn()
        .query_row(
            "SELECT patient_id FROM late_cancel_fee WHERE id = ?1",
            [fee_id],
            |row| row.get(0),
        )
        .optional()?;
    commands::run_refusable(
        db,
        WAIVE_LATE_CANCEL_FEE,
        request,
        Access {
            permission: Permission::MoneyClosePeriod,
            office_id: None,
        },
        patient_id.as_deref(),
        |db, command_id| {
            let trimmed = reason.trim();
            if trimmed.is_empty() {
                return Err(WaitlistPolicyError::BlankWaiveReason);
            }
            let fee = load_late_cancel_fee(db, fee_id)?
                .ok_or(WaitlistPolicyError::UnknownLateCancelFee)?;
            if fee.waived_at.is_some() {
                return Err(WaitlistPolicyError::FeeAlreadyWaived);
            }
            let chart_id = office_chart_of_patient(db, &fee.patient_id)?
                .ok_or(WaitlistPolicyError::UnknownPatient)?;
            let responsible_person_id = open_responsible_person(db, &fee.patient_id)?
                .ok_or(WaitlistPolicyError::UnknownPatient)?;
            let practice_id = office_practice_id(db, &fee.office_id)?;
            let occurred_on = local_time::local_today(db, &fee.office_id)?;
            let fee_income_account = account_id_for_role(db, &practice_id, FEE_INCOME)?;
            let receivable_account = account_id_for_role(db, &practice_id, ACCOUNTS_RECEIVABLE)?;
            let lines = [
                NewLine {
                    chart_id: Some(&chart_id),
                    ..NewLine::debit(&fee_income_account, &fee.office_id, fee.amount_cents)
                },
                NewLine {
                    chart_id: Some(&chart_id),
                    responsible_person_id: Some(&responsible_person_id),
                    ..NewLine::credit(&receivable_account, &fee.office_id, fee.amount_cents)
                },
            ];
            let waive_entry_id = journal::post_entry(
                db,
                &NewEntry {
                    practice_id: &practice_id,
                    occurred_on,
                    command_id: command_id.id(),
                    lines: &lines,
                },
            )?;
            let now = instant_text(db.now_utc());
            db.conn().execute(
                "UPDATE late_cancel_fee \
                 SET waived_at = ?1, waived_by = ?2, waive_reason = ?3, \
                     waive_journal_entry_id = ?4 \
                 WHERE id = ?5",
                params![now, request.user_id, trimmed, waive_entry_id, fee.id],
            )?;
            commands::audit_success(
                db,
                request,
                WAIVE_LATE_CANCEL_FEE,
                LATE_CANCEL_FEE_TABLE,
                &fee.id,
                Some(&fee.patient_id),
                command_id.id(),
            )?;
            Ok::<String, WaitlistPolicyError>(waive_entry_id)
        },
    )?;
    load_late_cancel_fee(db, fee_id)?
        .ok_or_else(|| CommandError::from(WaitlistPolicyError::UnknownLateCancelFee))
}

pub fn collect_appointment_deposit(
    db: &Db,
    request: &CommandRequest,
    appointment_id: &str,
    amount_cents: i64,
    method: Tender,
    source: Option<&str>,
) -> Result<AppointmentDepositSummary, CommandError> {
    let scope = appointment_scope(db, appointment_id)?;
    let offices = scope_offices(db, scope.as_ref().map(|row| row.0.as_str()))?;
    commands::run_refusable_at_offices(
        db,
        COLLECT_APPOINTMENT_DEPOSIT,
        request,
        Permission::MoneyReceive,
        &offices,
        scope.as_ref().map(|row| row.1.as_str()),
        |db, command_id| {
            if !appointment_exists(db, appointment_id)? {
                return Err(WaitlistPolicyError::UnknownAppointment);
            }
            let deposit = load_deposit_by_appointment(db, appointment_id)?
                .ok_or(WaitlistPolicyError::NoDepositRequired)?;
            let deposit_state = AppointmentDepositState::parse(&deposit.status)
                .ok_or(WaitlistPolicyError::DepositAlreadyCollected)?;
            let next_state = deposit_transition(deposit_state, AppointmentDepositEvent::Collect)?;
            if amount_cents < deposit.required_cents {
                return Err(WaitlistPolicyError::DepositAmountTooLow {
                    required_cents: deposit.required_cents,
                });
            }
            let receipt_id = receipts::post_unallocated_deposit_receipt(
                db,
                request,
                &deposit.office_id,
                &deposit.patient_id,
                amount_cents,
                method,
                source,
                command_id.id(),
            )?;
            let now = instant_text(db.now_utc());
            db.conn().execute(
                "UPDATE appointment_deposit \
                 SET status = ?1, collected_cents = ?2, receipt_id = ?3, collected_at = ?4 \
                 WHERE id = ?5",
                params![
                    next_state.as_str(),
                    amount_cents,
                    receipt_id,
                    now,
                    deposit.id
                ],
            )?;
            schedule::confirm_after_deposit(db, request, appointment_id, command_id.id())?;
            write_deposit_confirmation_outbox(
                db,
                command_id.id(),
                &deposit.patient_id,
                appointment_id,
                &deposit.policy_notice,
                amount_cents,
            )?;
            commands::audit_success(
                db,
                request,
                COLLECT_APPOINTMENT_DEPOSIT,
                APPOINTMENT_DEPOSIT_TABLE,
                &deposit.id,
                Some(&deposit.patient_id),
                command_id.id(),
            )?;
            Ok::<String, WaitlistPolicyError>(receipt_id)
        },
    )?;
    deposit_for_appointment(db, appointment_id)?
        .ok_or_else(|| CommandError::from(WaitlistPolicyError::NoDepositRequired))
}

pub fn apply_appointment_deposit(
    db: &Db,
    request: &CommandRequest,
    appointment_id: &str,
) -> Result<i64, CommandError> {
    let scope = appointment_scope(db, appointment_id)?;
    let offices = scope_offices(db, scope.as_ref().map(|row| row.0.as_str()))?;
    let applied_text = commands::run_refusable_at_offices(
        db,
        APPLY_APPOINTMENT_DEPOSIT,
        request,
        Permission::MoneyReceive,
        &offices,
        scope.as_ref().map(|row| row.1.as_str()),
        |db, command_id| {
            if !appointment_exists(db, appointment_id)? {
                return Err(WaitlistPolicyError::UnknownAppointment);
            }
            let deposit = load_deposit_by_appointment(db, appointment_id)?
                .ok_or(WaitlistPolicyError::NoDepositRequired)?;
            let deposit_state = AppointmentDepositState::parse(&deposit.status)
                .ok_or(WaitlistPolicyError::DepositNotHeld)?;
            let next_state = deposit_transition(deposit_state, AppointmentDepositEvent::Apply)?;
            let receipt_id = deposit
                .receipt_id
                .as_deref()
                .ok_or(WaitlistPolicyError::DepositNotHeld)?;
            let applied = receipts::apply_deposit_receipt_credit(
                db,
                request,
                &deposit.patient_id,
                receipt_id,
                command_id.id(),
            )?;
            if applied == 0 {
                return Err(WaitlistPolicyError::NothingToApply);
            }
            let now = instant_text(db.now_utc());
            db.conn().execute(
                "UPDATE appointment_deposit SET status = ?1, applied_at = ?2 WHERE id = ?3",
                params![next_state.as_str(), now, deposit.id],
            )?;
            commands::audit_success(
                db,
                request,
                APPLY_APPOINTMENT_DEPOSIT,
                APPOINTMENT_DEPOSIT_TABLE,
                &deposit.id,
                Some(&deposit.patient_id),
                command_id.id(),
            )?;
            Ok::<String, WaitlistPolicyError>(applied.to_string())
        },
    )?;
    applied_text
        .parse()
        .map_err(|_| CommandError::Database(rusqlite::Error::InvalidQuery))
}

pub(crate) fn maybe_require_deposit(
    db: &Db,
    appointment_id: &str,
    patient_id: &str,
    office_id: &str,
    starts_local: &str,
    ends_local: &str,
    command_id: &str,
) -> Result<(), BookingError> {
    let policies = match read_practice_policies_raw(db) {
        Ok(value) => value,
        Err(WaitlistPolicyError::Database(inner)) => return Err(BookingError::Database(inner)),
        Err(_) => return Ok(()),
    };
    if policies.long_visit_deposit_cents <= 0 {
        return Ok(());
    }
    let Some(start_dt) = parse_local_datetime(starts_local) else {
        return Ok(());
    };
    let Some(end_dt) = parse_local_datetime(ends_local) else {
        return Ok(());
    };
    let duration_minutes = (end_dt - start_dt).num_minutes();
    if duration_minutes <= policies.long_visit_threshold_minutes {
        return Ok(());
    }
    let id = new_ulid(db)?;
    let policy_notice = format_deposit_policy_notice(
        policies.long_visit_deposit_cents,
        policies.long_visit_threshold_minutes,
    );
    db.conn().execute(
        "INSERT INTO appointment_deposit \
         (id, appointment_id, patient_id, office_id, required_cents, collected_cents, \
          status, policy_notice, command_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, 0, 'pending_deposit', ?6, ?7)",
        params![
            id,
            appointment_id,
            patient_id,
            office_id,
            policies.long_visit_deposit_cents,
            policy_notice,
            command_id,
        ],
    )?;
    Ok(())
}

pub(crate) fn pending_deposit_cents(
    db: &Db,
    appointment_id: &str,
) -> rusqlite::Result<Option<i64>> {
    db.conn()
        .query_row(
            "SELECT required_cents FROM appointment_deposit \
             WHERE appointment_id = ?1 AND status = 'pending_deposit'",
            [appointment_id],
            |row| row.get(0),
        )
        .optional()
}

pub(crate) fn mark_deposit_applied_for_receipt(db: &Db, receipt_id: &str) -> rusqlite::Result<()> {
    let now = instant_text(db.now_utc());
    db.conn().execute(
        "UPDATE appointment_deposit \
         SET status = 'applied', applied_at = ?1 \
         WHERE receipt_id = ?2 AND status = 'held'",
        params![now, receipt_id],
    )?;
    Ok(())
}

pub(crate) fn mark_deposit_refunded_for_receipt(db: &Db, receipt_id: &str) -> rusqlite::Result<()> {
    db.conn().execute(
        "UPDATE appointment_deposit \
         SET status = 'refunded', applied_at = NULL \
         WHERE receipt_id = ?1 AND status IN ('held', 'applied')",
        [receipt_id],
    )?;
    Ok(())
}

pub(crate) fn deposit_for_appointment(
    db: &Db,
    appointment_id: &str,
) -> rusqlite::Result<Option<AppointmentDepositSummary>> {
    db.conn()
        .query_row(
            "SELECT id, appointment_id, status, required_cents, collected_cents, \
                    receipt_id, policy_notice, collected_at, applied_at \
             FROM appointment_deposit WHERE appointment_id = ?1",
            [appointment_id],
            |row| {
                let status: String = row.get(2)?;
                let policy_notice: String = row.get(6)?;
                let parsed = AppointmentDepositState::parse(&status);
                let allowed_actions = parsed
                    .map(|state| {
                        deposit_allowed_actions(state)
                            .iter()
                            .map(|action| (*action).to_string())
                            .collect()
                    })
                    .unwrap_or_default();
                let held = matches!(
                    parsed,
                    Some(AppointmentDepositState::Held | AppointmentDepositState::Applied)
                );
                let confirmation_text =
                    held.then(|| format!("Appointment held. Policy: {policy_notice}"));
                Ok(AppointmentDepositSummary {
                    id: row.get(0)?,
                    appointment_id: row.get(1)?,
                    status,
                    allowed_actions,
                    held,
                    required_cents: row.get(3)?,
                    collected_cents: row.get(4)?,
                    receipt_id: row.get(5)?,
                    policy_notice,
                    confirmation_text,
                    collected_at: row.get(7)?,
                    applied_at: row.get(8)?,
                })
            },
        )
        .optional()
}

pub(crate) fn on_appointment_cancelled(
    db: &Db,
    request: &CommandRequest,
    slot: &CancelledSlot,
    reason: Option<CancelReason>,
    command_id: &str,
) -> Result<(), BookingError> {
    create_waitlist_offers_for_cancel(db, slot, command_id)?;
    maybe_post_late_cancel_fee(db, request, slot, reason, command_id)?;
    Ok(())
}

pub(crate) fn on_cancel_undone(db: &Db, appointment_id: &str) -> rusqlite::Result<()> {
    db.conn().execute(
        "UPDATE waitlist_offer \
         SET status = 'superseded' \
         WHERE source_appointment_id = ?1 AND status IN ('offered', 'queued')",
        [appointment_id],
    )?;
    Ok(())
}

pub(crate) fn cancel_policy_outcome(
    db: &Db,
    appointment_id: &str,
) -> rusqlite::Result<CancelPolicyOutcome> {
    let fee: Option<(String, i64)> = db
        .conn()
        .query_row(
            "SELECT id, amount_cents FROM late_cancel_fee WHERE appointment_id = ?1",
            [appointment_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let offers: i64 = db.conn().query_row(
        "SELECT COUNT(*) FROM waitlist_offer \
         WHERE source_appointment_id = ?1 AND status IN ('offered', 'queued')",
        [appointment_id],
        |row| row.get(0),
    )?;
    Ok(CancelPolicyOutcome {
        late_cancel_fee_id: fee.as_ref().map(|row| row.0.clone()),
        late_cancel_fee_cents: fee.as_ref().map(|row| row.1),
        waitlist_offers_created: offers,
    })
}

fn create_waitlist_offers_for_cancel(
    db: &Db,
    slot: &CancelledSlot,
    command_id: &str,
) -> rusqlite::Result<()> {
    let now_utc = db.now_utc();
    if slot.starts_at_utc <= now_utc {
        return Ok(());
    }
    let Some(start_dt) = parse_local_datetime(&slot.starts_local) else {
        return Ok(());
    };
    let Some(end_dt) = parse_local_datetime(&slot.ends_local) else {
        return Ok(());
    };
    let slot_minutes = (end_dt - start_dt).num_minutes();
    if slot_minutes <= 0 {
        return Ok(());
    }
    let already_exists: bool = db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM waitlist_offer WHERE source_appointment_id = ?1)",
        [&slot.appointment_id],
        |row| row.get(0),
    )?;
    if already_exists {
        return Ok(());
    }
    let mut statement = db.conn().prepare(
        "SELECT e.id, e.patient_id, e.provider_id, e.needed_minutes \
         FROM waitlist_entry e \
         JOIN patient p ON p.id = e.patient_id \
         JOIN person per ON per.id = p.person_id \
         WHERE e.office_id = ?1 AND e.status = 'waiting' \
           AND e.needed_minutes <= ?2 AND e.patient_id <> ?3 \
           AND per.deceased_on IS NULL \
         ORDER BY CASE e.priority WHEN 'urgent' THEN 0 ELSE 1 END ASC, e.position ASC, e.id ASC",
    )?;
    let candidates: Vec<(String, String, Option<String>, i64)> = statement
        .query_map(
            params![slot.office_id, slot_minutes, slot.patient_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let now_text = instant_text(now_utc);
    let mut order: i64 = 0;
    for (entry_id, patient_id, entry_provider, needed_minutes) in candidates {
        if let Some(required_provider) = entry_provider.as_deref()
            && !slot.provider_ids.iter().any(|id| id == required_provider)
        {
            continue;
        }
        let candidate_end_utc = slot.starts_at_utc + Duration::minutes(needed_minutes);
        let overlap: bool = db.conn().query_row(
            "SELECT EXISTS ( \
                 SELECT 1 FROM resource_reservation \
                 WHERE patient_id = ?1 AND released_at IS NULL \
                   AND starts_at < ?2 AND ?3 < ends_at)",
            params![
                patient_id,
                SqlInstant(candidate_end_utc),
                SqlInstant(slot.starts_at_utc),
            ],
            |row| row.get(0),
        )?;
        if overlap {
            continue;
        }
        order += 1;
        let offer_id = new_ulid(db)?;
        let status = if order == 1 { "offered" } else { "queued" };
        let offered_at = if order == 1 {
            Some(now_text.as_str())
        } else {
            None
        };
        let offer_provider = entry_provider
            .as_deref()
            .or(slot.primary_provider_id.as_deref());
        db.conn().execute(
            "INSERT INTO waitlist_offer \
             (id, waitlist_entry_id, source_appointment_id, office_id, starts_local, ends_local, \
              operatory_id, provider_id, offer_order, status, offered_at, command_id) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                offer_id,
                entry_id,
                slot.appointment_id,
                slot.office_id,
                slot.starts_local,
                slot.ends_local,
                slot.operatory_id,
                offer_provider,
                order,
                status,
                offered_at,
                command_id,
            ],
        )?;
        if order == 1 {
            write_waitlist_offer_outbox(
                db,
                command_id,
                &offer_id,
                &patient_id,
                &slot.starts_local,
                order,
            )?;
        }
    }
    Ok(())
}

fn maybe_post_late_cancel_fee(
    db: &Db,
    _request: &CommandRequest,
    slot: &CancelledSlot,
    reason: Option<CancelReason>,
    command_id: &str,
) -> Result<(), BookingError> {
    if reason.is_some_and(CancelReason::is_office_initiated) {
        return Ok(());
    }
    let policies = match read_practice_policies_raw(db) {
        Ok(value) => value,
        Err(WaitlistPolicyError::Database(inner)) => return Err(BookingError::Database(inner)),
        Err(_) => return Ok(()),
    };
    if policies.late_cancel_fee_cents <= 0 || policies.late_cancel_hours <= 0 {
        return Ok(());
    }
    let already_charged: bool = db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM late_cancel_fee WHERE appointment_id = ?1)",
        [&slot.appointment_id],
        |row| row.get(0),
    )?;
    if already_charged {
        return Ok(());
    }
    let now_utc = db.now_utc();
    let until = slot.starts_at_utc - now_utc;
    if until <= Duration::zero() || until > Duration::hours(policies.late_cancel_hours) {
        return Ok(());
    }
    let Some(responsible_person_id) = open_responsible_person(db, &slot.patient_id)? else {
        return Ok(());
    };
    let practice_id = office_practice_id(db, &slot.office_id)?;
    let occurred_on = local_time::local_today(db, &slot.office_id)?;
    let receivable_account = match account_id_for_role(db, &practice_id, ACCOUNTS_RECEIVABLE) {
        Ok(id) => id,
        Err(WaitlistPolicyError::Database(inner)) => return Err(BookingError::Database(inner)),
        Err(_) => return Ok(()),
    };
    let fee_income_account = match account_id_for_role(db, &practice_id, FEE_INCOME) {
        Ok(id) => id,
        Err(WaitlistPolicyError::Database(inner)) => return Err(BookingError::Database(inner)),
        Err(_) => return Ok(()),
    };
    let lines = [
        NewLine {
            chart_id: Some(&slot.chart_id),
            responsible_person_id: Some(&responsible_person_id),
            ..NewLine::debit(
                &receivable_account,
                &slot.office_id,
                policies.late_cancel_fee_cents,
            )
        },
        NewLine {
            chart_id: Some(&slot.chart_id),
            ..NewLine::credit(
                &fee_income_account,
                &slot.office_id,
                policies.late_cancel_fee_cents,
            )
        },
    ];
    let entry_id = match journal::post_entry(
        db,
        &NewEntry {
            practice_id: &practice_id,
            occurred_on,
            command_id,
            lines: &lines,
        },
    ) {
        Ok(id) => id,
        Err(JournalError::Database(inner)) => return Err(BookingError::Database(inner)),
        Err(_) => return Ok(()),
    };
    let hours_left = (until.num_minutes() + 59) / 60;
    let note = match reason {
        Some(reason) => format!(
            "Late cancellation ({hours_left}h notice; policy {}h; {})",
            policies.late_cancel_hours,
            cancel_reason_text(reason),
        ),
        None => format!(
            "Late cancellation ({hours_left}h notice; policy {}h)",
            policies.late_cancel_hours,
        ),
    };
    let fee_id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO late_cancel_fee \
         (id, appointment_id, patient_id, office_id, journal_entry_id, \
          amount_cents, code, note, command_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            fee_id,
            slot.appointment_id,
            slot.patient_id,
            slot.office_id,
            entry_id,
            policies.late_cancel_fee_cents,
            policies.late_cancel_fee_code,
            note,
            command_id,
        ],
    )?;
    Ok(())
}

fn cancel_reason_text(reason: CancelReason) -> &'static str {
    match reason {
        CancelReason::ScheduleConflict => "schedule conflict",
        CancelReason::Illness => "illness",
        CancelReason::Cost => "cost",
        CancelReason::OfficeCancelled => "office cancelled",
        CancelReason::Other => "other",
    }
}

fn promote_next_queued_offer(
    db: &Db,
    source_appointment_id: &str,
    command_id: &str,
) -> rusqlite::Result<Option<String>> {
    let has_active_or_accepted: bool = db.conn().query_row(
        "SELECT EXISTS ( \
             SELECT 1 FROM waitlist_offer \
             WHERE source_appointment_id = ?1 AND status IN ('offered', 'accepted'))",
        [source_appointment_id],
        |row| row.get(0),
    )?;
    if has_active_or_accepted {
        return Ok(None);
    }
    let next: Option<(String, String, String, i64)> = db
        .conn()
        .query_row(
            "SELECT o.id, e.patient_id, o.starts_local, o.offer_order \
             FROM waitlist_offer o \
             JOIN waitlist_entry e ON e.id = o.waitlist_entry_id \
             JOIN patient p ON p.id = e.patient_id \
             JOIN person per ON per.id = p.person_id \
             WHERE o.source_appointment_id = ?1 AND o.status = 'queued' \
               AND e.status = 'waiting' \
               AND per.deceased_on IS NULL \
             ORDER BY o.offer_order ASC LIMIT 1",
            [source_appointment_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()?;
    let Some((offer_id, patient_id, starts_local, order)) = next else {
        return Ok(None);
    };
    let now = instant_text(db.now_utc());
    db.conn().execute(
        "UPDATE waitlist_offer SET status = 'offered', offered_at = ?1 WHERE id = ?2",
        params![now, offer_id],
    )?;
    write_waitlist_offer_outbox(db, command_id, &offer_id, &patient_id, &starts_local, order)?;
    Ok(Some(offer_id))
}

fn write_waitlist_offer_outbox(
    db: &Db,
    command_id: &str,
    offer_id: &str,
    patient_id: &str,
    starts_local: &str,
    offer_order: i64,
) -> rusqlite::Result<()> {
    let Some(destination) = consented_outbox_destination(db, patient_id)? else {
        return Ok(());
    };
    let outbox_id = new_ulid(db)?;
    let now = instant_text(db.now_utc());
    db.conn().execute(
        "INSERT INTO outbox_message \
         (id, command_id, destination, kind, payload, created_at) \
         VALUES (?1, ?2, ?3, ?4, \
                 json_object('offer_id', ?5, 'patient_id', ?6, 'starts_local', ?7, 'offer_order', ?8), \
                 ?9)",
        params![
            outbox_id,
            command_id,
            destination,
            WAITLIST_OFFER_OUTBOX_KIND,
            offer_id,
            patient_id,
            starts_local,
            offer_order,
            now,
        ],
    )?;
    Ok(())
}

fn write_deposit_confirmation_outbox(
    db: &Db,
    command_id: &str,
    patient_id: &str,
    appointment_id: &str,
    policy_notice: &str,
    collected_cents: i64,
) -> rusqlite::Result<()> {
    let Some(destination) = consented_outbox_destination(db, patient_id)? else {
        return Ok(());
    };
    let outbox_id = new_ulid(db)?;
    let confirmation = format!("Appointment held. Policy: {policy_notice}");
    let now = instant_text(db.now_utc());
    db.conn().execute(
        "INSERT INTO outbox_message \
         (id, command_id, destination, kind, payload, created_at) \
         VALUES (?1, ?2, ?3, ?4, \
                 json_object('appointment_id', ?5, 'patient_id', ?6, 'collected_cents', ?7, \
                             'policy_notice', ?8, 'confirmation', ?9), \
                 ?10)",
        params![
            outbox_id,
            command_id,
            destination,
            APPOINTMENT_CONFIRMATION_OUTBOX_KIND,
            appointment_id,
            patient_id,
            collected_cents,
            policy_notice,
            confirmation,
            now,
        ],
    )?;
    Ok(())
}

struct PatientOutboxContact {
    person_id: String,
    deceased_on: Option<String>,
    mobile_phone: Option<String>,
    email: Option<String>,
}

fn consented_outbox_destination(db: &Db, patient_id: &str) -> rusqlite::Result<Option<String>> {
    let found = db
        .conn()
        .query_row(
            "SELECT person.id, person.deceased_on, \
                    NULLIF(trim(person.mobile_phone), ''), NULLIF(trim(person.email), '') \
             FROM patient JOIN person ON person.id = patient.person_id \
             WHERE patient.id = ?1",
            [patient_id],
            |row| {
                Ok(PatientOutboxContact {
                    person_id: row.get(0)?,
                    deceased_on: row.get(1)?,
                    mobile_phone: row.get(2)?,
                    email: row.get(3)?,
                })
            },
        )
        .optional()?;
    let Some(contact) = found else {
        return Ok(None);
    };
    if contact.deceased_on.is_some() {
        return Ok(None);
    }
    let has_contact = contact.mobile_phone.is_some() || contact.email.is_some();
    if let Some(phone) = contact.mobile_phone
        && messaging::check_message_allowed(
            db,
            &contact.person_id,
            MessagingChannel::Sms,
            MessagingPurpose::AppointmentReminders,
        )
        .is_ok()
    {
        return Ok(Some(phone));
    }
    if let Some(addr) = contact.email
        && messaging::check_message_allowed(
            db,
            &contact.person_id,
            MessagingChannel::Email,
            MessagingPurpose::AppointmentReminders,
        )
        .is_ok()
    {
        return Ok(Some(addr));
    }
    if !has_contact
        && (messaging::check_message_allowed(
            db,
            &contact.person_id,
            MessagingChannel::Sms,
            MessagingPurpose::AppointmentReminders,
        )
        .is_ok()
            || messaging::check_message_allowed(
                db,
                &contact.person_id,
                MessagingChannel::Email,
                MessagingPurpose::AppointmentReminders,
            )
            .is_ok())
    {
        return Ok(Some(DEFAULT_WAITLIST_DESTINATION.to_string()));
    }
    Ok(None)
}

fn format_deposit_policy_notice(deposit_cents: i64, threshold_minutes: i64) -> String {
    let deposit_text = format_dollars(deposit_cents);
    let threshold_text = if threshold_minutes % 60 == 0 {
        let hours = threshold_minutes / 60;
        if hours == 1 {
            "1 hour".to_string()
        } else {
            format!("{hours} hours")
        }
    } else {
        format!("{threshold_minutes} minutes")
    };
    format!(
        "A {deposit_text} deposit is required to hold appointments longer than {threshold_text} \
         and is applied to your balance at the visit."
    )
}

pub(crate) fn format_dollars(cents: i64) -> String {
    let whole = cents / 100;
    let rem = (cents % 100).abs();
    format!("${whole}.{rem:02}")
}

fn read_waitlist_entries(db: &Db, office_id: &str) -> rusqlite::Result<Vec<WaitlistEntryView>> {
    let mut statement = db.conn().prepare(
        "SELECT e.id, e.position, e.office_id, e.patient_id, \
                person.first_name || ' ' || person.last_name, \
                e.chart_id, e.provider_id, prov.name, \
                e.appointment_type_id, atype.name, e.needed_minutes, \
                e.priority, e.notes, e.status, e.added_at, e.booked_appointment_id \
         FROM waitlist_entry e \
         JOIN patient ON patient.id = e.patient_id \
         JOIN person ON person.id = patient.person_id \
         LEFT JOIN provider prov ON prov.id = e.provider_id \
         LEFT JOIN appointment_type atype ON atype.id = e.appointment_type_id \
         WHERE e.office_id = ?1 AND e.status = 'waiting' \
         ORDER BY CASE e.priority WHEN 'urgent' THEN 0 ELSE 1 END ASC, e.position ASC, e.id ASC",
    )?;
    statement
        .query_map([office_id], |row| {
            let priority_text: String = row.get(11)?;
            let priority =
                WaitlistPriority::parse(&priority_text).unwrap_or(WaitlistPriority::Normal);
            Ok(WaitlistEntryView {
                id: row.get(0)?,
                position: row.get(1)?,
                office_id: row.get(2)?,
                patient_id: row.get(3)?,
                patient_name: row.get(4)?,
                chart_id: row.get(5)?,
                provider_id: row.get(6)?,
                provider_name: row.get(7)?,
                appointment_type_id: row.get(8)?,
                appointment_type_name: row.get(9)?,
                needed_minutes: row.get(10)?,
                priority,
                notes: row.get(12)?,
                status: row.get(13)?,
                added_at: row.get(14)?,
                booked_appointment_id: row.get(15)?,
            })
        })?
        .collect()
}

fn read_waitlist_offers(db: &Db, office_id: &str) -> rusqlite::Result<Vec<WaitlistOfferView>> {
    let mut statement = db.conn().prepare(
        "SELECT o.id, o.waitlist_entry_id, o.source_appointment_id, o.office_id, \
                e.patient_id, person.first_name || ' ' || person.last_name, \
                o.starts_local, o.ends_local, o.operatory_id, op.name, \
                o.provider_id, prov.name, \
                o.offer_order, o.status, o.offered_at, o.responded_at, o.booked_appointment_id \
         FROM waitlist_offer o \
         JOIN waitlist_entry e ON e.id = o.waitlist_entry_id \
         JOIN patient ON patient.id = e.patient_id \
         JOIN person ON person.id = patient.person_id \
         LEFT JOIN operatory op ON op.id = o.operatory_id \
         LEFT JOIN provider prov ON prov.id = o.provider_id \
         WHERE o.office_id = ?1 \
         ORDER BY o.starts_local ASC, o.source_appointment_id ASC, o.offer_order ASC",
    )?;
    statement
        .query_map([office_id], |row| {
            let status: String = row.get(13)?;
            let allowed_actions = WaitlistOfferState::parse(&status)
                .map(|state| {
                    waitlist_offer_allowed_actions(state)
                        .iter()
                        .map(|action| (*action).to_string())
                        .collect()
                })
                .unwrap_or_default();
            Ok(WaitlistOfferView {
                id: row.get(0)?,
                waitlist_entry_id: row.get(1)?,
                source_appointment_id: row.get(2)?,
                office_id: row.get(3)?,
                patient_id: row.get(4)?,
                patient_name: row.get(5)?,
                starts_local: row.get(6)?,
                ends_local: row.get(7)?,
                operatory_id: row.get(8)?,
                operatory_name: row.get(9)?,
                provider_id: row.get(10)?,
                provider_name: row.get(11)?,
                offer_order: row.get(12)?,
                status,
                allowed_actions,
                offered_at: row.get(14)?,
                responded_at: row.get(15)?,
                booked_appointment_id: row.get(16)?,
            })
        })?
        .collect()
}

struct StoredOffer {
    id: String,
    waitlist_entry_id: String,
    source_appointment_id: String,
    office_id: String,
    starts_local: String,
    ends_local: String,
    operatory_id: Option<String>,
    provider_id: Option<String>,
    status: String,
}

struct StoredEntry {
    id: String,
    patient_id: String,
    provider_id: Option<String>,
    appointment_type_id: Option<String>,
    needed_minutes: i64,
    status: String,
}

struct StoredDeposit {
    id: String,
    patient_id: String,
    office_id: String,
    required_cents: i64,
    receipt_id: Option<String>,
    status: String,
    policy_notice: String,
}

fn load_offer(db: &Db, offer_id: &str) -> rusqlite::Result<Option<StoredOffer>> {
    db.conn()
        .query_row(
            "SELECT id, waitlist_entry_id, source_appointment_id, office_id, \
                    starts_local, ends_local, operatory_id, provider_id, status \
             FROM waitlist_offer WHERE id = ?1",
            [offer_id],
            |row| {
                Ok(StoredOffer {
                    id: row.get(0)?,
                    waitlist_entry_id: row.get(1)?,
                    source_appointment_id: row.get(2)?,
                    office_id: row.get(3)?,
                    starts_local: row.get(4)?,
                    ends_local: row.get(5)?,
                    operatory_id: row.get(6)?,
                    provider_id: row.get(7)?,
                    status: row.get(8)?,
                })
            },
        )
        .optional()
}

fn load_entry(db: &Db, entry_id: &str) -> rusqlite::Result<Option<StoredEntry>> {
    db.conn()
        .query_row(
            "SELECT id, patient_id, provider_id, appointment_type_id, needed_minutes, status \
             FROM waitlist_entry WHERE id = ?1",
            [entry_id],
            |row| {
                Ok(StoredEntry {
                    id: row.get(0)?,
                    patient_id: row.get(1)?,
                    provider_id: row.get(2)?,
                    appointment_type_id: row.get(3)?,
                    needed_minutes: row.get(4)?,
                    status: row.get(5)?,
                })
            },
        )
        .optional()
}

fn load_late_cancel_fee(db: &Db, fee_id: &str) -> rusqlite::Result<Option<LateCancelFeeView>> {
    db.conn()
        .query_row(
            "SELECT id, appointment_id, patient_id, office_id, journal_entry_id, \
                    amount_cents, code, note, waived_at, waived_by, waive_reason, \
                    waive_journal_entry_id \
             FROM late_cancel_fee WHERE id = ?1",
            [fee_id],
            |row| {
                Ok(LateCancelFeeView {
                    id: row.get(0)?,
                    appointment_id: row.get(1)?,
                    patient_id: row.get(2)?,
                    office_id: row.get(3)?,
                    journal_entry_id: row.get(4)?,
                    amount_cents: row.get(5)?,
                    code: row.get(6)?,
                    note: row.get(7)?,
                    waived_at: row.get(8)?,
                    waived_by: row.get(9)?,
                    waive_reason: row.get(10)?,
                    waive_journal_entry_id: row.get(11)?,
                })
            },
        )
        .optional()
}

fn load_deposit_by_appointment(
    db: &Db,
    appointment_id: &str,
) -> rusqlite::Result<Option<StoredDeposit>> {
    db.conn()
        .query_row(
            "SELECT id, patient_id, office_id, required_cents, receipt_id, status, policy_notice \
             FROM appointment_deposit WHERE appointment_id = ?1",
            [appointment_id],
            |row| {
                Ok(StoredDeposit {
                    id: row.get(0)?,
                    patient_id: row.get(1)?,
                    office_id: row.get(2)?,
                    required_cents: row.get(3)?,
                    receipt_id: row.get(4)?,
                    status: row.get(5)?,
                    policy_notice: row.get(6)?,
                })
            },
        )
        .optional()
}

fn open_offer_sources_for_entry(db: &Db, entry_id: &str) -> rusqlite::Result<Vec<String>> {
    let mut statement = db.conn().prepare(
        "SELECT DISTINCT source_appointment_id FROM waitlist_offer \
         WHERE waitlist_entry_id = ?1 AND status IN ('offered', 'queued')",
    )?;
    statement.query_map([entry_id], |row| row.get(0))?.collect()
}

fn other_open_offer_sources_for_entry(
    db: &Db,
    entry_id: &str,
    accepted_source_id: &str,
) -> rusqlite::Result<Vec<String>> {
    let mut statement = db.conn().prepare(
        "SELECT DISTINCT source_appointment_id FROM waitlist_offer \
         WHERE waitlist_entry_id = ?1 AND source_appointment_id <> ?2 \
           AND status IN ('offered', 'queued')",
    )?;
    statement
        .query_map(params![entry_id, accepted_source_id], |row| row.get(0))?
        .collect()
}

fn office_exists(db: &Db, office_id: &str) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM office WHERE id = ?1)",
        [office_id],
        |row| row.get(0),
    )
}

fn provider_exists(db: &Db, provider_id: &str) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM provider WHERE id = ?1)",
        [provider_id],
        |row| row.get(0),
    )
}

fn appointment_type_exists(db: &Db, appointment_type_id: &str) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM appointment_type WHERE id = ?1)",
        [appointment_type_id],
        |row| row.get(0),
    )
}

fn appointment_exists(db: &Db, appointment_id: &str) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM appointment WHERE id = ?1)",
        [appointment_id],
        |row| row.get(0),
    )
}

fn office_chart_of_patient(db: &Db, patient_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT id FROM chart WHERE patient_id = ?1 AND role = ?2",
            params![patient_id, OFFICE_CHART_ROLE],
            |row| row.get(0),
        )
        .optional()
}

fn open_responsible_person(db: &Db, patient_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            &format!(
                "SELECT {} FROM patient WHERE id = ?1",
                receipts::responsible_person_expr("patient")
            ),
            [patient_id],
            |row| row.get(0),
        )
        .optional()
}

fn office_practice_id(db: &Db, office_id: &str) -> rusqlite::Result<String> {
    db.conn().query_row(
        "SELECT practice_id FROM office WHERE id = ?1",
        [office_id],
        |row| row.get(0),
    )
}

fn account_id_for_role(
    db: &Db,
    practice_id: &str,
    role: &'static str,
) -> Result<String, WaitlistPolicyError> {
    db.conn()
        .query_row(
            "SELECT id FROM account WHERE practice_id = ?1 AND role = ?2",
            params![practice_id, role],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(WaitlistPolicyError::MissingAccount { role })
}

fn office_scope_for_id(db: &Db, office_id: &str) -> rusqlite::Result<Vec<String>> {
    if office_exists(db, office_id)? {
        Ok(vec![office_id.to_string()])
    } else {
        all_office_ids(db)
    }
}

fn scope_offices(db: &Db, office_id: Option<&str>) -> rusqlite::Result<Vec<String>> {
    match office_id {
        Some(id) => Ok(vec![id.to_string()]),
        None => all_office_ids(db),
    }
}

fn all_office_ids(db: &Db) -> rusqlite::Result<Vec<String>> {
    let mut statement = db.conn().prepare("SELECT id FROM office ORDER BY id")?;
    statement.query_map([], |row| row.get(0))?.collect()
}

fn waitlist_entry_scope(db: &Db, entry_id: &str) -> rusqlite::Result<Option<(String, String)>> {
    db.conn()
        .query_row(
            "SELECT office_id, patient_id FROM waitlist_entry WHERE id = ?1",
            [entry_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
}

fn waitlist_offer_scope(db: &Db, offer_id: &str) -> rusqlite::Result<Option<(String, String)>> {
    db.conn()
        .query_row(
            "SELECT o.office_id, e.patient_id \
             FROM waitlist_offer o JOIN waitlist_entry e ON e.id = o.waitlist_entry_id \
             WHERE o.id = ?1",
            [offer_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
}

fn appointment_scope(db: &Db, appointment_id: &str) -> rusqlite::Result<Option<(String, String)>> {
    db.conn()
        .query_row(
            "SELECT a.office_id, c.patient_id \
             FROM appointment a JOIN chart c ON c.id = a.chart_id \
             WHERE a.id = ?1",
            [appointment_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
}
