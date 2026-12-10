use std::collections::BTreeSet;

use chrono::{Days, Duration, Months, NaiveDate, NaiveDateTime, TimeZone};
use chrono_tz::Tz;
use rusqlite::{OptionalExtension, params};

use crate::availability::{self, Segment};
use crate::chart_events;
use crate::clinical::ClinicalError;
use crate::commands::{self, CommandError, CommandRequest, ReadTarget, Reader};
use crate::dates::{SqlDate, SqlInstant, parse_local_datetime};
use crate::db::Db;
use crate::domain_events::{self, DomainEventType, NewDomainEvent};
use crate::fee_catalog;
use crate::ids::new_ulid;
use crate::local_time::{self, LocalRange, LocalTimeError, ResolvedRange, ZoneError};
use crate::organization::ProviderRole;
use crate::permissions::{self, Access, Permission};
use crate::plans;
use crate::predeterminations;
use crate::preference_zones::{self, BookingGapSearch, ZoneWarning};
use crate::visit_state::{self, covers_day, flow_column, parse_flow_column};
use crate::waitlist_policy::{self, CancelledSlot};

mod shift;

pub use shift::{ProviderShift, ShiftReason, ShiftedDay, shift_provider_day};

pub use crate::visit_state::{
    AppointmentConfirmation, AppointmentStatus, VisitAction, VisitCtx, VisitFlow, VisitState,
    allowed_actions,
};

const BOOK_APPOINTMENT: &str = "book_appointment";
const RESCHEDULE_APPOINTMENT: &str = "reschedule_appointment";
const REBOOK_APPOINTMENT: &str = "rebook_appointment";
const CANCELLED_LIST: &str = "cancelled_list";
const APPOINTMENT_TABLE: &str = "appointment";
const OFFICE_CHART_ROLE: &str = "office";
const MARK_ARRIVED: &str = "mark_arrived";
const SEAT_PATIENT: &str = "seat_patient";
const CHECK_OUT: &str = "check_out";
const CONFIRM_APPOINTMENT: &str = "confirm_appointment";
const LEAVE_MESSAGE: &str = "leave_message";
const MARK_NO_SHOW: &str = "mark_no_show";
const CANCEL_APPOINTMENT: &str = "cancel_appointment";
const UNDO_APPOINTMENT_EVENT: &str = "undo_appointment_event";
const OVERRIDE_DOUBLE_BOOKING: &str = "override_double_booking";
const OVERRIDE_PREDETERMINATION_RULE: &str = "override_predetermination_rule";
const PREDETERMINATION_OVERRIDE_TABLE: &str = "predetermination_override";
const MIN_PREDETERMINATION_OVERRIDE_REASON_LEN: usize = 10;
const MANAGER_OVERRIDE: Access = Access {
    permission: Permission::MoneyClosePeriod,
    office_id: None,
};
pub(crate) const BOOKED_EVENT: &str = VisitAction::Book.stored_event();
const CANCELLED_EVENT: &str = VisitAction::Cancel.stored_event();
const RESCHEDULED_EVENT: &str = VisitAction::Reschedule.stored_event();
const ARRIVED_EVENT: &str = VisitAction::Arrive.stored_event();
const SEATED_EVENT: &str = VisitAction::Seat.stored_event();
const CHECKED_OUT_EVENT: &str = VisitAction::CheckOut.stored_event();
const CONFIRMED_EVENT: &str = VisitAction::Confirm.stored_event();
const LEFT_MESSAGE_EVENT: &str = VisitAction::LeftMessage.stored_event();
const NO_SHOW_EVENT: &str = VisitAction::NoShow.stored_event();
pub(crate) const UNDONE_EVENT: &str = "undone";
const TZ_RECOMPUTED_EVENT: &str = "tz_recomputed";

pub type AppointmentState = VisitState;

impl From<visit_state::VisitRefusal> for BookingError {
    fn from(refusal: visit_state::VisitRefusal) -> Self {
        match refusal {
            visit_state::VisitRefusal::VisitAlreadyBooked => BookingError::VisitAlreadyBooked,
            visit_state::VisitRefusal::AppointmentNotScheduled => {
                BookingError::AppointmentNotScheduled
            }
            visit_state::VisitRefusal::AppointmentNotToday => BookingError::AppointmentNotToday,
            visit_state::VisitRefusal::FlowStepAlreadyRecorded => {
                BookingError::FlowStepAlreadyRecorded
            }
            visit_state::VisitRefusal::FlowOutOfOrder => BookingError::FlowOutOfOrder,
            visit_state::VisitRefusal::AppointmentCompleted => BookingError::AppointmentCompleted,
            visit_state::VisitRefusal::AppointmentAlreadyClosed => {
                BookingError::AppointmentAlreadyClosed
            }
            visit_state::VisitRefusal::NoShowAfterVisitStarted => {
                BookingError::NoShowAfterVisitStarted
            }
            visit_state::VisitRefusal::CancelAfterCheckOut => BookingError::CancelAfterCheckOut,
            visit_state::VisitRefusal::AlreadyReplaced => BookingError::AlreadyReplaced,
            visit_state::VisitRefusal::NoVisitType => BookingError::NoVisitType,
            visit_state::VisitRefusal::NoVisitTypeToReschedule => {
                BookingError::NoVisitTypeToReschedule
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReservationRole {
    Operatory,
    Dentist,
    Hygienist,
    Patient,
}

impl ReservationRole {
    pub(crate) fn from_stored(text: &str) -> Option<Self> {
        match text {
            "operatory" => Some(ReservationRole::Operatory),
            "dentist" => Some(ReservationRole::Dentist),
            "hygienist" => Some(ReservationRole::Hygienist),
            "patient" => Some(ReservationRole::Patient),
            _ => None,
        }
    }

    fn is_provider(self) -> bool {
        matches!(self, ReservationRole::Dentist | ReservationRole::Hygienist)
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            ReservationRole::Operatory => "operatory",
            ReservationRole::Dentist => "dentist",
            ReservationRole::Hygienist => "hygienist",
            ReservationRole::Patient => "patient",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResourceSegment<'a> {
    pub resource_id: &'a str,
    pub range: LocalRange<'a>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewAppointment<'a> {
    pub patient_id: &'a str,
    pub office_id: &'a str,
    pub visit: LocalRange<'a>,
    pub operatory: Option<ResourceSegment<'a>>,
    pub dentist: Option<ResourceSegment<'a>>,
    pub hygienist: Option<ResourceSegment<'a>>,
    pub appointment_type_id: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookedAppointment {
    pub appointment_id: String,
    pub event_id: String,
    pub warnings: Vec<ZoneWarning>,
    pub reliability_warning: Option<crate::reliability::ReliabilityWarning>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReservationConflict {
    pub role: ReservationRole,
    pub appointment_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement<'a> {
    pub visit: LocalRange<'a>,
    pub operatory: Option<ResourceSegment<'a>>,
    pub dentist: Option<ResourceSegment<'a>>,
    pub hygienist: Option<ResourceSegment<'a>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderOtherOfficeConflict {
    pub role: ReservationRole,
    pub provider_id: String,
    pub provider_name: String,
    pub other_office_id: String,
    pub other_office_name: String,
    pub travel_minutes: i64,
    pub travel_required: bool,
    pub conflicts: Vec<ReservationConflict>,
}

#[derive(Debug)]
pub enum BookingError {
    UnknownAppointment,
    VisitAlreadyBooked,
    AppointmentNotScheduled,
    AppointmentNotToday,
    FlowStepAlreadyRecorded,
    FlowOutOfOrder,
    AppointmentCompleted,
    AppointmentAlreadyClosed,
    NoShowAfterVisitStarted,
    CancelAfterCheckOut,
    AlreadyReplaced,
    NoVisitType,
    NoVisitTypeToReschedule,
    UnknownOffice,
    UnknownPatient,
    UnknownAppointmentType,
    UnknownPlanItem,
    ItemOnAnotherChart,
    OperatoryNotAtOffice,
    UnknownProvider {
        role: ReservationRole,
    },
    ProviderNotAtOffice {
        role: ReservationRole,
    },
    NotAvailable {
        role: ReservationRole,
    },
    SegmentOutsideVisit {
        role: ReservationRole,
    },
    SegmentLocalTime {
        role: ReservationRole,
        error: LocalTimeError,
    },
    LocalTime(LocalTimeError),
    ResourceAlreadyReserved {
        role: ReservationRole,
        resource_id: String,
        resource_name: String,
        conflicts: Vec<ReservationConflict>,
        overridable: bool,
    },
    ProviderBookedAtOtherOffice(Box<ProviderOtherOfficeConflict>),
    OverrideReasonRequired,
    PredeterminationRequired {
        planned_total_cents: i64,
        threshold_cents: i64,
        overridable: bool,
    },
    PredeterminationOverrideReasonTooShort,
    UnknownEvent,
    EventNotUndoable,
    EventAlreadyUndone,
    NotTheLatestEvent,
    UndoByAnotherUser,
    UndoNotOnEventDay,
    ReplacementStillBooked {
        appointment_id: String,
    },
    SlotNoLongerFree {
        conflicts: Vec<ReservationConflict>,
    },
    VisitTooShort,
    NoRecallInterval,
    ExamNotOffered,
    ExamLongerThanVisit,
    ProviderDoesNotQualify {
        role: ReservationRole,
    },
    OperatoryNotCapable {
        appointment_type: String,
        operatories: Vec<String>,
    },
    InvalidSearch,
    ShiftMinutesInvalid,
    ShiftDayPast,
    ShiftBlocked {
        starts_local: String,
        minutes: i64,
        reason: ShiftReason,
    },
    DepositRequired {
        required_cents: i64,
    },
    ReliabilityPrimeTimeRestricted {
        effective_misses: i64,
        restrict_threshold: i64,
        window_months: u32,
        release_hours: Option<i64>,
        overridable: bool,
    },
    ReliabilityOverrideReasonRequired,
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for BookingError {
    fn from(failure: rusqlite::Error) -> Self {
        BookingError::Database(failure)
    }
}

impl From<ZoneError> for BookingError {
    fn from(failure: ZoneError) -> Self {
        BookingError::LocalTime(LocalTimeError::Zone(failure))
    }
}

pub fn transition(
    state: VisitState,
    action: VisitAction,
    ctx: VisitCtx,
) -> Result<VisitState, BookingError> {
    visit_state::transition(state, action, ctx).map_err(BookingError::from)
}

impl From<BookingError> for CommandError {
    fn from(failure: BookingError) -> Self {
        match failure {
            BookingError::Database(failure) => CommandError::Database(failure),
            other => CommandError::Booking(other),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VisitOutcome {
    Confirm,
    LeftMessage,
    NoShow,
    Cancel,
}

impl VisitOutcome {
    fn operation(self) -> &'static str {
        match self {
            VisitOutcome::Confirm => CONFIRM_APPOINTMENT,
            VisitOutcome::LeftMessage => LEAVE_MESSAGE,
            VisitOutcome::NoShow => MARK_NO_SHOW,
            VisitOutcome::Cancel => CANCEL_APPOINTMENT,
        }
    }

    fn event_type(self) -> &'static str {
        self.action().stored_event()
    }

    fn action(self) -> VisitAction {
        match self {
            VisitOutcome::Confirm => VisitAction::Confirm,
            VisitOutcome::LeftMessage => VisitAction::LeftMessage,
            VisitOutcome::NoShow => VisitAction::NoShow,
            VisitOutcome::Cancel => VisitAction::Cancel,
        }
    }

    fn releases_the_slot(self) -> bool {
        matches!(self, VisitOutcome::NoShow | VisitOutcome::Cancel)
    }
}

struct ReplayEvent {
    id: String,
    event_type: String,
    undoes_event_id: Option<String>,
}

pub fn rebuild_state(db: &Db, appointment_id: &str) -> Result<VisitState, BookingError> {
    let mut statement = db.conn().prepare(
        "SELECT id, type, undoes_event_id FROM appointment_event \
         WHERE appointment_id = ?1 ORDER BY position",
    )?;
    let events = statement
        .query_map(params![appointment_id], |row| {
            Ok(ReplayEvent {
                id: row.get(0)?,
                event_type: row.get(1)?,
                undoes_event_id: row.get(2)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    replay(&events)
}

fn replay(events: &[ReplayEvent]) -> Result<VisitState, BookingError> {
    let undone: BTreeSet<&str> = events
        .iter()
        .filter_map(|event| event.undoes_event_id.as_deref())
        .collect();
    let mut state = VisitState::initial();
    let ctx = VisitCtx {
        is_today: true,
        completed_by_import: true,
        existing: false,
        already_replaced: false,
        has_visit_type: true,
    };
    for event in events {
        if event.event_type == UNDONE_EVENT {
            match named_type(events, event.undoes_event_id.as_deref()) {
                Some(BOOKED_EVENT) => {
                    state = transition(state, VisitAction::UndoBooking, ctx)?;
                }
                Some(RESCHEDULED_EVENT) => {
                    state = transition(state, VisitAction::Reschedule, ctx)?;
                }
                _ => {}
            }
            continue;
        }
        if undone.contains(event.id.as_str()) || event.event_type == TZ_RECOMPUTED_EVENT {
            continue;
        }
        let Some(action) = VisitAction::from_event(&event.event_type) else {
            continue;
        };
        state = transition(state, action, ctx)?;
    }
    Ok(state)
}

fn named_type<'a>(events: &'a [ReplayEvent], event_id: Option<&str>) -> Option<&'a str> {
    let event_id = event_id?;
    events
        .iter()
        .find(|event| event.id == event_id)
        .map(|event| event.event_type.as_str())
}

pub fn book_appointment(
    db: &Db,
    request: &CommandRequest,
    booking: &NewAppointment,
) -> Result<BookedAppointment, CommandError> {
    let appointment_id = commands::run_refusable(
        db,
        BOOK_APPOINTMENT,
        request,
        booking_at(Some(booking.office_id)),
        Some(booking.patient_id),
        |db, command_id| book(db, request, booking, None, command_id),
    )?;
    booked_result(db, request, BOOK_APPOINTMENT, appointment_id, BOOKED_EVENT)
}

fn booking_at(office_id: Option<&str>) -> Access<'_> {
    Access {
        permission: Permission::ScheduleBook,
        office_id,
    }
}

fn map_reliability_error(err: crate::reliability::ReliabilityError) -> BookingError {
    match err {
        crate::reliability::ReliabilityError::Database(db) => BookingError::Database(db),
        crate::reliability::ReliabilityError::Zone(zone) => {
            BookingError::LocalTime(LocalTimeError::Zone(zone))
        }
        crate::reliability::ReliabilityError::BlankOverrideReason => {
            BookingError::ReliabilityOverrideReasonRequired
        }
        _ => BookingError::UnknownPatient,
    }
}

fn check_reliability_guard(
    db: &Db,
    patient_id: &str,
    office_id: &str,
    appointment_type_id: Option<&str>,
    prepared: &Prepared,
    reliability_override: Option<&crate::reliability::ReliabilityOverride<'_>>,
) -> Result<(), BookingError> {
    match crate::reliability::check_booking_guard(
        db,
        patient_id,
        office_id,
        appointment_type_id,
        prepared.visit.starts_at,
        prepared.visit.ends_at,
        reliability_override,
    )
    .map_err(map_reliability_error)?
    {
        crate::reliability::BookingGuardOutcome::RestrictPrimeTime {
            effective_misses,
            restrict_threshold,
            window_months,
            release_hours,
        } => Err(BookingError::ReliabilityPrimeTimeRestricted {
            effective_misses,
            restrict_threshold,
            window_months,
            release_hours,
            overridable: true,
        }),
        crate::reliability::BookingGuardOutcome::Allow
        | crate::reliability::BookingGuardOutcome::Warn(_) => Ok(()),
    }
}

fn booked_result(
    db: &Db,
    request: &CommandRequest,
    operation: &str,
    appointment_id: String,
    event_type: &str,
) -> Result<BookedAppointment, CommandError> {
    let event_id = command_event_id(db, request, operation, &appointment_id, event_type)?;
    let warnings = preference_zones::warnings(db, &appointment_id)
        .map_err(|failure| BookingError::LocalTime(LocalTimeError::Zone(failure)))?;
    let reliability_warning =
        crate::reliability::booking_warning_for_appointment(db, &appointment_id)
            .map_err(map_reliability_error)?;
    Ok(BookedAppointment {
        appointment_id,
        event_id,
        warnings,
        reliability_warning,
    })
}

fn command_event_id(
    db: &Db,
    request: &CommandRequest,
    operation: &str,
    appointment_id: &str,
    event_type: &str,
) -> Result<String, CommandError> {
    db.conn()
        .query_row(
            "SELECT appointment_event.id FROM appointment_event \
             JOIN command ON command.id = appointment_event.command_id \
             WHERE command.user_id = ?1 AND command.operation = ?2 \
               AND command.idempotency_key = ?3 AND appointment_event.appointment_id = ?4 \
               AND appointment_event.type = ?5 \
             ORDER BY appointment_event.position DESC LIMIT 1",
            params![
                request.user_id,
                operation,
                request.idempotency_key,
                appointment_id,
                event_type,
            ],
            |row| row.get(0),
        )
        .map_err(CommandError::from)
}

pub fn reschedule_appointment(
    db: &Db,
    request: &CommandRequest,
    appointment_id: &str,
    placement: &Placement,
) -> Result<BookedAppointment, CommandError> {
    let stored = stored_appointment(db, appointment_id)?;
    let moved_id = commands::run_refusable_at_offices(
        db,
        RESCHEDULE_APPOINTMENT,
        request,
        Permission::ScheduleBook,
        &command_offices(db, stored.as_ref())?,
        stored.as_ref().map(|stored| stored.patient_id.as_str()),
        |db, command_id| reschedule(db, request, appointment_id, placement, None, command_id),
    )?;
    booked_result(
        db,
        request,
        RESCHEDULE_APPOINTMENT,
        moved_id,
        RESCHEDULED_EVENT,
    )
}

pub fn mark_arrived(
    db: &Db,
    request: &CommandRequest,
    appointment_id: &str,
) -> Result<String, CommandError> {
    record_visit_flow(db, request, appointment_id, MARK_ARRIVED, ARRIVED_EVENT)
}

pub fn seat_patient(
    db: &Db,
    request: &CommandRequest,
    appointment_id: &str,
) -> Result<String, CommandError> {
    record_visit_flow(db, request, appointment_id, SEAT_PATIENT, SEATED_EVENT)
}

pub fn check_out(
    db: &Db,
    request: &CommandRequest,
    appointment_id: &str,
) -> Result<String, CommandError> {
    record_visit_flow(db, request, appointment_id, CHECK_OUT, CHECKED_OUT_EVENT)
}

pub fn confirm_appointment(
    db: &Db,
    request: &CommandRequest,
    appointment_id: &str,
) -> Result<String, CommandError> {
    record_visit_outcome(db, request, appointment_id, VisitOutcome::Confirm, None)
}

pub fn leave_message(
    db: &Db,
    request: &CommandRequest,
    appointment_id: &str,
) -> Result<String, CommandError> {
    record_visit_outcome(db, request, appointment_id, VisitOutcome::LeftMessage, None)
}

pub fn mark_no_show(
    db: &Db,
    request: &CommandRequest,
    appointment_id: &str,
) -> Result<String, CommandError> {
    record_visit_outcome(db, request, appointment_id, VisitOutcome::NoShow, None)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancelReason {
    ScheduleConflict,
    Illness,
    Cost,
    OfficeCancelled,
    Other,
}

impl CancelReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            CancelReason::ScheduleConflict => "schedule_conflict",
            CancelReason::Illness => "illness",
            CancelReason::Cost => "cost",
            CancelReason::OfficeCancelled => "office_cancelled",
            CancelReason::Other => "other",
        }
    }

    pub const fn is_office_initiated(self) -> bool {
        matches!(self, CancelReason::OfficeCancelled)
    }

    pub const fn initiator(self) -> ChangeInitiator {
        match self {
            CancelReason::OfficeCancelled => ChangeInitiator::Office,
            CancelReason::ScheduleConflict
            | CancelReason::Illness
            | CancelReason::Cost
            | CancelReason::Other => ChangeInitiator::Patient,
        }
    }

    pub fn from_stored(text: &str) -> Option<Self> {
        match text {
            "schedule_conflict" => Some(CancelReason::ScheduleConflict),
            "illness" => Some(CancelReason::Illness),
            "cost" => Some(CancelReason::Cost),
            "office_cancelled" => Some(CancelReason::OfficeCancelled),
            "other" => Some(CancelReason::Other),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeInitiator {
    Patient,
    Office,
}

impl ChangeInitiator {
    pub const fn as_str(self) -> &'static str {
        match self {
            ChangeInitiator::Patient => "patient",
            ChangeInitiator::Office => "office",
        }
    }

    pub fn from_stored(text: &str) -> Option<Self> {
        match text {
            "patient" => Some(ChangeInitiator::Patient),
            "office" => Some(ChangeInitiator::Office),
            _ => None,
        }
    }
}

pub fn cancel_appointment(
    db: &Db,
    request: &CommandRequest,
    appointment_id: &str,
) -> Result<String, CommandError> {
    record_visit_outcome(db, request, appointment_id, VisitOutcome::Cancel, None)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CancelAppointmentDetail {
    pub event_id: String,
    pub late_cancel_fee_id: Option<String>,
    pub late_cancel_fee_cents: Option<i64>,
    pub waitlist_offers_created: i64,
}

pub fn cancel_appointment_for(
    db: &Db,
    request: &CommandRequest,
    appointment_id: &str,
    reason: CancelReason,
) -> Result<String, CommandError> {
    record_visit_outcome(
        db,
        request,
        appointment_id,
        VisitOutcome::Cancel,
        Some(reason),
    )
}

pub fn cancel_appointment_detail(
    db: &Db,
    request: &CommandRequest,
    appointment_id: &str,
    reason: Option<CancelReason>,
) -> Result<CancelAppointmentDetail, CommandError> {
    let event_id = record_visit_outcome(db, request, appointment_id, VisitOutcome::Cancel, reason)?;
    let outcome = waitlist_policy::cancel_policy_outcome(db, appointment_id)?;
    Ok(CancelAppointmentDetail {
        event_id,
        late_cancel_fee_id: outcome.late_cancel_fee_id,
        late_cancel_fee_cents: outcome.late_cancel_fee_cents,
        waitlist_offers_created: outcome.waitlist_offers_created,
    })
}

fn record_visit_outcome(
    db: &Db,
    request: &CommandRequest,
    appointment_id: &str,
    outcome: VisitOutcome,
    reason: Option<CancelReason>,
) -> Result<String, CommandError> {
    let stored = stored_appointment(db, appointment_id)?;
    commands::run_refusable_at_offices(
        db,
        outcome.operation(),
        request,
        Permission::ScheduleBook,
        &command_offices(db, stored.as_ref())?,
        stored.as_ref().map(|stored| stored.patient_id.as_str()),
        |db, command_id| {
            apply_visit_outcome(db, request, appointment_id, outcome, reason, command_id)
        },
    )
}

fn apply_visit_outcome(
    db: &Db,
    request: &CommandRequest,
    appointment_id: &str,
    outcome: VisitOutcome,
    reason: Option<CancelReason>,
    command_id: &str,
) -> Result<String, BookingError> {
    let stored = stored_appointment(db, appointment_id)?.ok_or(BookingError::UnknownAppointment)?;
    require_transition(db, &stored, outcome.action())?;
    if outcome == VisitOutcome::Confirm
        && let Some(required_cents) = waitlist_policy::pending_deposit_cents(db, appointment_id)?
    {
        return Err(BookingError::DepositRequired { required_cents });
    }
    let cancelled_slot = if outcome == VisitOutcome::Cancel {
        capture_cancelled_slot(db, appointment_id, &stored)?
    } else {
        None
    };
    let initiator = if outcome == VisitOutcome::Cancel {
        reason.map(CancelReason::initiator)
    } else {
        None
    };
    let event_id = insert_event_with_reason_and_initiator(
        db,
        appointment_id,
        outcome.event_type(),
        request,
        command_id,
        reason.map(CancelReason::as_str),
        initiator,
    )?;
    project_state(db, appointment_id)?;
    if outcome.releases_the_slot() {
        release_reservations(db, appointment_id, command_id)?;
    }
    if let Some(slot) = cancelled_slot {
        waitlist_policy::on_appointment_cancelled(db, request, &slot, reason, command_id)?;
    }
    commands::audit_success(
        db,
        request,
        outcome.operation(),
        APPOINTMENT_TABLE,
        appointment_id,
        Some(&stored.patient_id),
        command_id,
    )?;
    match outcome {
        VisitOutcome::Confirm => {
            domain_events::append_domain_event(
                db,
                command_id,
                &NewDomainEvent {
                    event_type: DomainEventType::AppointmentConfirmed,
                    entity_kind: APPOINTMENT_TABLE,
                    entity_id: appointment_id,
                    office_id: Some(&stored.office_id),
                    patient_id: Some(&stored.patient_id),
                    payload_json: serde_json::json!({
                        "confirmation": "confirmed",
                    })
                    .to_string(),
                },
            )?;
        }
        VisitOutcome::Cancel => {
            domain_events::append_domain_event(
                db,
                command_id,
                &NewDomainEvent {
                    event_type: DomainEventType::AppointmentCancelled,
                    entity_kind: APPOINTMENT_TABLE,
                    entity_id: appointment_id,
                    office_id: Some(&stored.office_id),
                    patient_id: Some(&stored.patient_id),
                    payload_json: serde_json::json!({
                        "reason_code": reason.map(CancelReason::as_str),
                        "initiator": initiator.map(ChangeInitiator::as_str),
                        "status": AppointmentStatus::Cancelled.as_str(),
                    })
                    .to_string(),
                },
            )?;
        }
        VisitOutcome::NoShow => {
            domain_events::append_domain_event(
                db,
                command_id,
                &NewDomainEvent {
                    event_type: DomainEventType::AppointmentNoShow,
                    entity_kind: APPOINTMENT_TABLE,
                    entity_id: appointment_id,
                    office_id: Some(&stored.office_id),
                    patient_id: Some(&stored.patient_id),
                    payload_json: serde_json::json!({
                        "status": AppointmentStatus::NoShow.as_str(),
                    })
                    .to_string(),
                },
            )?;
        }
        VisitOutcome::LeftMessage => {}
    }
    Ok(event_id)
}

fn record_visit_flow(
    db: &Db,
    request: &CommandRequest,
    appointment_id: &str,
    operation: &'static str,
    event_type: &'static str,
) -> Result<String, CommandError> {
    let stored = stored_appointment(db, appointment_id)?;
    commands::run_refusable_at_offices(
        db,
        operation,
        request,
        Permission::ScheduleFlow,
        &command_offices(db, stored.as_ref())?,
        stored.as_ref().map(|stored| stored.patient_id.as_str()),
        |db, command_id| {
            append_flow_event(
                db,
                request,
                appointment_id,
                operation,
                event_type,
                command_id,
            )
        },
    )
}

pub fn rebook_appointment(
    db: &Db,
    request: &CommandRequest,
    appointment_id: &str,
    placement: &Placement,
) -> Result<BookedAppointment, CommandError> {
    let stored = stored_appointment(db, appointment_id)?;
    let new_id = commands::run_refusable_at_offices(
        db,
        REBOOK_APPOINTMENT,
        request,
        Permission::ScheduleBook,
        &command_offices(db, stored.as_ref())?,
        stored.as_ref().map(|stored| stored.patient_id.as_str()),
        |db, command_id| rebook(db, request, appointment_id, placement, None, command_id),
    )?;
    booked_result(db, request, REBOOK_APPOINTMENT, new_id, BOOKED_EVENT)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CancelledVisit {
    pub appointment_id: String,
    pub chart_id: String,
    pub patient_id: String,
    pub patient_name: String,
    pub office_id: String,
    pub starts_local: String,
    pub ends_local: String,
    pub status: AppointmentStatus,
    pub cancel_reason: Option<CancelReason>,
    pub appointment_type_id: Option<String>,
    pub allowed_actions: Vec<VisitAction>,
}

pub fn cancelled_list(db: &Db, reader: &Reader) -> Result<Vec<String>, CommandError> {
    Ok(cancelled_visits(db, reader)?
        .into_iter()
        .map(|visit| visit.appointment_id)
        .collect())
}

pub fn cancelled_visits(db: &Db, reader: &Reader) -> Result<Vec<CancelledVisit>, CommandError> {
    commands::read_at_held_offices(
        db,
        reader,
        CANCELLED_LIST,
        Access {
            permission: Permission::ScheduleView,
            office_id: None,
        },
        ReadTarget::Query,
        cancelled_rows,
    )
}

fn cancelled_rows(db: &Db, held: &BTreeSet<String>) -> Result<Vec<CancelledVisit>, BookingError> {
    let mut statement = db.conn().prepare(&format!(
        "SELECT appointment.id, appointment.chart_id, chart.patient_id, \
                person.first_name || ' ' || person.last_name, appointment.office_id, \
                appointment.starts_local, appointment.ends_local, appointment.status, \
                appointment.confirmation, appointment.flow, appointment.appointment_type_id, \
                (SELECT reason FROM appointment_event live_cancel \
                 WHERE live_cancel.appointment_id = appointment.id \
                   AND live_cancel.type = '{CANCELLED_EVENT}' \
                   AND NOT EXISTS (SELECT 1 FROM appointment_event undone \
                                   WHERE undone.undoes_event_id = live_cancel.id \
                                     AND undone.type = '{UNDONE_EVENT}') \
                 ORDER BY live_cancel.position DESC LIMIT 1) \
         FROM appointment \
         JOIN chart ON chart.id = appointment.chart_id \
         JOIN patient ON patient.id = chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         WHERE appointment.status IN (?1, ?2) \
           AND NOT EXISTS (SELECT 1 FROM appointment replacement \
                           WHERE replacement.replaces_appointment_id = appointment.id) \
           AND NOT EXISTS (SELECT 1 FROM appointment_event booked \
                           JOIN appointment_event undone \
                             ON undone.undoes_event_id = booked.id AND undone.type = '{UNDONE_EVENT}' \
                           WHERE booked.appointment_id = appointment.id \
                             AND booked.type = '{BOOKED_EVENT}') \
         ORDER BY appointment.starts_local, appointment.id"
    ))?;
    let stored = statement
        .query_map(
            params![
                AppointmentStatus::Cancelled.as_str(),
                AppointmentStatus::NoShow.as_str()
            ],
            |row| {
                let status: String = row.get(7)?;
                let confirmation: String = row.get(8)?;
                let flow: String = row.get(9)?;
                let stored_reason: Option<String> = row.get(11)?;
                let state = stored_visit(&status, &confirmation, &flow)?;
                Ok((
                    state,
                    CancelledVisit {
                        appointment_id: row.get(0)?,
                        chart_id: row.get(1)?,
                        patient_id: row.get(2)?,
                        patient_name: row.get(3)?,
                        office_id: row.get(4)?,
                        starts_local: row.get(5)?,
                        ends_local: row.get(6)?,
                        status: state.status,
                        cancel_reason: stored_reason.as_deref().and_then(CancelReason::from_stored),
                        appointment_type_id: row.get(10)?,
                        allowed_actions: Vec::new(),
                    },
                ))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    stored
        .into_iter()
        .filter(|(_, visit)| held.contains(&visit.office_id))
        .map(|(state, visit)| {
            let ctx = VisitCtx {
                is_today: visit_is_today(
                    db,
                    &visit.office_id,
                    &visit.starts_local,
                    &visit.ends_local,
                )?,
                completed_by_import: false,
                existing: true,
                already_replaced: false,
                has_visit_type: visit.appointment_type_id.is_some(),
            };
            Ok(CancelledVisit {
                allowed_actions: allowed_actions(state, ctx),
                ..visit
            })
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Held<'a> {
    Operatory(&'a str),
    Provider(&'a str),
    Patient(&'a str),
}

impl<'a> Held<'a> {
    fn id(self) -> &'a str {
        match self {
            Held::Operatory(id) | Held::Provider(id) | Held::Patient(id) => id,
        }
    }

    fn columns(self) -> (Option<&'a str>, Option<&'a str>, Option<&'a str>) {
        match self {
            Held::Operatory(id) => (Some(id), None, None),
            Held::Provider(id) => (None, Some(id), None),
            Held::Patient(id) => (None, None, Some(id)),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Reservation<'a> {
    role: ReservationRole,
    held: Held<'a>,
    segment: Segment,
}

struct Prepared<'a> {
    chart_id: String,
    zone: Tz,
    local_text: (&'a str, &'a str),
    visit: ResolvedRange,
    appointment_type_id: Option<&'a str>,
    emergency: bool,
    reservations: Vec<Reservation<'a>>,
}

struct NewRow<'a> {
    appointment_id: &'a str,
    chart_id: &'a str,
    patient_id: &'a str,
    office_id: &'a str,
    replaces_appointment_id: Option<&'a str>,
}

struct StoredAppointment {
    chart_id: String,
    patient_id: String,
    office_id: String,
    visit: VisitState,
    starts_local: String,
    ends_local: String,
    start_utc_offset: String,
    end_utc_offset: String,
    tz_id: String,
    tzdata_version: String,
    appointment_type_id: Option<String>,
    replaced: bool,
}

impl StoredAppointment {
    fn placed<'a>(&'a self, placement: &Placement<'a>) -> NewAppointment<'a> {
        NewAppointment {
            patient_id: &self.patient_id,
            office_id: &self.office_id,
            visit: placement.visit,
            operatory: placement.operatory,
            dentist: placement.dentist,
            hygienist: placement.hygienist,
            appointment_type_id: self.appointment_type_id.as_deref(),
        }
    }
}

fn prepare<'a>(db: &Db, booking: &NewAppointment<'a>) -> Result<Prepared<'a>, BookingError> {
    office_practice(db, booking.office_id)?;
    let local_text = visit_text(&booking.visit)?;
    let chart_id = patient_chart(db, booking.patient_id)?;
    require_appointment_type(db, booking.appointment_type_id)?;
    let emergency = is_emergency_type(db, booking.appointment_type_id)?;
    let visit = local_time::resolve_range(db, booking.office_id, &booking.visit)
        .map_err(BookingError::LocalTime)?;
    let zone = local_time::building_zone(db, booking.office_id)?;
    let reservations = plan_reservations(db, booking, &visit)?;
    if let Some(chair) = booking.operatory {
        require_capable_operatory(db, booking.appointment_type_id, chair.resource_id)?;
    }
    for reservation in &reservations {
        validate(db, booking.office_id, zone, reservation, emergency)?;
    }
    Ok(Prepared {
        chart_id,
        zone,
        local_text,
        visit,
        appointment_type_id: booking.appointment_type_id,
        emergency,
        reservations,
    })
}

pub(crate) fn book(
    db: &Db,
    request: &CommandRequest,
    booking: &NewAppointment,
    double_booking_override: Option<&str>,
    command_id: &str,
) -> Result<String, BookingError> {
    book_with_reliability(
        db,
        request,
        booking,
        double_booking_override,
        None,
        command_id,
    )
}

fn book_with_reliability(
    db: &Db,
    request: &CommandRequest,
    booking: &NewAppointment,
    double_booking_override: Option<&str>,
    reliability_override: Option<&crate::reliability::ReliabilityOverride<'_>>,
    command_id: &str,
) -> Result<String, BookingError> {
    let prepared = prepare(db, booking)?;
    let appointment_id = new_ulid(db)?;
    let double_booked = create_appointment(
        db,
        request,
        command_id,
        &prepared,
        &NewRow {
            appointment_id: &appointment_id,
            chart_id: &prepared.chart_id,
            patient_id: booking.patient_id,
            office_id: booking.office_id,
            replaces_appointment_id: None,
        },
        double_booking_override,
        reliability_override,
    )?;
    commands::audit_success(
        db,
        request,
        BOOK_APPOINTMENT,
        APPOINTMENT_TABLE,
        &appointment_id,
        Some(booking.patient_id),
        command_id,
    )?;
    audit_double_booking(
        db,
        request,
        double_booked,
        &appointment_id,
        booking.patient_id,
        command_id,
    )?;
    Ok(appointment_id)
}

fn audit_double_booking(
    db: &Db,
    request: &CommandRequest,
    double_booked: bool,
    appointment_id: &str,
    patient_id: &str,
    command_id: &str,
) -> rusqlite::Result<()> {
    if !double_booked {
        return Ok(());
    }
    commands::audit_success(
        db,
        request,
        OVERRIDE_DOUBLE_BOOKING,
        APPOINTMENT_TABLE,
        appointment_id,
        Some(patient_id),
        command_id,
    )
}

#[allow(clippy::too_many_arguments)]
fn create_appointment(
    db: &Db,
    request: &CommandRequest,
    command_id: &str,
    prepared: &Prepared,
    row: &NewRow,
    double_booking_override: Option<&str>,
    reliability_override: Option<&crate::reliability::ReliabilityOverride<'_>>,
) -> Result<bool, BookingError> {
    check_reliability_guard(
        db,
        row.patient_id,
        row.office_id,
        prepared.appointment_type_id,
        prepared,
        reliability_override,
    )?;
    insert_appointment(db, row, prepared)?;
    if let Some(ov) = reliability_override {
        crate::reliability::record_booking_override(
            db,
            request,
            row.appointment_id,
            row.patient_id,
            ov,
            command_id,
        )
        .map_err(map_reliability_error)?;
    }
    let double_booked = reserve_all(
        db,
        row.appointment_id,
        row.office_id,
        command_id,
        prepared,
        double_booking_override,
    )?;
    insert_event_with_reason(
        db,
        row.appointment_id,
        BOOKED_EVENT,
        request,
        command_id,
        double_booked.then_some(double_booking_override).flatten(),
    )?;
    waitlist_policy::maybe_require_deposit(
        db,
        row.appointment_id,
        row.patient_id,
        row.office_id,
        prepared.local_text.0,
        prepared.local_text.1,
        command_id,
    )?;
    crate::reliability::maybe_require_reliability_deposit(
        db,
        row.appointment_id,
        row.patient_id,
        row.office_id,
        prepared.appointment_type_id,
        prepared.visit.starts_at,
        reliability_override,
        command_id,
    )
    .map_err(map_reliability_error)?;
    let operatory_id = prepared.reservations.iter().find_map(|res| match res.held {
        Held::Operatory(id) => Some(id),
        _ => None,
    });
    let provider_id = prepared.reservations.iter().find_map(|res| match res.held {
        Held::Provider(id) => Some(id),
        _ => None,
    });
    domain_events::append_domain_event(
        db,
        command_id,
        &NewDomainEvent {
            event_type: DomainEventType::AppointmentBooked,
            entity_kind: APPOINTMENT_TABLE,
            entity_id: row.appointment_id,
            office_id: Some(row.office_id),
            patient_id: Some(row.patient_id),
            payload_json: serde_json::json!({
                "appointment_type_id": prepared.appointment_type_id,
                "operatory_id": operatory_id,
                "provider_id": provider_id,
                "starts_at": prepared.local_text.0,
                "ends_at": prepared.local_text.1,
            })
            .to_string(),
        },
    )?;
    Ok(double_booked)
}

fn reserve_all(
    db: &Db,
    appointment_id: &str,
    office_id: &str,
    command_id: &str,
    prepared: &Prepared,
    double_booking_override: Option<&str>,
) -> Result<bool, BookingError> {
    let mut double_booked = false;
    for reservation in &prepared.reservations {
        double_booked |= reserve(
            db,
            appointment_id,
            office_id,
            command_id,
            reservation,
            prepared.emergency,
            double_booking_override,
        )?;
    }
    Ok(double_booked)
}

fn reschedule(
    db: &Db,
    request: &CommandRequest,
    appointment_id: &str,
    placement: &Placement,
    double_booking_override: Option<&str>,
    command_id: &str,
) -> Result<String, BookingError> {
    reschedule_with_reason(
        db,
        request,
        appointment_id,
        placement,
        double_booking_override,
        None,
        None,
        None,
        command_id,
    )
}

#[allow(clippy::too_many_arguments)]
fn reschedule_with_reason(
    db: &Db,
    request: &CommandRequest,
    appointment_id: &str,
    placement: &Placement,
    double_booking_override: Option<&str>,
    reason: Option<CancelReason>,
    initiator: Option<ChangeInitiator>,
    reliability_override: Option<&crate::reliability::ReliabilityOverride<'_>>,
    command_id: &str,
) -> Result<String, BookingError> {
    let stored = stored_appointment(db, appointment_id)?.ok_or(BookingError::UnknownAppointment)?;
    let ctx = VisitCtx {
        has_visit_type: true,
        ..command_ctx(db, &stored, VisitAction::Reschedule)?
    };
    transition(stored.visit, VisitAction::Reschedule, ctx)?;
    let prepared = prepare(db, &stored.placed(placement))?;
    check_reliability_guard(
        db,
        &stored.patient_id,
        &stored.office_id,
        stored.appointment_type_id.as_deref(),
        &prepared,
        reliability_override,
    )?;
    if let Some(ov) = reliability_override {
        crate::reliability::record_booking_override(
            db,
            request,
            appointment_id,
            &stored.patient_id,
            ov,
            command_id,
        )
        .map_err(map_reliability_error)?;
    }
    release_reservations(db, appointment_id, command_id)?;
    let double_booked = reserve_all(
        db,
        appointment_id,
        &stored.office_id,
        command_id,
        &prepared,
        double_booking_override,
    )?;
    move_appointment(db, appointment_id, &prepared)?;
    let effective_initiator = initiator.or_else(|| reason.map(CancelReason::initiator));
    let stored_reason = double_booked
        .then_some(double_booking_override)
        .flatten()
        .or_else(|| reason.map(CancelReason::as_str));
    insert_rescheduled_event(
        db,
        appointment_id,
        &stored,
        &prepared,
        request,
        stored_reason,
        effective_initiator,
        command_id,
    )?;
    commands::audit_success(
        db,
        request,
        RESCHEDULE_APPOINTMENT,
        APPOINTMENT_TABLE,
        appointment_id,
        Some(&stored.patient_id),
        command_id,
    )?;
    audit_double_booking(
        db,
        request,
        double_booked,
        appointment_id,
        &stored.patient_id,
        command_id,
    )?;
    Ok(appointment_id.to_string())
}

fn rebook(
    db: &Db,
    request: &CommandRequest,
    old_appointment_id: &str,
    placement: &Placement,
    double_booking_override: Option<&str>,
    command_id: &str,
) -> Result<String, BookingError> {
    rebook_with_override(
        db,
        request,
        old_appointment_id,
        placement,
        double_booking_override,
        None,
        command_id,
    )
}

fn rebook_with_override(
    db: &Db,
    request: &CommandRequest,
    old_appointment_id: &str,
    placement: &Placement,
    double_booking_override: Option<&str>,
    reliability_override: Option<&crate::reliability::ReliabilityOverride<'_>>,
    command_id: &str,
) -> Result<String, BookingError> {
    let stored =
        stored_appointment(db, old_appointment_id)?.ok_or(BookingError::UnknownAppointment)?;
    let ctx = VisitCtx {
        has_visit_type: true,
        ..command_ctx(db, &stored, VisitAction::Rebook)?
    };
    let next = transition(stored.visit, VisitAction::Rebook, ctx)?;
    let prepared = prepare(db, &stored.placed(placement))?;
    if next.status != stored.visit.status {
        insert_event(db, old_appointment_id, CANCELLED_EVENT, request, command_id)?;
        project_state(db, old_appointment_id)?;
        domain_events::append_domain_event(
            db,
            command_id,
            &NewDomainEvent {
                event_type: DomainEventType::AppointmentCancelled,
                entity_kind: APPOINTMENT_TABLE,
                entity_id: old_appointment_id,
                office_id: Some(&stored.office_id),
                patient_id: Some(&stored.patient_id),
                payload_json: serde_json::json!({
                    "reason_code": Option::<&str>::None,
                    "status": AppointmentStatus::Cancelled.as_str(),
                })
                .to_string(),
            },
        )?;
    }
    release_reservations(db, old_appointment_id, command_id)?;
    let new_appointment_id = new_ulid(db)?;
    let double_booked = create_appointment(
        db,
        request,
        command_id,
        &prepared,
        &NewRow {
            appointment_id: &new_appointment_id,
            chart_id: &prepared.chart_id,
            patient_id: &stored.patient_id,
            office_id: &stored.office_id,
            replaces_appointment_id: Some(old_appointment_id),
        },
        double_booking_override,
        reliability_override,
    )?;
    carry_plan_items(db, old_appointment_id, &new_appointment_id)?;
    commands::audit_success(
        db,
        request,
        REBOOK_APPOINTMENT,
        APPOINTMENT_TABLE,
        &new_appointment_id,
        Some(&stored.patient_id),
        command_id,
    )?;
    audit_double_booking(
        db,
        request,
        double_booked,
        &new_appointment_id,
        &stored.patient_id,
        command_id,
    )?;
    Ok(new_appointment_id)
}

fn stored_appointment(
    db: &Db,
    appointment_id: &str,
) -> rusqlite::Result<Option<StoredAppointment>> {
    db.conn()
        .query_row(
            "SELECT appointment.chart_id, chart.patient_id, appointment.office_id, \
                    appointment.status, appointment.confirmation, appointment.flow, \
                    appointment.starts_local, appointment.ends_local, \
                    appointment.start_utc_offset, appointment.end_utc_offset, \
                    appointment.tz_id, appointment.tzdata_version, \
                    appointment.appointment_type_id, \
                    EXISTS (SELECT 1 FROM appointment replacement \
                            WHERE replacement.replaces_appointment_id = appointment.id) \
             FROM appointment JOIN chart ON chart.id = appointment.chart_id \
             WHERE appointment.id = ?1",
            params![appointment_id],
            |row| {
                let status: String = row.get(3)?;
                let confirmation: String = row.get(4)?;
                let flow: String = row.get(5)?;
                Ok(StoredAppointment {
                    chart_id: row.get(0)?,
                    patient_id: row.get(1)?,
                    office_id: row.get(2)?,
                    visit: stored_visit(&status, &confirmation, &flow)?,
                    starts_local: row.get(6)?,
                    ends_local: row.get(7)?,
                    start_utc_offset: row.get(8)?,
                    end_utc_offset: row.get(9)?,
                    tz_id: row.get(10)?,
                    tzdata_version: row.get(11)?,
                    appointment_type_id: row.get(12)?,
                    replaced: row.get(13)?,
                })
            },
        )
        .optional()
}

pub(crate) fn stored_visit(
    status: &str,
    confirmation: &str,
    flow: &str,
) -> rusqlite::Result<VisitState> {
    let status = AppointmentStatus::from_stored(status).ok_or_else(|| {
        rusqlite::Error::InvalidColumnType(2, "status".into(), rusqlite::types::Type::Text)
    })?;
    let confirmation = AppointmentConfirmation::from_stored(confirmation).ok_or_else(|| {
        rusqlite::Error::InvalidColumnType(3, "confirmation".into(), rusqlite::types::Type::Text)
    })?;
    let flow = parse_flow_column(flow).ok_or_else(|| {
        rusqlite::Error::InvalidColumnType(4, "flow".into(), rusqlite::types::Type::Text)
    })?;
    Ok(VisitState {
        status,
        flow,
        confirmation,
    })
}

fn project_state(db: &Db, appointment_id: &str) -> Result<(), BookingError> {
    let state = rebuild_state(db, appointment_id)?;
    db.conn().execute(
        "UPDATE appointment SET status = ?1, confirmation = ?2, flow = ?3 WHERE id = ?4",
        params![
            state.status.as_str(),
            state.confirmation.as_str(),
            flow_column(state.flow),
            appointment_id
        ],
    )?;
    Ok(())
}

fn release_reservations(db: &Db, appointment_id: &str, command_id: &str) -> rusqlite::Result<()> {
    db.conn().execute(
        "UPDATE resource_reservation SET released_at = ?1, released_command_id = ?2 \
         WHERE appointment_id = ?3 AND released_at IS NULL",
        params![SqlInstant(db.now_utc()), command_id, appointment_id],
    )?;
    Ok(())
}

fn move_appointment(db: &Db, appointment_id: &str, prepared: &Prepared) -> rusqlite::Result<()> {
    db.conn().execute(
        "UPDATE appointment SET starts_local = ?1, ends_local = ?2, tz_id = ?3, \
         tzdata_version = ?4, start_utc_offset = ?5, end_utc_offset = ?6 WHERE id = ?7",
        params![
            prepared.local_text.0,
            prepared.local_text.1,
            prepared.zone.name(),
            chrono_tz::IANA_TZDB_VERSION,
            prepared.visit.start_utc_offset,
            prepared.visit.end_utc_offset,
            appointment_id,
        ],
    )?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn insert_rescheduled_event(
    db: &Db,
    appointment_id: &str,
    previous: &StoredAppointment,
    moved: &Prepared,
    request: &CommandRequest,
    reason: Option<&str>,
    initiator: Option<ChangeInitiator>,
    command_id: &str,
) -> rusqlite::Result<()> {
    db.conn().execute(
        "INSERT INTO appointment_event \
         (id, position, appointment_id, type, occurred_at, user_id, command_id, \
          prev_starts_local, prev_ends_local, prev_start_utc_offset, prev_end_utc_offset, \
          new_starts_local, new_ends_local, new_start_utc_offset, new_end_utc_offset, \
          prev_tz_id, prev_tzdata_version, new_tz_id, new_tzdata_version, reason, initiator) \
         VALUES (?18, (SELECT COALESCE(MAX(position), 0) + 1 FROM appointment_event), \
                 ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?19, ?20)",
        params![
            appointment_id,
            RESCHEDULED_EVENT,
            SqlInstant(db.now_utc()),
            request.user_id,
            command_id,
            previous.starts_local,
            previous.ends_local,
            previous.start_utc_offset,
            previous.end_utc_offset,
            moved.local_text.0,
            moved.local_text.1,
            moved.visit.start_utc_offset,
            moved.visit.end_utc_offset,
            previous.tz_id,
            previous.tzdata_version,
            moved.zone.name(),
            chrono_tz::IANA_TZDB_VERSION,
            new_ulid(db)?,
            reason,
            initiator.map(ChangeInitiator::as_str),
        ],
    )?;
    Ok(())
}

fn carry_plan_items(db: &Db, from: &str, to: &str) -> rusqlite::Result<()> {
    let mut statement = db.conn().prepare(
        "SELECT plan_item_id FROM appointment_item \
         WHERE appointment_id = ?1 AND plan_item_id IS NOT NULL ORDER BY position",
    )?;
    let plan_item_ids = statement
        .query_map([from], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for plan_item_id in plan_item_ids {
        db.conn().execute(
            "INSERT INTO appointment_item (id, position, appointment_id, plan_item_id) \
             VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM appointment_item), ?2, ?3)",
            params![new_ulid(db)?, to, plan_item_id],
        )?;
    }
    Ok(())
}

fn visit_text<'a>(range: &LocalRange<'a>) -> Result<(&'a str, &'a str), BookingError> {
    let starts_local = range
        .starts_local
        .ok_or(BookingError::LocalTime(LocalTimeError::MissingStart))?;
    let ends_local = range
        .ends_local
        .ok_or(BookingError::LocalTime(LocalTimeError::MissingEnd))?;
    Ok((starts_local, ends_local))
}

fn office_practice(db: &Db, office_id: &str) -> Result<String, BookingError> {
    db.conn()
        .query_row(
            "SELECT practice_id FROM office WHERE id = ?1",
            params![office_id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(BookingError::UnknownOffice)
}

fn patient_chart(db: &Db, patient_id: &str) -> Result<String, BookingError> {
    db.conn()
        .query_row(
            "SELECT chart.id FROM patient \
             JOIN chart ON chart.patient_id = patient.id AND chart.role = ?2 \
             WHERE patient.id = ?1",
            params![patient_id, OFFICE_CHART_ROLE],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(BookingError::UnknownPatient)
}

fn require_appointment_type(
    db: &Db,
    appointment_type_id: Option<&str>,
) -> Result<(), BookingError> {
    let Some(appointment_type_id) = appointment_type_id else {
        return Ok(());
    };
    db.conn()
        .query_row(
            "SELECT 1 FROM appointment_type WHERE id = ?1",
            params![appointment_type_id],
            |_| Ok(()),
        )
        .optional()?
        .ok_or(BookingError::UnknownAppointmentType)
}

pub(crate) fn capable_operatories(
    db: &Db,
    appointment_type_id: &str,
) -> rusqlite::Result<Vec<(String, String)>> {
    let mut statement = db.conn().prepare(
        "SELECT operatory.id, operatory.name FROM appointment_type_operatory \
         JOIN operatory ON operatory.id = appointment_type_operatory.operatory_id \
         WHERE appointment_type_operatory.appointment_type_id = ?1 \
         ORDER BY operatory.name, operatory.id",
    )?;
    statement
        .query_map(params![appointment_type_id], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?
        .collect()
}

fn require_capable_operatory(
    db: &Db,
    appointment_type_id: Option<&str>,
    operatory_id: &str,
) -> Result<(), BookingError> {
    let Some(appointment_type_id) = appointment_type_id else {
        return Ok(());
    };
    let capable = capable_operatories(db, appointment_type_id)?;
    if capable.is_empty() || capable.iter().any(|(id, _)| id == operatory_id) {
        return Ok(());
    }
    let appointment_type = db.conn().query_row(
        "SELECT name FROM appointment_type WHERE id = ?1",
        params![appointment_type_id],
        |row| row.get(0),
    )?;
    Err(BookingError::OperatoryNotCapable {
        appointment_type,
        operatories: capable.into_iter().map(|(_, name)| name).collect(),
    })
}

fn require_released_chairs_capable(
    db: &Db,
    appointment_id: &str,
    released_command_id: &str,
    appointment_type_id: Option<&str>,
) -> Result<(), BookingError> {
    let mut statement = db.conn().prepare(
        "SELECT operatory_id FROM resource_reservation \
         WHERE appointment_id = ?1 AND released_command_id = ?2 AND operatory_id IS NOT NULL",
    )?;
    let chairs = statement
        .query_map(params![appointment_id, released_command_id], |row| {
            row.get::<_, String>(0)
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for chair in chairs {
        require_capable_operatory(db, appointment_type_id, &chair)?;
    }
    Ok(())
}

fn is_emergency_type(db: &Db, appointment_type_id: Option<&str>) -> rusqlite::Result<bool> {
    let Some(appointment_type_id) = appointment_type_id else {
        return Ok(false);
    };
    db.conn().query_row(
        "SELECT is_emergency FROM appointment_type WHERE id = ?1",
        params![appointment_type_id],
        |row| row.get(0),
    )
}

fn plan_reservations<'a>(
    db: &Db,
    booking: &NewAppointment<'a>,
    visit: &ResolvedRange,
) -> Result<Vec<Reservation<'a>>, BookingError> {
    let mut reservations = vec![Reservation {
        role: ReservationRole::Patient,
        held: Held::Patient(booking.patient_id),
        segment: Segment {
            starts_at: visit.starts_at,
            ends_at: visit.ends_at,
        },
    }];
    let requested = [
        (ReservationRole::Operatory, booking.operatory),
        (ReservationRole::Dentist, booking.dentist),
        (ReservationRole::Hygienist, booking.hygienist),
    ];
    for (role, requested_segment) in requested {
        let Some(requested_segment) = requested_segment else {
            continue;
        };
        let resolved = local_time::resolve_range(db, booking.office_id, &requested_segment.range)
            .map_err(|error| BookingError::SegmentLocalTime { role, error })?;
        if resolved.starts_at < visit.starts_at || visit.ends_at < resolved.ends_at {
            return Err(BookingError::SegmentOutsideVisit { role });
        }
        let held = match role {
            ReservationRole::Operatory => Held::Operatory(requested_segment.resource_id),
            _ => Held::Provider(requested_segment.resource_id),
        };
        reservations.push(Reservation {
            role,
            held,
            segment: Segment {
                starts_at: resolved.starts_at,
                ends_at: resolved.ends_at,
            },
        });
    }
    Ok(reservations)
}

fn validate(
    db: &Db,
    office_id: &str,
    zone: Tz,
    reservation: &Reservation,
    emergency: bool,
) -> Result<(), BookingError> {
    let on = zone
        .from_utc_datetime(&reservation.segment.starts_at)
        .date_naive();
    match reservation.held {
        Held::Patient(_) => Ok(()),
        Held::Operatory(operatory_id) => {
            let at_office: bool = db.conn().query_row(
                "SELECT EXISTS (SELECT 1 FROM operatory WHERE id = ?1 AND office_id = ?2)",
                params![operatory_id, office_id],
                |row| row.get(0),
            )?;
            if !at_office {
                return Err(BookingError::OperatoryNotAtOffice);
            }
            let covered = emergency
                || availability::covers_operatory_segment(
                    db,
                    operatory_id,
                    office_id,
                    on,
                    &reservation.segment,
                )
                .map_err(|failure| BookingError::LocalTime(LocalTimeError::Zone(failure)))?;
            require_available(reservation.role, covered)
        }
        Held::Provider(provider_id) => {
            let role = reservation.role;
            db.conn()
                .query_row(
                    "SELECT 1 FROM provider WHERE id = ?1",
                    params![provider_id],
                    |_| Ok(()),
                )
                .optional()?
                .ok_or(BookingError::UnknownProvider { role })?;
            if !has_membership(db, provider_id, office_id, on)? {
                return Err(BookingError::ProviderNotAtOffice { role });
            }
            let covered = emergency
                || availability::covers_segment(
                    db,
                    provider_id,
                    office_id,
                    on,
                    &reservation.segment,
                )
                .map_err(|failure| BookingError::LocalTime(LocalTimeError::Zone(failure)))?;
            require_available(role, covered)
        }
    }
}

fn require_available(role: ReservationRole, covered: bool) -> Result<(), BookingError> {
    if covered {
        Ok(())
    } else {
        Err(BookingError::NotAvailable { role })
    }
}

fn has_membership(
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

fn insert_appointment(db: &Db, row: &NewRow, prepared: &Prepared) -> Result<(), BookingError> {
    let initial = transition(
        VisitState::initial(),
        VisitAction::Book,
        VisitCtx {
            is_today: true,
            completed_by_import: false,
            existing: false,
            already_replaced: false,
            has_visit_type: true,
        },
    )?;
    db.conn().execute(
        "INSERT INTO appointment \
         (id, chart_id, office_id, starts_local, ends_local, tz_id, tzdata_version, \
          start_utc_offset, end_utc_offset, status, confirmation, flow, \
          replaces_appointment_id, appointment_type_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![
            row.appointment_id,
            row.chart_id,
            row.office_id,
            prepared.local_text.0,
            prepared.local_text.1,
            prepared.zone.name(),
            chrono_tz::IANA_TZDB_VERSION,
            prepared.visit.start_utc_offset,
            prepared.visit.end_utc_offset,
            initial.status.as_str(),
            initial.confirmation.as_str(),
            flow_column(initial.flow),
            row.replaces_appointment_id,
            prepared.appointment_type_id,
        ],
    )?;
    Ok(())
}

fn append_flow_event(
    db: &Db,
    request: &CommandRequest,
    appointment_id: &str,
    operation: &str,
    event_type: &str,
    command_id: &str,
) -> Result<String, BookingError> {
    let stored = stored_appointment(db, appointment_id)?.ok_or(BookingError::UnknownAppointment)?;
    let action =
        VisitAction::from_event(event_type).ok_or(BookingError::AppointmentNotScheduled)?;
    require_transition(db, &stored, action)?;
    if event_type == ARRIVED_EVENT
        && let Some(required_cents) = waitlist_policy::pending_deposit_cents(db, appointment_id)?
    {
        return Err(BookingError::DepositRequired { required_cents });
    }
    let event_id = insert_event(db, appointment_id, event_type, request, command_id)?;
    project_state(db, appointment_id)?;
    commands::audit_success(
        db,
        request,
        operation,
        APPOINTMENT_TABLE,
        appointment_id,
        Some(&stored.patient_id),
        command_id,
    )?;
    if event_type == ARRIVED_EVENT {
        domain_events::append_domain_event(
            db,
            command_id,
            &NewDomainEvent {
                event_type: DomainEventType::AppointmentArrived,
                entity_kind: APPOINTMENT_TABLE,
                entity_id: appointment_id,
                office_id: Some(&stored.office_id),
                patient_id: Some(&stored.patient_id),
                payload_json: serde_json::json!({
                    "flow": ARRIVED_EVENT,
                })
                .to_string(),
            },
        )?;
    }
    Ok(event_id)
}

fn require_transition(
    db: &Db,
    stored: &StoredAppointment,
    action: VisitAction,
) -> Result<VisitState, BookingError> {
    transition(stored.visit, action, command_ctx(db, stored, action)?)
}

fn command_ctx(
    db: &Db,
    stored: &StoredAppointment,
    action: VisitAction,
) -> Result<VisitCtx, BookingError> {
    let is_today = if reads_building_day(action) {
        visit_is_today(
            db,
            &stored.office_id,
            &stored.starts_local,
            &stored.ends_local,
        )?
    } else {
        false
    };
    Ok(VisitCtx {
        is_today,
        completed_by_import: false,
        existing: true,
        already_replaced: stored.replaced,
        has_visit_type: stored.appointment_type_id.is_some(),
    })
}

pub(crate) fn visit_is_today(
    db: &Db,
    office_id: &str,
    starts_local: &str,
    ends_local: &str,
) -> Result<bool, BookingError> {
    let parse = |text: &str| {
        parse_local_datetime(text).ok_or_else(|| {
            BookingError::LocalTime(LocalTimeError::MalformedLocalTime(text.to_string()))
        })
    };
    Ok(covers_day(
        parse(starts_local)?,
        parse(ends_local)?,
        local_time::local_today(db, office_id)?,
    ))
}

fn reads_building_day(action: VisitAction) -> bool {
    matches!(
        action,
        VisitAction::Arrive | VisitAction::Seat | VisitAction::CheckOut | VisitAction::NoShow
    )
}

fn insert_event(
    db: &Db,
    appointment_id: &str,
    event_type: &str,
    request: &CommandRequest,
    command_id: &str,
) -> rusqlite::Result<String> {
    insert_event_at(
        db,
        appointment_id,
        event_type,
        db.now_utc(),
        request.user_id,
        command_id,
    )
}

fn insert_event_with_reason(
    db: &Db,
    appointment_id: &str,
    event_type: &str,
    request: &CommandRequest,
    command_id: &str,
    reason: Option<&str>,
) -> rusqlite::Result<String> {
    insert_event_with_reason_and_initiator(
        db,
        appointment_id,
        event_type,
        request,
        command_id,
        reason,
        None,
    )
}

fn insert_event_with_reason_and_initiator(
    db: &Db,
    appointment_id: &str,
    event_type: &str,
    request: &CommandRequest,
    command_id: &str,
    reason: Option<&str>,
    initiator: Option<ChangeInitiator>,
) -> rusqlite::Result<String> {
    insert_reasoned_event_at(
        db,
        appointment_id,
        event_type,
        db.now_utc(),
        request.user_id,
        command_id,
        reason,
        initiator,
    )
}

pub(crate) fn insert_event_at(
    db: &Db,
    appointment_id: &str,
    event_type: &str,
    occurred_at: NaiveDateTime,
    user_id: &str,
    command_id: &str,
) -> rusqlite::Result<String> {
    insert_reasoned_event_at(
        db,
        appointment_id,
        event_type,
        occurred_at,
        user_id,
        command_id,
        None,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn insert_reasoned_event_at(
    db: &Db,
    appointment_id: &str,
    event_type: &str,
    occurred_at: NaiveDateTime,
    user_id: &str,
    command_id: &str,
    reason: Option<&str>,
    initiator: Option<ChangeInitiator>,
) -> rusqlite::Result<String> {
    let id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO appointment_event \
         (id, position, appointment_id, type, occurred_at, user_id, command_id, reason, initiator) \
         VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM appointment_event), \
                 ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            id,
            appointment_id,
            event_type,
            SqlInstant(occurred_at),
            user_id,
            command_id,
            reason,
            initiator.map(ChangeInitiator::as_str),
        ],
    )?;
    Ok(id)
}

fn reservation_conflicts(
    db: &Db,
    reservation: &Reservation,
    ignoring_appointment_id: Option<&str>,
) -> rusqlite::Result<Vec<ReservationConflict>> {
    let (operatory_id, provider_id, patient_id) = reservation.held.columns();
    let mut statement = db.conn().prepare(
        "SELECT r.role, r.appointment_id FROM resource_reservation r \
         WHERE r.released_at IS NULL AND r.starts_at < ?2 AND ?1 < r.ends_at \
           AND (r.operatory_id = ?3 OR r.provider_id = ?4 OR r.patient_id = ?5) \
           AND (?6 IS NULL OR r.appointment_id IS NULL OR r.appointment_id <> ?6) \
         ORDER BY r.id",
    )?;
    let rows = statement
        .query_map(
            params![
                SqlInstant(reservation.segment.starts_at),
                SqlInstant(reservation.segment.ends_at),
                operatory_id,
                provider_id,
                patient_id,
                ignoring_appointment_id,
            ],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows
        .into_iter()
        .filter_map(|(role, appointment_id)| {
            Some(ReservationConflict {
                role: ReservationRole::from_stored(&role)?,
                appointment_id,
            })
        })
        .collect())
}

fn reservation_resource_name(db: &Db, held: Held<'_>) -> Result<String, BookingError> {
    let sql = match held {
        Held::Provider(_) => "SELECT name FROM provider WHERE id = ?1",
        Held::Operatory(_) => "SELECT name FROM operatory WHERE id = ?1",
        Held::Patient(_) => {
            "SELECT person.first_name || ' ' || person.last_name FROM patient JOIN person ON person.id = patient.person_id WHERE patient.id = ?1"
        }
    };
    Ok(db.conn().query_row(sql, [held.id()], |row| row.get(0))?)
}

fn is_overridable(role: ReservationRole, emergency: bool) -> bool {
    role.is_provider() || (emergency && role == ReservationRole::Operatory)
}

fn refuse_conflicts(
    db: &Db,
    reservation: &Reservation,
    conflicts: Vec<ReservationConflict>,
    emergency: bool,
) -> Result<BookingError, BookingError> {
    Ok(BookingError::ResourceAlreadyReserved {
        role: reservation.role,
        resource_id: reservation.held.id().to_string(),
        resource_name: reservation_resource_name(db, reservation.held)?,
        conflicts,
        overridable: is_overridable(reservation.role, emergency),
    })
}

struct OtherOfficeConflict {
    other_office_id: String,
    other_office_name: String,
    travel_minutes: i64,
    travel_required: bool,
    conflicts: Vec<ReservationConflict>,
}

fn other_office_provider_conflict(
    db: &Db,
    target_office_id: &str,
    reservation: &Reservation,
    ignoring_appointment_id: Option<&str>,
) -> rusqlite::Result<Option<OtherOfficeConflict>> {
    let Held::Provider(provider_id) = reservation.held else {
        return Ok(None);
    };
    let target_travel: Option<i64> = db
        .conn()
        .query_row(
            "SELECT require_inter_office_travel_minutes FROM office WHERE id = ?1",
            [target_office_id],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    let mut statement = db.conn().prepare(
        "SELECT r.role, r.appointment_id, r.office_id, o.name, r.starts_at, r.ends_at, \
                o.require_inter_office_travel_minutes \
         FROM resource_reservation r \
         JOIN office o ON o.id = r.office_id \
         WHERE r.released_at IS NULL \
           AND r.provider_id = ?1 \
           AND r.office_id <> ?2 \
           AND (?3 IS NULL OR r.appointment_id IS NULL OR r.appointment_id <> ?3) \
         ORDER BY r.starts_at, r.id",
    )?;
    struct Row {
        role: String,
        appointment_id: Option<String>,
        office_id: String,
        office_name: String,
        starts_at: NaiveDateTime,
        ends_at: NaiveDateTime,
        other_travel: Option<i64>,
    }
    let rows = statement
        .query_map(
            params![provider_id, target_office_id, ignoring_appointment_id],
            |row| {
                Ok(Row {
                    role: row.get(0)?,
                    appointment_id: row.get(1)?,
                    office_id: row.get(2)?,
                    office_name: row.get(3)?,
                    starts_at: row.get::<_, SqlInstant>(4)?.0,
                    ends_at: row.get::<_, SqlInstant>(5)?.0,
                    other_travel: row.get(6)?,
                })
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut matched: Vec<Row> = Vec::new();
    let mut max_travel = 0i64;
    for row in rows {
        let travel = target_travel
            .unwrap_or(0)
            .max(row.other_travel.unwrap_or(0));
        let buffer = Duration::minutes(travel);
        let overlaps = row.starts_at < reservation.segment.ends_at + buffer
            && reservation.segment.starts_at < row.ends_at + buffer;
        if overlaps {
            max_travel = max_travel.max(travel);
            matched.push(row);
        }
    }
    let Some(first) = matched.first() else {
        return Ok(None);
    };
    let other_office_id = first.office_id.clone();
    let other_office_name = first.office_name.clone();
    let conflicts = matched
        .into_iter()
        .filter_map(|row| {
            Some(ReservationConflict {
                role: ReservationRole::from_stored(&row.role)?,
                appointment_id: row.appointment_id,
            })
        })
        .collect();
    Ok(Some(OtherOfficeConflict {
        other_office_id,
        other_office_name,
        travel_minutes: max_travel,
        travel_required: max_travel > 0,
        conflicts,
    }))
}

fn refuse_other_office_conflict(
    db: &Db,
    reservation: &Reservation,
    conflict: OtherOfficeConflict,
) -> Result<BookingError, BookingError> {
    Ok(BookingError::ProviderBookedAtOtherOffice(Box::new(
        ProviderOtherOfficeConflict {
            role: reservation.role,
            provider_id: reservation.held.id().to_string(),
            provider_name: reservation_resource_name(db, reservation.held)?,
            other_office_id: conflict.other_office_id,
            other_office_name: conflict.other_office_name,
            travel_minutes: conflict.travel_minutes,
            travel_required: conflict.travel_required,
            conflicts: conflict.conflicts,
        },
    )))
}

fn reserve(
    db: &Db,
    appointment_id: &str,
    office_id: &str,
    command_id: &str,
    reservation: &Reservation,
    emergency: bool,
    double_booking_override: Option<&str>,
) -> Result<bool, BookingError> {
    let (operatory_id, provider_id, patient_id) = reservation.held.columns();
    let starts_at = SqlInstant(reservation.segment.starts_at);
    let ends_at = SqlInstant(reservation.segment.ends_at);
    let mut double_booked = false;
    if let Some(other_office) = other_office_provider_conflict(db, office_id, reservation, None)? {
        if other_office.travel_required {
            return Err(refuse_other_office_conflict(db, reservation, other_office)?);
        }
        match double_booking_override {
            Some(reason) => {
                if reason.trim().is_empty() {
                    return Err(BookingError::OverrideReasonRequired);
                }
                double_booked = true;
            }
            None => return Err(refuse_other_office_conflict(db, reservation, other_office)?),
        }
    }
    let conflicts = reservation_conflicts(db, reservation, None)?;
    if !conflicts.is_empty() {
        double_booked = true;
        match double_booking_override {
            Some(reason) if is_overridable(reservation.role, emergency) => {
                if reason.trim().is_empty() {
                    return Err(BookingError::OverrideReasonRequired);
                }
            }
            _ => return Err(refuse_conflicts(db, reservation, conflicts, emergency)?),
        }
    }
    db.conn().execute(
        "INSERT INTO resource_reservation \
         (appointment_id, office_id, role, operatory_id, provider_id, patient_id, \
          starts_at, ends_at, created_command_id, double_booked) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            appointment_id,
            office_id,
            reservation.role.as_str(),
            operatory_id,
            provider_id,
            patient_id,
            starts_at,
            ends_at,
            command_id,
            double_booked,
        ],
    )?;
    Ok(double_booked)
}

struct StoredEvent {
    id: String,
    event_type: String,
    occurred_at: NaiveDateTime,
    user_id: String,
    command_id: String,
    prev_starts_local: Option<String>,
    prev_ends_local: Option<String>,
    prev_start_utc_offset: Option<String>,
    prev_end_utc_offset: Option<String>,
    prev_tz_id: Option<String>,
    prev_tzdata_version: Option<String>,
}

pub fn undo_appointment_event(
    db: &Db,
    request: &CommandRequest,
    appointment_id: &str,
    event_id: &str,
) -> Result<String, CommandError> {
    let stored = stored_appointment(db, appointment_id)?;
    let office_ids = command_offices(db, stored.as_ref())?;
    let permission =
        if permits_at_every(db, request.user_id, Permission::ScheduleFlow, &office_ids)? {
            Permission::ScheduleFlow
        } else {
            Permission::ScheduleBook
        };
    commands::run_refusable_at_offices(
        db,
        UNDO_APPOINTMENT_EVENT,
        request,
        permission,
        &office_ids,
        stored.as_ref().map(|stored| stored.patient_id.as_str()),
        |db, command_id| undo_event(db, request, appointment_id, event_id, command_id),
    )
}

fn permits_at_every(
    db: &Db,
    user_id: &str,
    permission: Permission,
    office_ids: &[String],
) -> rusqlite::Result<bool> {
    for access in commands::accesses_at(permission, office_ids) {
        if !permissions::permits(db, user_id, &access)? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn undo_event(
    db: &Db,
    request: &CommandRequest,
    appointment_id: &str,
    event_id: &str,
    command_id: &str,
) -> Result<String, BookingError> {
    let stored = stored_appointment(db, appointment_id)?.ok_or(BookingError::UnknownAppointment)?;
    let event = load_event(db, appointment_id, event_id)?.ok_or(BookingError::UnknownEvent)?;
    refuse_undo(db, request.user_id, appointment_id, &stored, &event)?;
    if event.event_type == CANCELLED_EVENT
        && let Some(replacement_id) = booked_replacement(db, appointment_id)?
    {
        return Err(BookingError::ReplacementStillBooked {
            appointment_id: replacement_id,
        });
    }
    if restores_a_placement(event.event_type.as_str()) {
        require_released_chairs_capable(
            db,
            appointment_id,
            &event.command_id,
            stored.appointment_type_id.as_deref(),
        )?;
        let conflicts = slot_conflicts(db, appointment_id, &event.command_id)?;
        if !conflicts.is_empty() {
            return Err(BookingError::SlotNoLongerFree { conflicts });
        }
    }
    let new_id = insert_undone_event(db, appointment_id, &event.id, request, command_id)?;
    rewrite_after_undo(db, appointment_id, &event, command_id)?;
    if event.event_type == CANCELLED_EVENT {
        waitlist_policy::on_cancel_undone(db, appointment_id)?;
    }
    project_state(db, appointment_id)?;
    commands::audit_success(
        db,
        request,
        UNDO_APPOINTMENT_EVENT,
        APPOINTMENT_TABLE,
        appointment_id,
        Some(&stored.patient_id),
        command_id,
    )?;
    Ok(new_id)
}

fn refuse_undo(
    db: &Db,
    user_id: &str,
    appointment_id: &str,
    stored: &StoredAppointment,
    event: &StoredEvent,
) -> Result<(), BookingError> {
    if !undoable(event.event_type.as_str()) {
        return Err(BookingError::EventNotUndoable);
    }
    if event_already_undone(db, &event.id)? {
        return Err(BookingError::EventAlreadyUndone);
    }
    if latest_counting_event_id(db, appointment_id)?.as_deref() != Some(event.id.as_str()) {
        return Err(BookingError::NotTheLatestEvent);
    }
    if event.user_id != user_id {
        return Err(BookingError::UndoByAnotherUser);
    }
    let event_day = local_time::local_date_at(db, &stored.office_id, event.occurred_at)?;
    let today = local_time::local_today(db, &stored.office_id)?;
    if event_day != today {
        return Err(BookingError::UndoNotOnEventDay);
    }
    Ok(())
}

pub fn offered_undo(
    db: &Db,
    user_id: &str,
    appointment_id: &str,
) -> rusqlite::Result<Option<String>> {
    let Some(stored) = stored_appointment(db, appointment_id)? else {
        return Ok(None);
    };
    let Some(event_id) = latest_counting_event_id(db, appointment_id)? else {
        return Ok(None);
    };
    let Some(event) = load_event(db, appointment_id, &event_id)? else {
        return Ok(None);
    };
    match refuse_undo(db, user_id, appointment_id, &stored, &event) {
        Ok(()) => Ok(Some(event.id)),
        Err(BookingError::Database(failure)) => Err(failure),
        Err(_) => Ok(None),
    }
}

fn undoable(event_type: &str) -> bool {
    matches!(
        event_type,
        BOOKED_EVENT
            | RESCHEDULED_EVENT
            | CONFIRMED_EVENT
            | LEFT_MESSAGE_EVENT
            | CANCELLED_EVENT
            | NO_SHOW_EVENT
            | ARRIVED_EVENT
            | SEATED_EVENT
            | CHECKED_OUT_EVENT
    )
}

fn event_already_undone(db: &Db, event_id: &str) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM appointment_event \
         WHERE type = ?1 AND undoes_event_id = ?2)",
        params![UNDONE_EVENT, event_id],
        |row| row.get(0),
    )
}

fn latest_counting_event_id(db: &Db, appointment_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT id FROM appointment_event \
             WHERE appointment_id = ?1 AND type <> ?2 \
               AND NOT EXISTS (SELECT 1 FROM appointment_event undone \
                               WHERE undone.type = ?2 \
                                 AND undone.undoes_event_id = appointment_event.id) \
             ORDER BY position DESC LIMIT 1",
            params![appointment_id, UNDONE_EVENT],
            |row| row.get(0),
        )
        .optional()
}

fn load_event(
    db: &Db,
    appointment_id: &str,
    event_id: &str,
) -> rusqlite::Result<Option<StoredEvent>> {
    db.conn()
        .query_row(
            "SELECT id, type, occurred_at, user_id, command_id, \
                    prev_starts_local, prev_ends_local, \
                    prev_start_utc_offset, prev_end_utc_offset, \
                    prev_tz_id, prev_tzdata_version \
             FROM appointment_event \
             WHERE id = ?1 AND appointment_id = ?2",
            params![event_id, appointment_id],
            |row| {
                Ok(StoredEvent {
                    id: row.get(0)?,
                    event_type: row.get(1)?,
                    occurred_at: row.get::<_, SqlInstant>(2)?.0,
                    user_id: row.get(3)?,
                    command_id: row.get(4)?,
                    prev_starts_local: row.get(5)?,
                    prev_ends_local: row.get(6)?,
                    prev_start_utc_offset: row.get(7)?,
                    prev_end_utc_offset: row.get(8)?,
                    prev_tz_id: row.get(9)?,
                    prev_tzdata_version: row.get(10)?,
                })
            },
        )
        .optional()
}

fn restores_a_placement(event_type: &str) -> bool {
    matches!(
        event_type,
        CANCELLED_EVENT | NO_SHOW_EVENT | RESCHEDULED_EVENT
    )
}

fn slot_conflicts(
    db: &Db,
    appointment_id: &str,
    released_command_id: &str,
) -> Result<Vec<ReservationConflict>, BookingError> {
    let mut statement = db.conn().prepare(
        "SELECT r.role, r.appointment_id \
         FROM resource_reservation held \
         JOIN resource_reservation r \
           ON r.released_at IS NULL \
          AND r.starts_at < held.ends_at AND held.starts_at < r.ends_at \
          AND ((r.operatory_id IS NOT NULL AND r.operatory_id = held.operatory_id) \
            OR (r.provider_id IS NOT NULL AND r.provider_id = held.provider_id) \
            OR (r.patient_id IS NOT NULL AND r.patient_id = held.patient_id)) \
         WHERE held.appointment_id = ?1 AND held.released_command_id = ?2 \
           AND (r.appointment_id IS NULL OR r.appointment_id <> ?1) \
         ORDER BY r.id",
    )?;
    let rows = statement
        .query_map(params![appointment_id, released_command_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut seen = BTreeSet::new();
    let mut conflicts = Vec::new();
    for (role_text, other_appointment) in rows {
        if !seen.insert((role_text.clone(), other_appointment.clone())) {
            continue;
        }
        let Some(role) = ReservationRole::from_stored(&role_text) else {
            continue;
        };
        conflicts.push(ReservationConflict {
            role,
            appointment_id: other_appointment,
        });
    }
    Ok(conflicts)
}

fn insert_undone_event(
    db: &Db,
    appointment_id: &str,
    event_id: &str,
    request: &CommandRequest,
    command_id: &str,
) -> rusqlite::Result<String> {
    let id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO appointment_event \
         (id, position, appointment_id, type, occurred_at, user_id, command_id, undoes_event_id) \
         VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM appointment_event), \
                 ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            id,
            appointment_id,
            UNDONE_EVENT,
            SqlInstant(db.now_utc()),
            request.user_id,
            command_id,
            event_id,
        ],
    )?;
    Ok(id)
}

fn rewrite_after_undo(
    db: &Db,
    appointment_id: &str,
    event: &StoredEvent,
    command_id: &str,
) -> Result<(), BookingError> {
    let event_type = event.event_type.as_str();
    if event_type == RESCHEDULED_EVENT || event_type == BOOKED_EVENT {
        release_reservations(db, appointment_id, command_id)?;
    }
    if event_type == BOOKED_EVENT {
        clear_replacement_link(db, appointment_id)?;
    }
    if restores_a_placement(event_type) {
        restore_released(db, appointment_id, &event.command_id, command_id)?;
    }
    if event_type == RESCHEDULED_EVENT {
        restore_previous_times(db, appointment_id, event)?;
    }
    Ok(())
}

fn restore_released(
    db: &Db,
    appointment_id: &str,
    released_command_id: &str,
    command_id: &str,
) -> rusqlite::Result<()> {
    db.conn().execute(
        "INSERT INTO resource_reservation \
         (appointment_id, office_id, role, operatory_id, provider_id, patient_id, \
          starts_at, ends_at, created_command_id) \
         SELECT appointment_id, office_id, role, operatory_id, provider_id, patient_id, \
                starts_at, ends_at, ?3 \
         FROM resource_reservation \
         WHERE appointment_id = ?1 AND released_command_id = ?2 \
         ORDER BY id",
        params![appointment_id, released_command_id, command_id],
    )?;
    Ok(())
}

fn restore_previous_times(
    db: &Db,
    appointment_id: &str,
    event: &StoredEvent,
) -> Result<(), BookingError> {
    let starts_local = event
        .prev_starts_local
        .as_deref()
        .ok_or(BookingError::EventNotUndoable)?;
    let ends_local = event
        .prev_ends_local
        .as_deref()
        .ok_or(BookingError::EventNotUndoable)?;
    let start_utc_offset = event
        .prev_start_utc_offset
        .as_deref()
        .ok_or(BookingError::EventNotUndoable)?;
    let end_utc_offset = event
        .prev_end_utc_offset
        .as_deref()
        .ok_or(BookingError::EventNotUndoable)?;
    let tz_id = event
        .prev_tz_id
        .as_deref()
        .ok_or(BookingError::EventNotUndoable)?;
    let tzdata_version = event
        .prev_tzdata_version
        .as_deref()
        .ok_or(BookingError::EventNotUndoable)?;
    db.conn().execute(
        "UPDATE appointment SET starts_local = ?1, ends_local = ?2, \
         start_utc_offset = ?3, end_utc_offset = ?4, \
         tz_id = ?5, tzdata_version = ?6 WHERE id = ?7",
        params![
            starts_local,
            ends_local,
            start_utc_offset,
            end_utc_offset,
            tz_id,
            tzdata_version,
            appointment_id,
        ],
    )?;
    Ok(())
}

fn booked_replacement(db: &Db, appointment_id: &str) -> Result<Option<String>, BookingError> {
    let replacement_id = db
        .conn()
        .query_row(
            "SELECT replacement.id FROM appointment replacement \
             WHERE replacement.replaces_appointment_id = ?1 \
               AND EXISTS ( \
                 SELECT 1 FROM appointment_event booked \
                 WHERE booked.appointment_id = replacement.id \
                   AND booked.type = ?2 \
                   AND NOT EXISTS ( \
                     SELECT 1 FROM appointment_event undone \
                     WHERE undone.type = ?3 AND undone.undoes_event_id = booked.id)) \
             ORDER BY replacement.id LIMIT 1",
            params![appointment_id, BOOKED_EVENT, UNDONE_EVENT],
            |row| row.get(0),
        )
        .optional()?;
    Ok(replacement_id)
}

fn clear_replacement_link(db: &Db, appointment_id: &str) -> rusqlite::Result<()> {
    db.conn().execute(
        "UPDATE appointment SET replaces_appointment_id = NULL WHERE id = ?1",
        params![appointment_id],
    )?;
    Ok(())
}

const APPOINTMENT_TYPES: &str = "appointment_types";
const BOOKING_PROVIDERS: &str = "booking_providers";
const OFFICE_PROVIDERS: &str = "office_providers";
const BOOKING_OPENINGS: &str = "booking_openings";
const RECALL_OPENINGS: &str = "recall_openings";
const RECALL_OPENING_SPAN_DAYS: u64 = 14;
const CHECK_MOVE: &str = "check_move";
const PATIENT_TABLE: &str = "patient";
const OFFICE_SCOPE: &str = "office";
const BOOKING_OPENING_LIMIT: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedAppointmentType {
    pub id: String,
    pub name: String,
    pub color: String,
    pub provider_role: Option<String>,
    pub default_minutes: Option<i64>,
    pub exam_minutes: Option<i64>,
    pub is_emergency: bool,
    pub operatory_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedProvider {
    pub id: String,
    pub name: String,
    pub out_of_network_plan: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedProvider {
    pub id: String,
    pub name: String,
    pub role: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct BookingProviderQuery<'a> {
    pub office_id: &'a str,
    pub on: NaiveDate,
    pub appointment_type_id: &'a str,
    pub patient_id: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookingProviders {
    pub providers: Vec<NamedProvider>,
    pub dentists: Vec<NamedProvider>,
    pub default_provider_id: Option<String>,
    pub default_dentist_id: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct TypedBooking<'a> {
    pub patient_id: &'a str,
    pub office_id: &'a str,
    pub appointment_type_id: &'a str,
    pub starts_local: &'a str,
    pub minutes: i64,
    pub operatory_id: &'a str,
    pub provider_id: &'a str,
    pub exam_dentist_id: Option<&'a str>,
    pub double_booking_override: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderChoice<'a> {
    Preferred,
    FirstAvailable,
    Provider(&'a str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExamDentistChoice<'a> {
    Preferred,
    FirstAvailable,
    Dentist(&'a str),
    None,
}

#[derive(Debug, Clone, Copy)]
pub struct BookingOpeningsQuery<'a> {
    pub office_id: &'a str,
    pub appointment_type_id: &'a str,
    pub patient_id: &'a str,
    pub minutes: i64,
    pub from: NaiveDate,
    pub through: NaiveDate,
    pub provider: ProviderChoice<'a>,
    pub exam_dentist: ExamDentistChoice<'a>,
    pub except_appointment_id: Option<&'a str>,
}

#[derive(Debug, Clone, Copy)]
pub struct RecallOpeningsQuery<'a> {
    pub office_id: &'a str,
    pub appointment_type_id: &'a str,
    pub patient_id: &'a str,
    pub minutes: i64,
    pub provider: ProviderChoice<'a>,
    pub exam_dentist: ExamDentistChoice<'a>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecallOpenings {
    pub openings: BookingOpenings,
    pub from: NaiveDate,
    pub through: NaiveDate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookingSlot {
    pub starts_local: String,
    pub provider_id: String,
    pub operatory_id: String,
    pub exam_dentist_id: Option<String>,
    pub in_matching_zone: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookingOpenings {
    pub slots: Vec<BookingSlot>,
    pub truncated: bool,
}

struct Catalog {
    provider_role: Option<ProviderRole>,
    exam_minutes: Option<i64>,
}

pub(crate) struct ActiveProvider {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) role: Option<ProviderRole>,
}

struct Assembled {
    patient_id: String,
    office_id: String,
    starts_local: String,
    ends_local: String,
    end_utc_offset: String,
    operatory_id: String,
    provider_id: String,
    segment_role: ProviderRole,
    exam_dentist_id: Option<String>,
    exam_starts_local: Option<String>,
    exam_start_utc_offset: Option<String>,
    appointment_type_id: String,
}

impl Assembled {
    fn placement(&self) -> Placement<'_> {
        let visit = LocalRange {
            starts_local: Some(&self.starts_local),
            ends_local: Some(&self.ends_local),
            start_utc_offset: None,
            end_utc_offset: Some(&self.end_utc_offset),
        };
        let provider = ResourceSegment {
            resource_id: &self.provider_id,
            range: visit,
        };
        let exam = self
            .exam_dentist_id
            .as_ref()
            .map(|dentist_id| ResourceSegment {
                resource_id: dentist_id,
                range: LocalRange {
                    starts_local: self.exam_starts_local.as_deref(),
                    ends_local: Some(&self.ends_local),
                    start_utc_offset: self.exam_start_utc_offset.as_deref(),
                    end_utc_offset: Some(&self.end_utc_offset),
                },
            });
        let (dentist, hygienist) = match self.segment_role {
            ProviderRole::Dentist => (Some(provider), None),
            ProviderRole::Hygienist => (exam, Some(provider)),
        };
        Placement {
            visit,
            operatory: Some(ResourceSegment {
                resource_id: &self.operatory_id,
                range: visit,
            }),
            dentist,
            hygienist,
        }
    }

    fn appointment(&self) -> NewAppointment<'_> {
        let placement = self.placement();
        NewAppointment {
            patient_id: &self.patient_id,
            office_id: &self.office_id,
            visit: placement.visit,
            operatory: placement.operatory,
            dentist: placement.dentist,
            hygienist: placement.hygienist,
            appointment_type_id: Some(&self.appointment_type_id),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct TypedMove<'a> {
    pub starts_local: &'a str,
    pub minutes: i64,
    pub operatory_id: &'a str,
    pub provider_id: &'a str,
    pub exam_dentist_id: Option<&'a str>,
    pub double_booking_override: Option<&'a str>,
}

pub fn reschedule_typed_appointment(
    db: &Db,
    request: &CommandRequest,
    appointment_id: &str,
    move_to: &TypedMove,
) -> Result<BookedAppointment, CommandError> {
    let stored = stored_appointment(db, appointment_id)?;
    let moved_id = commands::run_refusable_at_offices(
        db,
        RESCHEDULE_APPOINTMENT,
        request,
        Permission::ScheduleBook,
        &command_offices(db, stored.as_ref())?,
        stored.as_ref().map(|stored| stored.patient_id.as_str()),
        |db, command_id| {
            reschedule_typed(
                db,
                request,
                appointment_id,
                move_to,
                None,
                None,
                None,
                command_id,
            )
        },
    )?;
    booked_result(
        db,
        request,
        RESCHEDULE_APPOINTMENT,
        moved_id,
        RESCHEDULED_EVENT,
    )
}

pub fn reschedule_typed_with_reason(
    db: &Db,
    request: &CommandRequest,
    appointment_id: &str,
    move_to: &TypedMove,
    reason: Option<CancelReason>,
    initiator: Option<ChangeInitiator>,
) -> Result<BookedAppointment, CommandError> {
    reschedule_typed_with_options(
        db,
        request,
        appointment_id,
        move_to,
        reason,
        initiator,
        None,
    )
}

pub fn reschedule_typed_with_options(
    db: &Db,
    request: &CommandRequest,
    appointment_id: &str,
    move_to: &TypedMove,
    reason: Option<CancelReason>,
    initiator: Option<ChangeInitiator>,
    reliability_override: Option<&crate::reliability::ReliabilityOverride<'_>>,
) -> Result<BookedAppointment, CommandError> {
    let stored = stored_appointment(db, appointment_id)?;
    let moved_id = commands::run_refusable_at_offices(
        db,
        RESCHEDULE_APPOINTMENT,
        request,
        Permission::ScheduleBook,
        &command_offices(db, stored.as_ref())?,
        stored.as_ref().map(|stored| stored.patient_id.as_str()),
        |db, command_id| {
            reschedule_typed(
                db,
                request,
                appointment_id,
                move_to,
                reason,
                initiator,
                reliability_override,
                command_id,
            )
        },
    )?;
    booked_result(
        db,
        request,
        RESCHEDULE_APPOINTMENT,
        moved_id,
        RESCHEDULED_EVENT,
    )
}

#[allow(clippy::too_many_arguments)]
fn reschedule_typed(
    db: &Db,
    request: &CommandRequest,
    appointment_id: &str,
    move_to: &TypedMove,
    reason: Option<CancelReason>,
    initiator: Option<ChangeInitiator>,
    reliability_override: Option<&crate::reliability::ReliabilityOverride<'_>>,
    command_id: &str,
) -> Result<String, BookingError> {
    let stored = stored_appointment(db, appointment_id)?.ok_or(BookingError::UnknownAppointment)?;
    require_transition(db, &stored, VisitAction::Reschedule)?;
    let assembled = assemble_move(db, &stored, move_to)?;
    reschedule_with_reason(
        db,
        request,
        appointment_id,
        &assembled.placement(),
        move_to.double_booking_override,
        reason,
        initiator,
        reliability_override,
        command_id,
    )
}

fn assemble_move(
    db: &Db,
    stored: &StoredAppointment,
    move_to: &TypedMove,
) -> Result<Assembled, BookingError> {
    let appointment_type_id = stored
        .appointment_type_id
        .as_deref()
        .ok_or(BookingError::UnknownAppointmentType)?;
    assemble_typed(
        db,
        &TypedBooking {
            patient_id: &stored.patient_id,
            office_id: &stored.office_id,
            appointment_type_id,
            starts_local: move_to.starts_local,
            minutes: move_to.minutes,
            operatory_id: move_to.operatory_id,
            provider_id: move_to.provider_id,
            exam_dentist_id: move_to.exam_dentist_id,
            double_booking_override: move_to.double_booking_override,
        },
    )
}

pub fn rebook_typed_appointment(
    db: &Db,
    request: &CommandRequest,
    appointment_id: &str,
    move_to: &TypedMove,
) -> Result<BookedAppointment, CommandError> {
    rebook_typed_with_override(db, request, appointment_id, move_to, None)
}

pub fn rebook_typed_with_override(
    db: &Db,
    request: &CommandRequest,
    appointment_id: &str,
    move_to: &TypedMove,
    reliability_override: Option<&crate::reliability::ReliabilityOverride<'_>>,
) -> Result<BookedAppointment, CommandError> {
    let stored = stored_appointment(db, appointment_id)?;
    let office_ids = command_offices(db, stored.as_ref())?;
    let new_id = commands::run_refusable_at_offices(
        db,
        REBOOK_APPOINTMENT,
        request,
        Permission::ScheduleBook,
        &office_ids,
        stored.as_ref().map(|stored| stored.patient_id.as_str()),
        |db, command_id| {
            rebook_typed(
                db,
                request,
                appointment_id,
                move_to,
                reliability_override,
                command_id,
            )
        },
    )?;
    booked_result(db, request, REBOOK_APPOINTMENT, new_id, BOOKED_EVENT)
}

fn command_offices(db: &Db, stored: Option<&StoredAppointment>) -> rusqlite::Result<Vec<String>> {
    match stored {
        Some(stored) => Ok(vec![stored.office_id.clone()]),
        None => all_office_ids(db),
    }
}

fn all_office_ids(db: &Db) -> rusqlite::Result<Vec<String>> {
    let mut statement = db.conn().prepare("SELECT id FROM office ORDER BY id")?;
    statement
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()
}

fn rebook_typed(
    db: &Db,
    request: &CommandRequest,
    appointment_id: &str,
    move_to: &TypedMove,
    reliability_override: Option<&crate::reliability::ReliabilityOverride<'_>>,
    command_id: &str,
) -> Result<String, BookingError> {
    let stored = stored_appointment(db, appointment_id)?.ok_or(BookingError::UnknownAppointment)?;
    require_transition(db, &stored, VisitAction::Rebook)?;
    let assembled = assemble_move(db, &stored, move_to)?;
    rebook_with_override(
        db,
        request,
        appointment_id,
        &assembled.placement(),
        move_to.double_booking_override,
        reliability_override,
        command_id,
    )
}

pub fn check_move(
    db: &Db,
    reader: &Reader,
    appointment_id: &str,
    move_to: &TypedMove,
) -> Result<(), CommandError> {
    let stored = stored_appointment(db, appointment_id)?;
    commands::read_at_offices(
        db,
        reader,
        CHECK_MOVE,
        Permission::ScheduleBook,
        &command_offices(db, stored.as_ref())?,
        ReadTarget::Scope {
            table: APPOINTMENT_TABLE,
            id: appointment_id,
        },
        |db| check_typed_move(db, appointment_id, move_to),
    )
}

fn check_typed_move(
    db: &Db,
    appointment_id: &str,
    move_to: &TypedMove,
) -> Result<(), BookingError> {
    let stored = stored_appointment(db, appointment_id)?.ok_or(BookingError::UnknownAppointment)?;
    require_transition(db, &stored, VisitAction::Reschedule)?;
    let assembled = assemble_move(db, &stored, move_to)?;
    let prepared = prepare(db, &stored.placed(&assembled.placement()))?;
    for reservation in &prepared.reservations {
        if let Some(other_office) = other_office_provider_conflict(
            db,
            &stored.office_id,
            reservation,
            Some(appointment_id),
        )? {
            return Err(refuse_other_office_conflict(db, reservation, other_office)?);
        }
        let conflicts = reservation_conflicts(db, reservation, Some(appointment_id))?;
        if !conflicts.is_empty() {
            return Err(refuse_conflicts(
                db,
                reservation,
                conflicts,
                prepared.emergency,
            )?);
        }
    }
    Ok(())
}

fn viewing(office_id: Option<&str>) -> Access<'_> {
    Access {
        permission: Permission::ScheduleView,
        office_id,
    }
}

pub fn appointment_types(
    db: &Db,
    reader: &Reader,
    office_id: &str,
) -> Result<Vec<ListedAppointmentType>, CommandError> {
    commands::read(
        db,
        reader,
        APPOINTMENT_TYPES,
        viewing(Some(office_id)),
        ReadTarget::Scope {
            table: OFFICE_SCOPE,
            id: office_id,
        },
        |db| listed_appointment_types(db, office_id),
    )
}

pub fn office_providers(
    db: &Db,
    reader: &Reader,
    office_id: &str,
) -> Result<Vec<ListedProvider>, CommandError> {
    commands::read(
        db,
        reader,
        OFFICE_PROVIDERS,
        viewing(Some(office_id)),
        ReadTarget::Scope {
            table: OFFICE_SCOPE,
            id: office_id,
        },
        |db| listed_providers(db, office_id),
    )
}

fn listed_providers(db: &Db, office_id: &str) -> Result<Vec<ListedProvider>, CommandError> {
    let today = local_time::local_today(db, office_id)?;
    let mut providers = qualifying_providers(db, office_id, today, None)?;
    providers.sort_by_key(|provider| provider.role != Some(ProviderRole::Dentist));
    Ok(providers
        .into_iter()
        .map(|provider| ListedProvider {
            id: provider.id,
            name: provider.name,
            role: provider.role.map(|role| role.as_str().to_string()),
        })
        .collect())
}

pub fn booking_providers(
    db: &Db,
    reader: &Reader,
    query: &BookingProviderQuery,
) -> Result<BookingProviders, CommandError> {
    commands::read(
        db,
        reader,
        BOOKING_PROVIDERS,
        viewing(Some(query.office_id)),
        ReadTarget::Scope {
            table: PATIENT_TABLE,
            id: query.patient_id,
        },
        |db| providers_for(db, reader.user_id, query),
    )
}

pub fn book_typed_appointment(
    db: &Db,
    request: &CommandRequest,
    booking: &TypedBooking,
) -> Result<BookedAppointment, CommandError> {
    book_typed_with_plan_items_override(db, request, booking, &[], None)
}

pub fn book_typed_with_plan_items(
    db: &Db,
    request: &CommandRequest,
    booking: &TypedBooking,
    plan_item_ids: &[String],
) -> Result<BookedAppointment, CommandError> {
    book_typed_with_plan_items_override(db, request, booking, plan_item_ids, None)
}

pub fn book_typed_with_plan_items_override(
    db: &Db,
    request: &CommandRequest,
    booking: &TypedBooking,
    plan_item_ids: &[String],
    predetermination_override_reason: Option<&str>,
) -> Result<BookedAppointment, CommandError> {
    book_typed_with_overrides(
        db,
        request,
        booking,
        plan_item_ids,
        predetermination_override_reason,
        None,
    )
}

pub fn book_typed_with_overrides(
    db: &Db,
    request: &CommandRequest,
    booking: &TypedBooking,
    plan_item_ids: &[String],
    predetermination_override_reason: Option<&str>,
    reliability_override: Option<&crate::reliability::ReliabilityOverride<'_>>,
) -> Result<BookedAppointment, CommandError> {
    let book_access = Access {
        permission: Permission::ScheduleBook,
        office_id: Some(booking.office_id),
    };
    if predetermination_override_reason.is_some() {
        commands::run_entry(db, request, Some(booking.patient_id), |db| {
            commands::require_permission(db, request.user_id, &book_access)
                .map_err(|failure| (BOOK_APPOINTMENT, failure))?;
            commands::require_permission(db, request.user_id, &MANAGER_OVERRIDE)
                .map_err(|failure| (BOOK_APPOINTMENT, failure))
        })?;
    }
    let appointment_id = commands::run_refusable(
        db,
        BOOK_APPOINTMENT,
        request,
        book_access,
        Some(booking.patient_id),
        |db, command_id| {
            book_typed(
                db,
                request,
                booking,
                plan_item_ids,
                predetermination_override_reason,
                reliability_override,
                command_id,
            )
        },
    )?;
    booked_result(db, request, BOOK_APPOINTMENT, appointment_id, BOOKED_EVENT)
}

pub fn booking_openings(
    db: &Db,
    reader: &Reader,
    query: &BookingOpeningsQuery,
) -> Result<BookingOpenings, CommandError> {
    commands::read(
        db,
        reader,
        BOOKING_OPENINGS,
        viewing(Some(query.office_id)),
        ReadTarget::Scope {
            table: PATIENT_TABLE,
            id: query.patient_id,
        },
        |db| openings_for(db, query),
    )
}

pub fn recall_openings(
    db: &Db,
    reader: &Reader,
    query: &RecallOpeningsQuery,
) -> Result<RecallOpenings, CommandError> {
    commands::read(
        db,
        reader,
        RECALL_OPENINGS,
        viewing(Some(query.office_id)),
        ReadTarget::Scope {
            table: PATIENT_TABLE,
            id: query.patient_id,
        },
        |db| recall_search(db, query),
    )
}

fn recall_search(db: &Db, query: &RecallOpeningsQuery) -> Result<RecallOpenings, BookingError> {
    require_booking_context(
        db,
        query.office_id,
        query.patient_id,
        query.appointment_type_id,
    )?;
    let from = recall_date(db, query.office_id, query.patient_id)?;
    let through = from
        .checked_add_days(Days::new(RECALL_OPENING_SPAN_DAYS))
        .ok_or(BookingError::InvalidSearch)?;
    let openings = openings_for(
        db,
        &BookingOpeningsQuery {
            office_id: query.office_id,
            appointment_type_id: query.appointment_type_id,
            patient_id: query.patient_id,
            minutes: query.minutes,
            from,
            through,
            provider: query.provider,
            exam_dentist: query.exam_dentist,
            except_appointment_id: None,
        },
    )?;
    Ok(RecallOpenings {
        openings,
        from,
        through,
    })
}

fn recall_date(db: &Db, office_id: &str, patient_id: &str) -> Result<NaiveDate, BookingError> {
    let months: Option<u32> = db.conn().query_row(
        "SELECT COALESCE(patient.recall_interval_months, recall_setting.interval_months) \
         FROM patient \
         LEFT JOIN recall_setting ON recall_setting.practice_id = patient.practice_id \
         WHERE patient.id = ?1",
        params![patient_id],
        |row| row.get(0),
    )?;
    let months = months.ok_or(BookingError::NoRecallInterval)?;
    local_time::local_today(db, office_id)?
        .checked_add_months(Months::new(months))
        .ok_or(BookingError::InvalidSearch)
}

fn listed_appointment_types(
    db: &Db,
    office_id: &str,
) -> Result<Vec<ListedAppointmentType>, BookingError> {
    let practice_id = office_practice(db, office_id)?;
    let mut statement = db.conn().prepare(
        "SELECT id, name, color, provider_role, default_minutes, exam_minutes, is_emergency \
         FROM appointment_type \
         WHERE practice_id = ?1 AND is_hidden = 0 \
         ORDER BY name, id",
    )?;
    let rows = statement.query_map(params![practice_id], |row| {
        Ok(ListedAppointmentType {
            id: row.get(0)?,
            name: row.get(1)?,
            color: row.get(2)?,
            provider_role: row.get(3)?,
            default_minutes: row.get(4)?,
            exam_minutes: row.get(5)?,
            is_emergency: row.get(6)?,
            operatory_ids: Vec::new(),
        })
    })?;
    let mut listed = rows.collect::<Result<Vec<_>, _>>()?;
    for appointment_type in &mut listed {
        appointment_type.operatory_ids = capable_operatories(db, &appointment_type.id)?
            .into_iter()
            .map(|(id, _)| id)
            .collect();
    }
    Ok(listed)
}

fn providers_for(
    db: &Db,
    reader_id: &str,
    query: &BookingProviderQuery,
) -> Result<BookingProviders, BookingError> {
    let catalog = require_booking_context(
        db,
        query.office_id,
        query.patient_id,
        query.appointment_type_id,
    )?;
    let sees_patient = permissions::permits(
        db,
        reader_id,
        &Access {
            permission: Permission::PatientView,
            office_id: Some(query.office_id),
        },
    )?;
    let primary_plan = if sees_patient {
        active_primary_plan(db, query.patient_id, query.on)?
    } else {
        None
    };
    let providers = active_providers(db, query.office_id, query.on, catalog.provider_role)?;
    let seen = usual_provider(db, query.patient_id, seen_role(catalog.provider_role))?;
    let default_provider_id = listed_id(seen, &providers);
    let (dentists, default_dentist_id) = if catalog.exam_minutes.is_some() {
        let dentists =
            active_providers(db, query.office_id, query.on, Some(ProviderRole::Dentist))?;
        let seen = usual_provider(db, query.patient_id, Some(ReservationRole::Dentist))?;
        (
            named(db, &dentists, primary_plan.as_ref())?,
            listed_id(seen, &dentists),
        )
    } else {
        (Vec::new(), None)
    };
    Ok(BookingProviders {
        providers: named(db, &providers, primary_plan.as_ref())?,
        dentists,
        default_provider_id,
        default_dentist_id,
    })
}

fn active_primary_plan(
    db: &Db,
    patient_id: &str,
    on: NaiveDate,
) -> rusqlite::Result<Option<(String, String, Option<String>)>> {
    let row: Option<(String, String, String, Option<String>)> = db
        .conn()
        .query_row(
            "SELECT plan.id, carrier.name, plan.name, plan.allowed_fee_schedule_id \
             FROM chart \
             JOIN coverage ON coverage.chart_id = chart.id \
             JOIN insurance_plan plan ON plan.id = coverage.insurance_plan_id \
             JOIN carrier ON carrier.id = plan.carrier_id \
             WHERE chart.patient_id = ?1 \
               AND chart.role = 'office' \
               AND coverage.ordinal = 'primary' \
               AND coverage.effective_from <= ?2 \
               AND (coverage.effective_to IS NULL OR ?2 < coverage.effective_to) \
             ORDER BY coverage.id LIMIT 1",
            params![patient_id, SqlDate(on)],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()?;
    Ok(row.map(|(plan_id, carrier_name, plan_name, allowed)| {
        (
            plan_id,
            crate::fee_catalog::plan_display_name(&carrier_name, &plan_name),
            allowed,
        )
    }))
}

struct PredeterminationOverrideRecord {
    chart_id: String,
    planned_total_cents: i64,
    threshold_cents: i64,
    reason: String,
}

fn has_active_coverage(db: &Db, chart_id: &str, today: NaiveDate) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS( \
           SELECT 1 FROM coverage \
           WHERE chart_id = ?1 AND effective_from <= ?2 \
             AND (effective_to IS NULL OR ?2 < effective_to))",
        params![chart_id, SqlDate(today)],
        |row| row.get(0),
    )
}

fn practice_predetermination_threshold(db: &Db, practice_id: &str) -> rusqlite::Result<i64> {
    db.conn().query_row(
        "SELECT predetermination_threshold_cents FROM practice WHERE id = ?1",
        [practice_id],
        |row| row.get(0),
    )
}

fn check_predetermination_rule(
    db: &Db,
    request: &CommandRequest,
    booking: &TypedBooking,
    plan_item_ids: &[String],
    predetermination_override_reason: Option<&str>,
) -> Result<Option<PredeterminationOverrideRecord>, BookingError> {
    if plan_item_ids.is_empty() {
        return Ok(None);
    }
    let practice_id = office_practice(db, booking.office_id)?;
    let chart_id = patient_chart(db, booking.patient_id)?;
    let today = local_time::local_today(db, booking.office_id)?;
    let mut distinct_ids: Vec<&str> = Vec::new();
    for id in plan_item_ids {
        if !distinct_ids.contains(&id.as_str()) {
            distinct_ids.push(id.as_str());
        }
    }
    let mut rows = Vec::with_capacity(distinct_ids.len());
    for item_id in &distinct_ids {
        let row = chart_events::plan::booked_plan_item_row(db, item_id)?
            .ok_or(BookingError::UnknownPlanItem)?;
        if row.chart_id != chart_id {
            return Err(BookingError::ItemOnAnotherChart);
        }
        rows.push((*item_id, row));
    }
    if !has_active_coverage(db, &chart_id, today)? {
        return Ok(None);
    }
    let threshold_cents = practice_predetermination_threshold(db, &practice_id)?;
    let mut unapproved_booked_cents: i64 = 0;
    let mut unapproved_phases: BTreeSet<i64> = BTreeSet::new();
    let mut unapproved_booked_count: usize = 0;
    for (item_id, row) in &rows {
        if predeterminations::item_has_unexpired_predetermination(db, &chart_id, item_id, today)? {
            continue;
        }
        unapproved_booked_count += 1;
        unapproved_phases.insert(row.phase);
        let item_date = local_time::local_date_at(db, booking.office_id, row.recorded_at.0)?;
        let fee = fee_catalog::plan_item_fee_cents(
            db,
            &chart_id,
            &row.procedure_code_id,
            booking.office_id,
            today,
            item_date,
        )?
        .unwrap_or(0);
        unapproved_booked_cents += fee;
    }
    if unapproved_booked_count == 0 {
        return Ok(None);
    }
    let mut phase_unapproved_cents: i64 = 0;
    for phase in unapproved_phases {
        for (item_id, procedure_code_id, recorded_at) in
            chart_events::plan::phase_open_items(db, &chart_id, phase)?
        {
            if predeterminations::item_has_unexpired_predetermination(
                db, &chart_id, &item_id, today,
            )? {
                continue;
            }
            let item_date = local_time::local_date_at(db, booking.office_id, recorded_at.0)?;
            let fee = fee_catalog::plan_item_fee_cents(
                db,
                &chart_id,
                &procedure_code_id,
                booking.office_id,
                today,
                item_date,
            )?
            .unwrap_or(0);
            phase_unapproved_cents += fee;
        }
    }
    let planned_total_cents = unapproved_booked_cents.max(phase_unapproved_cents);
    if planned_total_cents <= threshold_cents {
        return Ok(None);
    }
    match predetermination_override_reason {
        None => {
            let overridable = permissions::permits(db, request.user_id, &MANAGER_OVERRIDE)?;
            Err(BookingError::PredeterminationRequired {
                planned_total_cents,
                threshold_cents,
                overridable,
            })
        }
        Some(raw) => {
            let reason = raw.trim();
            if reason.chars().count() < MIN_PREDETERMINATION_OVERRIDE_REASON_LEN {
                return Err(BookingError::PredeterminationOverrideReasonTooShort);
            }
            Ok(Some(PredeterminationOverrideRecord {
                chart_id,
                planned_total_cents,
                threshold_cents,
                reason: reason.to_string(),
            }))
        }
    }
}

fn record_predetermination_override(
    db: &Db,
    request: &CommandRequest,
    appointment_id: &str,
    patient_id: &str,
    record: &PredeterminationOverrideRecord,
    command_id: &str,
) -> rusqlite::Result<()> {
    let override_id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO predetermination_override \
         (id, appointment_id, chart_id, planned_total_cents, threshold_cents, reason, \
          authorized_by, occurred_at, command_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            override_id,
            appointment_id,
            record.chart_id,
            record.planned_total_cents,
            record.threshold_cents,
            record.reason,
            request.user_id,
            SqlInstant(db.now_utc()),
            command_id,
        ],
    )?;
    commands::audit_success(
        db,
        request,
        OVERRIDE_PREDETERMINATION_RULE,
        PREDETERMINATION_OVERRIDE_TABLE,
        &override_id,
        Some(patient_id),
        command_id,
    )
}

fn book_typed(
    db: &Db,
    request: &CommandRequest,
    booking: &TypedBooking,
    plan_item_ids: &[String],
    predetermination_override_reason: Option<&str>,
    reliability_override: Option<&crate::reliability::ReliabilityOverride<'_>>,
    command_id: &str,
) -> Result<String, BookingError> {
    let assembled = assemble_typed(db, booking)?;
    let override_record = check_predetermination_rule(
        db,
        request,
        booking,
        plan_item_ids,
        predetermination_override_reason,
    )?;
    let appointment_id = book_with_reliability(
        db,
        request,
        &assembled.appointment(),
        booking.double_booking_override,
        reliability_override,
        command_id,
    )?;
    attach_booked_plan_items(db, request, &appointment_id, plan_item_ids, command_id)?;
    if let Some(record) = override_record {
        record_predetermination_override(
            db,
            request,
            &appointment_id,
            booking.patient_id,
            &record,
            command_id,
        )?;
    }
    Ok(appointment_id)
}

fn attach_booked_plan_items(
    db: &Db,
    request: &CommandRequest,
    appointment_id: &str,
    plan_item_ids: &[String],
    command_id: &str,
) -> Result<(), BookingError> {
    for plan_item_id in plan_item_ids {
        let attachment = plans::Attachment {
            appointment_id,
            item: plans::AppointmentItem::PlanItem(plan_item_id),
        };
        plans::write_attachment(db, request, &attachment, command_id).map_err(attachment_error)?;
    }
    Ok(())
}

fn attachment_error(failure: ClinicalError) -> BookingError {
    match failure {
        ClinicalError::UnknownPlanItem => BookingError::UnknownPlanItem,
        ClinicalError::ItemOnAnotherChart => BookingError::ItemOnAnotherChart,
        ClinicalError::UnknownAppointment => BookingError::UnknownAppointment,
        ClinicalError::Database(failure) => BookingError::Database(failure),
        other => BookingError::Database(rusqlite::Error::InvalidParameterName(format!(
            "attachment {other:?}"
        ))),
    }
}

fn openings_for(db: &Db, query: &BookingOpeningsQuery) -> Result<BookingOpenings, BookingError> {
    if query.minutes <= 0 {
        return Err(BookingError::VisitTooShort);
    }
    if query.from > query.through {
        return Err(BookingError::InvalidSearch);
    }
    let catalog = require_booking_context(
        db,
        query.office_id,
        query.patient_id,
        query.appointment_type_id,
    )?;
    let exam = exam_request(catalog.exam_minutes, query.minutes, query.exam_dentist)?;
    let seen_provider = usual_provider(db, query.patient_id, seen_role(catalog.provider_role))?;
    let seen_dentist = usual_provider(db, query.patient_id, Some(ReservationRole::Dentist))?;
    let mut found = Vec::new();
    for on in query
        .from
        .iter_days()
        .take_while(|day| *day <= query.through)
    {
        found.extend(openings_on(
            db,
            query,
            &catalog,
            on,
            exam,
            &seen_provider,
            &seen_dentist,
        )?);
    }
    found.sort_by(|left, right| {
        (
            !left.in_matching_zone,
            left.starts_at,
            &left.provider_id,
            &left.operatory_id,
        )
            .cmp(&(
                !right.in_matching_zone,
                right.starts_at,
                &right.provider_id,
                &right.operatory_id,
            ))
    });
    let truncated = found.len() > BOOKING_OPENING_LIMIT;
    found.truncate(BOOKING_OPENING_LIMIT);
    let mut slots = Vec::with_capacity(found.len());
    for opening in found {
        slots.push(BookingSlot {
            starts_local: local_time::format_office_local(db, query.office_id, opening.starts_at)
                .map_err(BookingError::LocalTime)?,
            provider_id: opening.provider_id,
            operatory_id: opening.operatory_id,
            exam_dentist_id: opening.exam_dentist_id,
            in_matching_zone: opening.in_matching_zone,
        });
    }
    Ok(BookingOpenings { slots, truncated })
}

fn openings_on(
    db: &Db,
    query: &BookingOpeningsQuery,
    catalog: &Catalog,
    on: NaiveDate,
    exam: Option<(i64, ProviderChoice)>,
    seen_provider: &Option<String>,
    seen_dentist: &Option<String>,
) -> Result<Vec<preference_zones::IntersectedOpening>, BookingError> {
    let providers = active_providers(db, query.office_id, on, catalog.provider_role)?;
    let provider_ids = selected_ids(&providers, query.provider, seen_provider);
    let (exam_minutes, dentist_ids) = match exam {
        None => (None, Vec::new()),
        Some((minutes, choice)) => {
            let dentists = active_providers(db, query.office_id, on, Some(ProviderRole::Dentist))?;
            (Some(minutes), selected_ids(&dentists, choice, seen_dentist))
        }
    };
    let chairs = capable_chairs(
        db,
        query.appointment_type_id,
        chairs_on(db, query.office_id, on)?,
    )?;
    preference_zones::intersect_openings(
        db,
        &BookingGapSearch {
            office_id: query.office_id,
            appointment_type_id: Some(query.appointment_type_id),
            from: on,
            through: on,
            visit_minutes: query.minutes,
            exam_minutes,
            providers: &provider_ids,
            chairs: &chairs,
            dentists: &dentist_ids,
            patient_id: Some(query.patient_id),
            except_appointment_id: query.except_appointment_id,
        },
    )
    .map_err(BookingError::from)
}

fn assemble_typed(db: &Db, booking: &TypedBooking) -> Result<Assembled, BookingError> {
    if booking.minutes <= 0 {
        return Err(BookingError::VisitTooShort);
    }
    let catalog = require_booking_context(
        db,
        booking.office_id,
        booking.patient_id,
        booking.appointment_type_id,
    )?;
    let starts_at = local_time::resolve_local_instant(db, booking.office_id, booking.starts_local)
        .map_err(BookingError::LocalTime)?;
    let ends_at = starts_at + Duration::minutes(booking.minutes);
    let ends = local_time::office_local_at(db, booking.office_id, ends_at)
        .map_err(BookingError::LocalTime)?;
    let on = local_time::local_date_at(db, booking.office_id, starts_at)?;
    let providers = active_providers(db, booking.office_id, on, catalog.provider_role)?;
    let chosen = providers
        .iter()
        .find(|provider| provider.id == booking.provider_id)
        .ok_or(BookingError::ProviderDoesNotQualify {
            role: required_role(catalog.provider_role),
        })?;
    let segment_role = catalog
        .provider_role
        .or(chosen.role)
        .unwrap_or(ProviderRole::Dentist);
    let (exam_dentist_id, exam_start) = exam_segment(db, booking, &catalog, on, ends_at)?;
    Ok(Assembled {
        patient_id: booking.patient_id.to_string(),
        office_id: booking.office_id.to_string(),
        starts_local: booking.starts_local.to_string(),
        ends_local: ends.text,
        end_utc_offset: ends.utc_offset,
        operatory_id: booking.operatory_id.to_string(),
        provider_id: booking.provider_id.to_string(),
        segment_role,
        exam_dentist_id,
        exam_starts_local: exam_start.as_ref().map(|start| start.text.clone()),
        exam_start_utc_offset: exam_start.map(|start| start.utc_offset),
        appointment_type_id: booking.appointment_type_id.to_string(),
    })
}

fn exam_segment(
    db: &Db,
    booking: &TypedBooking,
    catalog: &Catalog,
    on: NaiveDate,
    visit_ends_at: NaiveDateTime,
) -> Result<(Option<String>, Option<local_time::OfficeLocal>), BookingError> {
    let Some(dentist_id) = booking.exam_dentist_id else {
        return Ok((None, None));
    };
    let minutes = catalog.exam_minutes.ok_or(BookingError::ExamNotOffered)?;
    if minutes > booking.minutes {
        return Err(BookingError::ExamLongerThanVisit);
    }
    let dentists = active_providers(db, booking.office_id, on, Some(ProviderRole::Dentist))?;
    if !dentists.iter().any(|dentist| dentist.id == dentist_id) {
        return Err(BookingError::ProviderDoesNotQualify {
            role: ReservationRole::Dentist,
        });
    }
    if dentist_id == booking.provider_id {
        return Err(BookingError::ResourceAlreadyReserved {
            role: ReservationRole::Dentist,
            resource_id: dentist_id.to_string(),
            resource_name: reservation_resource_name(db, Held::Provider(dentist_id))?,
            conflicts: Vec::new(),
            overridable: false,
        });
    }
    let (exam_starts_at, _) = exam_tail(visit_ends_at, minutes);
    let exam_start = local_time::office_local_at(db, booking.office_id, exam_starts_at)
        .map_err(BookingError::LocalTime)?;
    Ok((Some(dentist_id.to_string()), Some(exam_start)))
}

fn exam_tail(visit_ends_at: NaiveDateTime, exam_minutes: i64) -> (NaiveDateTime, NaiveDateTime) {
    let exam = Duration::minutes(exam_minutes);
    (visit_ends_at - exam, visit_ends_at)
}

fn required_role(role: Option<ProviderRole>) -> ReservationRole {
    match role {
        Some(ProviderRole::Hygienist) => ReservationRole::Hygienist,
        Some(ProviderRole::Dentist) | None => ReservationRole::Dentist,
    }
}

fn exam_request(
    exam_minutes: Option<i64>,
    visit_minutes: i64,
    choice: ExamDentistChoice,
) -> Result<Option<(i64, ProviderChoice)>, BookingError> {
    let Some(minutes) = exam_minutes else {
        return match choice {
            ExamDentistChoice::None | ExamDentistChoice::Preferred => Ok(None),
            ExamDentistChoice::FirstAvailable | ExamDentistChoice::Dentist(_) => {
                Err(BookingError::ExamNotOffered)
            }
        };
    };
    match choice {
        ExamDentistChoice::None => Ok(None),
        ExamDentistChoice::Preferred => {
            require_exam_fits(minutes, visit_minutes)?;
            Ok(Some((minutes, ProviderChoice::Preferred)))
        }
        ExamDentistChoice::FirstAvailable => {
            require_exam_fits(minutes, visit_minutes)?;
            Ok(Some((minutes, ProviderChoice::FirstAvailable)))
        }
        ExamDentistChoice::Dentist(id) => {
            require_exam_fits(minutes, visit_minutes)?;
            Ok(Some((minutes, ProviderChoice::Provider(id))))
        }
    }
}

fn require_exam_fits(exam_minutes: i64, visit_minutes: i64) -> Result<(), BookingError> {
    if exam_minutes > visit_minutes {
        Err(BookingError::ExamLongerThanVisit)
    } else {
        Ok(())
    }
}

fn require_booking_context(
    db: &Db,
    office_id: &str,
    patient_id: &str,
    appointment_type_id: &str,
) -> Result<Catalog, BookingError> {
    office_practice(db, office_id)?;
    let catalog = load_catalog(db, appointment_type_id)?;
    patient_chart(db, patient_id)?;
    Ok(catalog)
}

fn load_catalog(db: &Db, appointment_type_id: &str) -> Result<Catalog, BookingError> {
    let row = db
        .conn()
        .query_row(
            "SELECT provider_role, exam_minutes FROM appointment_type WHERE id = ?1",
            params![appointment_type_id],
            |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, Option<i64>>(1)?,
                ))
            },
        )
        .optional()?;
    let Some((role, exam_minutes)) = row else {
        return Err(BookingError::UnknownAppointmentType);
    };
    Ok(Catalog {
        provider_role: role.as_deref().and_then(ProviderRole::parse),
        exam_minutes,
    })
}

fn active_providers(
    db: &Db,
    office_id: &str,
    on: NaiveDate,
    role: Option<ProviderRole>,
) -> Result<Vec<ActiveProvider>, BookingError> {
    Ok(qualifying_providers(db, office_id, on, role)?)
}

pub(crate) fn active_provider_ids(
    db: &Db,
    office_id: &str,
    on: NaiveDate,
) -> rusqlite::Result<Vec<String>> {
    Ok(qualifying_providers(db, office_id, on, None)?
        .into_iter()
        .map(|provider| provider.id)
        .collect())
}

pub(crate) fn qualifying_providers(
    db: &Db,
    office_id: &str,
    on: NaiveDate,
    role: Option<ProviderRole>,
) -> rusqlite::Result<Vec<ActiveProvider>> {
    let required = role.map(ProviderRole::as_str);
    let mut statement = db.conn().prepare(
        "SELECT DISTINCT provider.id, provider.name, provider.provider_role \
         FROM provider \
         JOIN provider_office ON provider_office.provider_id = provider.id \
         JOIN office ON office.id = provider_office.office_id \
         WHERE provider_office.office_id = ?1 \
           AND provider.practice_id = office.practice_id \
           AND provider_office.effective_from <= ?2 \
           AND (provider_office.effective_to IS NULL OR ?2 < provider_office.effective_to) \
           AND (provider.terminated_on IS NULL OR ?2 <= provider.terminated_on) \
           AND (?3 IS NULL OR provider.provider_role = ?3) \
         ORDER BY provider.name, provider.id",
    )?;
    let rows = statement.query_map(params![office_id, SqlDate(on), required], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, Option<String>>(2)?,
        ))
    })?;
    Ok(rows
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .map(|(id, name, role)| ActiveProvider {
            id,
            name,
            role: role.as_deref().and_then(ProviderRole::parse),
        })
        .collect())
}

fn chairs_on(db: &Db, office_id: &str, on: NaiveDate) -> Result<Vec<String>, BookingError> {
    let mut statement = db.conn().prepare(
        "SELECT id FROM operatory \
         WHERE office_id = ?1 AND kind = 'chair' \
           AND (terminated_on IS NULL OR ?2 <= terminated_on) \
         ORDER BY name, id",
    )?;
    let rows = statement.query_map(params![office_id, SqlDate(on)], |row| row.get(0))?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(BookingError::from)
}

fn capable_chairs(
    db: &Db,
    appointment_type_id: &str,
    chairs: Vec<String>,
) -> Result<Vec<String>, BookingError> {
    let capable = capable_operatories(db, appointment_type_id)?;
    if capable.is_empty() {
        return Ok(chairs);
    }
    Ok(chairs
        .into_iter()
        .filter(|chair| capable.iter().any(|(id, _)| id == chair))
        .collect())
}

fn named(
    db: &Db,
    providers: &[ActiveProvider],
    primary_plan: Option<&(String, String, Option<String>)>,
) -> rusqlite::Result<Vec<NamedProvider>> {
    providers
        .iter()
        .map(|provider| {
            let out_of_network_plan = match primary_plan {
                Some((plan_id, display_name, allowed))
                    if !crate::fee_catalog::provider_is_in_network(
                        db,
                        &provider.id,
                        plan_id,
                        allowed.as_deref(),
                    )? =>
                {
                    Some(display_name.clone())
                }
                _ => None,
            };
            Ok(NamedProvider {
                id: provider.id.clone(),
                name: provider.name.clone(),
                out_of_network_plan,
            })
        })
        .collect()
}

fn listed_id(seen: Option<String>, providers: &[ActiveProvider]) -> Option<String> {
    seen.filter(|id| providers.iter().any(|provider| &provider.id == id))
}

fn selected_ids(
    qualifying: &[ActiveProvider],
    choice: ProviderChoice,
    seen: &Option<String>,
) -> Vec<String> {
    let ids = || qualifying.iter().map(|provider| provider.id.clone());
    match choice {
        ProviderChoice::FirstAvailable => ids().collect(),
        ProviderChoice::Provider(id) => ids().filter(|provider_id| provider_id == id).collect(),
        ProviderChoice::Preferred => match seen {
            Some(id) if qualifying.iter().any(|provider| &provider.id == id) => vec![id.clone()],
            _ => ids().collect(),
        },
    }
}

fn seen_role(role: Option<ProviderRole>) -> Option<ReservationRole> {
    match role {
        Some(ProviderRole::Dentist) => Some(ReservationRole::Dentist),
        Some(ProviderRole::Hygienist) => Some(ReservationRole::Hygienist),
        None => None,
    }
}

const USUAL_VISIT_WINDOW: i64 = 4;

fn usual_provider(
    db: &Db,
    patient_id: &str,
    role: Option<ReservationRole>,
) -> Result<Option<String>, BookingError> {
    let role = role.map(ReservationRole::as_str);
    let mut statement = db.conn().prepare(
        "SELECT resource_reservation.provider_id \
         FROM appointment \
         JOIN chart ON chart.id = appointment.chart_id \
         JOIN resource_reservation \
           ON resource_reservation.appointment_id = appointment.id \
         WHERE chart.patient_id = ?1 \
           AND appointment.status NOT IN (?4, ?5) \
           AND resource_reservation.provider_id IS NOT NULL \
           AND resource_reservation.starts_at < ?2 \
           AND (?3 IS NULL OR resource_reservation.role = ?3) \
           AND resource_reservation.role IN ('dentist', 'hygienist') \
         ORDER BY resource_reservation.starts_at DESC, \
                  resource_reservation.ends_at DESC, \
                  resource_reservation.id DESC \
         LIMIT ?6",
    )?;
    let rows = statement.query_map(
        params![
            patient_id,
            SqlInstant(db.now_utc()),
            role,
            AppointmentStatus::Cancelled.as_str(),
            AppointmentStatus::NoShow.as_str(),
            USUAL_VISIT_WINDOW,
        ],
        |row| row.get(0),
    )?;
    let seen = rows.collect::<Result<Vec<String>, _>>()?;
    Ok(usual_of(&seen))
}

fn usual_of(seen: &[String]) -> Option<String> {
    let mut counts: Vec<(&str, usize)> = Vec::new();
    for provider in seen {
        match counts.iter_mut().find(|(id, _)| *id == provider.as_str()) {
            Some((_, count)) => *count += 1,
            None => counts.push((provider, 1)),
        }
    }
    let top = counts.iter().map(|(_, count)| *count).max()?;
    seen.iter()
        .find(|provider| {
            counts
                .iter()
                .any(|(id, count)| *id == provider.as_str() && *count == top)
        })
        .cloned()
}

fn capture_cancelled_slot(
    db: &Db,
    appointment_id: &str,
    stored: &StoredAppointment,
) -> rusqlite::Result<Option<CancelledSlot>> {
    let mut statement = db.conn().prepare(
        "SELECT role, operatory_id, provider_id, starts_at, ends_at \
         FROM resource_reservation \
         WHERE appointment_id = ?1 AND released_at IS NULL \
         ORDER BY id ASC",
    )?;
    struct SlotReservationRow {
        role: String,
        operatory_id: Option<String>,
        provider_id: Option<String>,
        starts_at: NaiveDateTime,
    }
    let rows: Vec<SlotReservationRow> = statement
        .query_map([appointment_id], |row| {
            Ok(SlotReservationRow {
                role: row.get(0)?,
                operatory_id: row.get(1)?,
                provider_id: row.get(2)?,
                starts_at: row.get::<_, SqlInstant>(3)?.0,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let Some(starts_at_utc) = rows.iter().map(|row| row.starts_at).min() else {
        return Ok(None);
    };
    let operatory_id = rows.iter().find_map(|row| row.operatory_id.clone());
    let mut provider_ids = Vec::new();
    let mut dentist_id = None;
    let mut hygienist_id = None;
    for row in rows {
        let role = row.role;
        let provider_id = row.provider_id;
        if let Some(id) = provider_id {
            if !provider_ids.iter().any(|seen| seen == &id) {
                provider_ids.push(id.clone());
            }
            if role == ReservationRole::Dentist.as_str() && dentist_id.is_none() {
                dentist_id = Some(id);
            } else if role == ReservationRole::Hygienist.as_str() && hygienist_id.is_none() {
                hygienist_id = Some(id);
            }
        }
    }
    let primary_provider_id = dentist_id.or(hygienist_id);
    Ok(Some(CancelledSlot {
        appointment_id: appointment_id.to_string(),
        office_id: stored.office_id.clone(),
        patient_id: stored.patient_id.clone(),
        chart_id: stored.chart_id.clone(),
        starts_local: stored.starts_local.clone(),
        ends_local: stored.ends_local.clone(),
        starts_at_utc,
        operatory_id,
        provider_ids,
        primary_provider_id,
    }))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn book_from_waitlist(
    db: &Db,
    request: &CommandRequest,
    office_id: &str,
    patient_id: &str,
    operatory_id: Option<&str>,
    provider_id: Option<&str>,
    appointment_type_id: Option<&str>,
    starts_local: &str,
    ends_local: &str,
    command_id: &str,
) -> Result<String, BookingError> {
    let visit = LocalRange {
        starts_local: Some(starts_local),
        ends_local: Some(ends_local),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    let operatory = operatory_id.map(|id| ResourceSegment {
        resource_id: id,
        range: visit,
    });
    let (dentist, hygienist) = match provider_id {
        Some(id) => {
            let role: Option<String> = db
                .conn()
                .query_row(
                    "SELECT provider_role FROM provider WHERE id = ?1",
                    [id],
                    |row| row.get(0),
                )
                .optional()?
                .flatten();
            let segment = Some(ResourceSegment {
                resource_id: id,
                range: visit,
            });
            if role.as_deref() == Some("hygienist") {
                (None, segment)
            } else {
                (segment, None)
            }
        }
        None => (None, None),
    };
    let booking = NewAppointment {
        patient_id,
        office_id,
        visit,
        operatory,
        dentist,
        hygienist,
        appointment_type_id,
    };
    let prepared = prepare(db, &booking)?;
    let appointment_id = new_ulid(db)?;
    create_appointment(
        db,
        request,
        command_id,
        &prepared,
        &NewRow {
            appointment_id: &appointment_id,
            chart_id: &prepared.chart_id,
            patient_id,
            office_id,
            replaces_appointment_id: None,
        },
        None,
        None,
    )?;
    Ok(appointment_id)
}

pub(crate) fn confirm_after_deposit(
    db: &Db,
    request: &CommandRequest,
    appointment_id: &str,
    command_id: &str,
) -> Result<(), BookingError> {
    let Some(stored) = stored_appointment(db, appointment_id)? else {
        return Err(BookingError::UnknownAppointment);
    };
    if stored.visit.status == AppointmentStatus::Scheduled
        && stored.visit.confirmation != AppointmentConfirmation::Confirmed
    {
        insert_event(db, appointment_id, CONFIRMED_EVENT, request, command_id)?;
        project_state(db, appointment_id)?;
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OnlineCandidateOpening {
    pub starts_at: NaiveDateTime,
    pub starts_local: String,
    pub provider_id: String,
    pub operatory_id: String,
    pub exam_dentist_id: Option<String>,
    pub in_matching_zone: bool,
}

pub(crate) fn book_typed_in_command(
    db: &Db,
    request: &CommandRequest,
    booking: &TypedBooking,
    command_id: &str,
) -> Result<String, BookingError> {
    book_typed_in_command_with_override(db, request, booking, None, command_id)
}

pub(crate) fn book_typed_in_command_with_override(
    db: &Db,
    request: &CommandRequest,
    booking: &TypedBooking,
    reliability_override: Option<&crate::reliability::ReliabilityOverride<'_>>,
    command_id: &str,
) -> Result<String, BookingError> {
    let assembled = assemble_typed(db, booking)?;
    let prepared = prepare(db, &assembled.appointment())?;
    let appointment_id = new_ulid(db)?;
    let double_booked = create_appointment(
        db,
        request,
        command_id,
        &prepared,
        &NewRow {
            appointment_id: &appointment_id,
            chart_id: &prepared.chart_id,
            patient_id: booking.patient_id,
            office_id: booking.office_id,
            replaces_appointment_id: None,
        },
        booking.double_booking_override,
        reliability_override,
    )?;
    audit_double_booking(
        db,
        request,
        double_booked,
        &appointment_id,
        booking.patient_id,
        command_id,
    )?;
    Ok(appointment_id)
}

pub(crate) fn check_operatory_capability(
    db: &Db,
    appointment_type_id: &str,
    operatory_id: &str,
) -> Result<(), BookingError> {
    let capable = capable_operatories(db, appointment_type_id)?;
    if capable.is_empty() || capable.iter().any(|(id, _)| id == operatory_id) {
        return Ok(());
    }
    let appointment_type: String = db.conn().query_row(
        "SELECT name FROM appointment_type WHERE id = ?1",
        [appointment_type_id],
        |row| row.get(0),
    )?;
    let operatories = capable.into_iter().map(|(_, name)| name).collect();
    Err(BookingError::OperatoryNotCapable {
        appointment_type,
        operatories,
    })
}

pub(crate) fn online_openings_for_type(
    db: &Db,
    office_id: &str,
    appointment_type_id: &str,
    minutes: i64,
    from: NaiveDate,
    through: NaiveDate,
    provider_id: Option<&str>,
) -> Result<Vec<OnlineCandidateOpening>, BookingError> {
    if minutes <= 0 {
        return Err(BookingError::VisitTooShort);
    }
    if from > through {
        return Err(BookingError::InvalidSearch);
    }
    office_practice(db, office_id)?;
    let catalog = load_catalog(db, appointment_type_id)?;
    let mut found = Vec::new();
    for on in from.iter_days().take_while(|day| *day <= through) {
        let providers = active_providers(db, office_id, on, catalog.provider_role)?;
        let provider_ids: Vec<String> = match provider_id {
            Some(wanted) => providers
                .iter()
                .filter(|provider| provider.id == wanted)
                .map(|provider| provider.id.clone())
                .collect(),
            None => providers
                .iter()
                .map(|provider| provider.id.clone())
                .collect(),
        };
        if provider_ids.is_empty() {
            continue;
        }
        let chairs = capable_chairs(db, appointment_type_id, chairs_on(db, office_id, on)?)?;
        if chairs.is_empty() {
            continue;
        }
        let (exam_minutes, dentist_ids) = match catalog.exam_minutes {
            Some(exam_min) if exam_min <= minutes => {
                let dentists = active_providers(db, office_id, on, Some(ProviderRole::Dentist))?;
                (
                    Some(exam_min),
                    dentists.into_iter().map(|provider| provider.id).collect(),
                )
            }
            _ => (None, Vec::new()),
        };
        found.extend(preference_zones::intersect_openings(
            db,
            &BookingGapSearch {
                office_id,
                appointment_type_id: Some(appointment_type_id),
                from: on,
                through: on,
                visit_minutes: minutes,
                exam_minutes,
                providers: &provider_ids,
                chairs: &chairs,
                dentists: &dentist_ids,
                patient_id: None,
                except_appointment_id: None,
            },
        )?);
    }
    found.sort_by(|left, right| {
        (
            !left.in_matching_zone,
            left.starts_at,
            &left.provider_id,
            &left.operatory_id,
        )
            .cmp(&(
                !right.in_matching_zone,
                right.starts_at,
                &right.provider_id,
                &right.operatory_id,
            ))
    });
    let mut slots = Vec::with_capacity(found.len());
    for opening in found {
        slots.push(OnlineCandidateOpening {
            starts_at: opening.starts_at,
            starts_local: local_time::format_office_local(db, office_id, opening.starts_at)
                .map_err(BookingError::LocalTime)?,
            provider_id: opening.provider_id,
            operatory_id: opening.operatory_id,
            exam_dentist_id: opening.exam_dentist_id,
            in_matching_zone: opening.in_matching_zone,
        });
    }
    Ok(slots)
}
