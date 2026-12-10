use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use chrono::NaiveDate;
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::dates::{date_text, local_datetime_text, parse_date, parse_local_datetime};
use prakari::day_book::{self, DayBookError};
use prakari::db::Db;
use prakari::local_time::ZoneError;
use prakari::schedule::{
    self, BookingError, BookingOpeningsQuery, BookingProviderQuery, ExamDentistChoice,
    ProviderChoice, ProviderShift, RecallOpeningsQuery, ReservationConflict, ShiftReason,
    TypedBooking, TypedMove,
};
use prakari::sha256::sha256_hex;
use serde::{Deserialize, Serialize};

use super::{
    ApiError, AppState, Authenticated, OfficeQuery, Params, ReplacementVisit, payload_hash, refusal,
};
use crate::payload::{
    BookAppointmentRequest, BookedAppointmentPayload, BookingAppointmentTypePayload,
    BookingOpeningsPayload, BookingProvidersPayload, CancelReasonPayload, ChangeInitiatorPayload,
    DayBookPayload, GapCandidatePayload, MonthOpeningsPayload, MoveCheckPayload,
    RebookAppointmentRequest, ReliabilityOverrideRequest, RescheduleAppointmentRequest,
    ReservationConflictPayload, ShiftProviderDayRequest, ShiftedDayPayload,
};

const RECALL_FROM: &str = "recall";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DayBookQuery {
    office_id: String,
    date: String,
}

fn day_book_failure(failure: DayBookError) -> ApiError {
    match failure {
        DayBookError::Command(
            CommandError::SystemUser | CommandError::UnknownUser | CommandError::Deactivated,
        ) => ApiError::Unauthenticated,
        DayBookError::Command(CommandError::Forbidden { .. }) => ApiError::Forbidden,
        DayBookError::Zone(ZoneError::UnknownOffice) => ApiError::NotFound,
        other => ApiError::internal(other),
    }
}

pub(super) async fn read_day_book(
    State(app): State<AppState>,
    caller: Authenticated,
    Params(query): Params<DayBookQuery>,
) -> Result<Json<DayBookPayload>, ApiError> {
    let date = parse_date(&query.date).ok_or(ApiError::InvalidDate)?;
    let book = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            day_book::day_book(db, &reader, &query.office_id, date)
        })
        .await
        .map_err(ApiError::internal)?
        .map_err(day_book_failure)?;
    Ok(Json(book.into()))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct GapCandidatesHttpQuery {
    office_id: String,
    date: String,
    operatory_id: String,
    start_local: String,
    duration_minutes: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct MonthOpeningsHttpQuery {
    office_id: String,
    month: String,
}

fn schedule_read_failure(failure: CommandError) -> ApiError {
    match failure {
        CommandError::SystemUser | CommandError::UnknownUser | CommandError::Deactivated => {
            ApiError::Unauthenticated
        }
        CommandError::Forbidden { .. } => ApiError::Forbidden,
        CommandError::Zone(ZoneError::UnknownOffice | ZoneError::UnknownPractice) => {
            ApiError::NotFound
        }
        CommandError::Booking(BookingError::OperatoryNotAtOffice | BookingError::UnknownOffice) => {
            ApiError::NotFound
        }
        CommandError::Booking(BookingError::LocalTime(_)) => ApiError::InvalidDate,
        CommandError::Booking(BookingError::InvalidSearch) => ApiError::InvalidQuery,
        other => ApiError::internal(other),
    }
}

fn parse_year_month(text: &str) -> Option<(i32, u32)> {
    let bytes = text.as_bytes();
    if bytes.len() != 7
        || bytes[4] != b'-'
        || !bytes[..4].iter().all(u8::is_ascii_digit)
        || !bytes[5..].iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    let year: i32 = text[..4].parse().ok()?;
    let month: u32 = text[5..].parse().ok()?;
    NaiveDate::from_ymd_opt(year, month, 1).map(|_| (year, month))
}

pub(super) async fn read_gap_candidates(
    State(app): State<AppState>,
    caller: Authenticated,
    Params(query): Params<GapCandidatesHttpQuery>,
) -> Result<Json<Vec<GapCandidatePayload>>, ApiError> {
    let office_id = query.office_id.trim().to_string();
    let operatory_id = query.operatory_id.trim().to_string();
    if office_id.is_empty() || operatory_id.is_empty() {
        return Err(ApiError::InvalidQuery);
    }
    let date = parse_date(query.date.trim()).ok_or(ApiError::InvalidDate)?;
    let duration_minutes = visit_minutes(query.duration_minutes.trim())?;
    let start_local = query.start_local.trim().to_string();
    let rows = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            day_book::matching_gap_candidates(
                db,
                &reader,
                &office_id,
                date,
                &operatory_id,
                &start_local,
                duration_minutes,
            )
        })
        .await
        .map_err(ApiError::internal)?
        .map_err(schedule_read_failure)?;
    Ok(Json(
        rows.into_iter().map(GapCandidatePayload::from).collect(),
    ))
}

pub(super) async fn read_month_openings(
    State(app): State<AppState>,
    caller: Authenticated,
    Params(query): Params<MonthOpeningsHttpQuery>,
) -> Result<Json<MonthOpeningsPayload>, ApiError> {
    let office_id = query.office_id.trim().to_string();
    if office_id.is_empty() {
        return Err(ApiError::InvalidQuery);
    }
    let month_text = query.month.trim().to_string();
    let (year, month) = parse_year_month(&month_text).ok_or(ApiError::InvalidDate)?;
    let office_for_call = office_id.clone();
    let days = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            day_book::month_open_slot_counts(db, &reader, &office_for_call, year, month)
        })
        .await
        .map_err(ApiError::internal)?
        .map_err(schedule_read_failure)?;
    Ok(Json(MonthOpeningsPayload {
        office_id,
        month: month_text,
        days: days.into_iter().map(Into::into).collect(),
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct BookingProvidersHttpQuery {
    office_id: String,
    date: String,
    appointment_type_id: String,
    patient_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct BookingOpeningsHttpQuery {
    office_id: String,
    appointment_type_id: String,
    patient_id: String,
    minutes: String,
    from: String,
    #[serde(default)]
    through: Option<String>,
    provider: String,
    #[serde(default)]
    exam_dentist: Option<String>,
    #[serde(default)]
    appointment_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct MoveCheckHttpQuery {
    starts_local: String,
    minutes: String,
    operatory_id: String,
    provider_id: String,
    #[serde(default)]
    exam_dentist_id: Option<String>,
}

const REPLACEMENT_STILL_BOOKED: &str = "The replacement visit is still booked.";

pub(super) fn booking_refusal(db: &Db, reader: &Reader, failure: BookingError) -> ApiError {
    match failure {
        BookingError::Database(failure) => ApiError::internal(failure),
        BookingError::UnknownOffice
        | BookingError::UnknownPatient
        | BookingError::UnknownAppointmentType
        | BookingError::UnknownAppointment
        | BookingError::UnknownEvent => ApiError::NotFound,
        BookingError::LocalTime(_) | BookingError::SegmentLocalTime { .. } => ApiError::InvalidDate,
        BookingError::InvalidSearch => ApiError::InvalidQuery,
        BookingError::SlotNoLongerFree { conflicts } => {
            match conflict_payloads(db, reader, conflicts) {
                Ok(conflicts) => ApiError::SlotConflict {
                    conflicts,
                    message: "That time is no longer free.".to_string(),
                    role: None,
                    override_allowed: false,
                    other_office_id: None,
                    other_office_name: None,
                    travel_minutes: None,
                    travel_required: None,
                },
                Err(failure) => failure,
            }
        }
        BookingError::ShiftMinutesInvalid => refusal(
            "shift_minutes_invalid",
            "Move the visits by 5 to 120 minutes, in steps of 5.",
        ),
        BookingError::ShiftDayPast => {
            refusal("shift_day_past", "Visits on a past day cannot be shifted.")
        }
        BookingError::ShiftBlocked {
            starts_local,
            minutes,
            reason,
        } => shift_blocked(db, reader, &starts_local, minutes, reason),
        BookingError::ExamLongerThanVisit => refusal(
            "exam_does_not_fit",
            "The dentist exam does not fit in this visit.",
        ),
        BookingError::ProviderDoesNotQualify { .. } => refusal(
            "provider_does_not_qualify",
            "That provider does not have the role this visit needs.",
        ),
        BookingError::NoRecallInterval => refusal(
            "no_recall_interval",
            "This patient has no recall interval. Set the recall plan first.",
        ),
        BookingError::VisitTooShort => refusal(
            "visit_too_short",
            "The visit length has to be longer than zero minutes.",
        ),
        BookingError::NotAvailable { .. } => {
            refusal("outside_availability", "That time is outside availability.")
        }
        BookingError::OperatoryNotCapable {
            appointment_type,
            operatories,
        } => ApiError::Refused {
            code: "operatory_not_capable",
            message: format!(
                "{appointment_type} can only be booked in {}.",
                joined_with_or(&operatories)
            ),
            visit: None,
        },
        BookingError::ExamNotOffered => refusal(
            "exam_not_offered",
            "This visit type does not include a dentist exam.",
        ),
        BookingError::OperatoryNotAtOffice => refusal(
            "operatory_not_at_office",
            "That operatory is not at this office.",
        ),
        BookingError::ResourceAlreadyReserved {
            role,
            resource_name,
            conflicts,
            overridable,
            ..
        } => {
            let message = match role {
                schedule::ReservationRole::Dentist | schedule::ReservationRole::Hygienist => {
                    format!("{resource_name} is already committed.")
                }
                schedule::ReservationRole::Operatory => {
                    format!("{resource_name} is already booked.")
                }
                schedule::ReservationRole::Patient => {
                    "This patient already has a visit at that time.".to_string()
                }
            };
            match conflict_payloads(db, reader, conflicts) {
                Ok(conflicts) => ApiError::SlotConflict {
                    conflicts,
                    message,
                    role: Some(role.into()),
                    override_allowed: overridable,
                    other_office_id: None,
                    other_office_name: None,
                    travel_minutes: None,
                    travel_required: None,
                },
                Err(failure) => failure,
            }
        }
        BookingError::ProviderBookedAtOtherOffice(conflict) => {
            let schedule::ProviderOtherOfficeConflict {
                role,
                provider_name,
                other_office_id,
                other_office_name,
                travel_minutes,
                travel_required,
                conflicts,
                ..
            } = *conflict;
            let message = if travel_required {
                format!(
                    "{provider_name} is scheduled at {other_office_name} ({travel_minutes} min inter-office travel time required)."
                )
            } else {
                format!("{provider_name} is scheduled at {other_office_name}.")
            };
            match conflict_payloads(db, reader, conflicts) {
                Ok(conflicts) => ApiError::SlotConflict {
                    conflicts,
                    message,
                    role: Some(role.into()),
                    override_allowed: !travel_required,
                    other_office_id: Some(other_office_id),
                    other_office_name: Some(other_office_name),
                    travel_minutes: Some(travel_minutes),
                    travel_required: Some(travel_required),
                },
                Err(failure) => failure,
            }
        }
        BookingError::OverrideReasonRequired => refusal(
            "override_reason_required",
            "A reason is required to override a double booking.",
        ),
        BookingError::PredeterminationRequired {
            planned_total_cents,
            threshold_cents,
            overridable,
        } => ApiError::PredeterminationRequired {
            message: format!(
                "Planned treatment ({}) exceeds the practice's {} predetermination rule. A manager override with a reason is required.",
                dollars_commas(planned_total_cents),
                dollars_commas(threshold_cents),
            ),
            planned_total_cents,
            threshold_cents,
            overridable,
        },
        BookingError::PredeterminationOverrideReasonTooShort => refusal(
            "reason_too_short",
            "Enter an override reason of at least 10 characters.",
        ),
        BookingError::ReliabilityPrimeTimeRestricted {
            effective_misses,
            restrict_threshold,
            window_months,
            release_hours,
            overridable,
        } => ApiError::ReliabilityRestricted {
            message: match release_hours {
                Some(hours) => format!(
                    "Prime-time booking restricted: patient has {effective_misses} effective missed visits in the last {window_months} months (policy limit {restrict_threshold}). Standard prime-time slots open within {hours} hours unless an override is recorded."
                ),
                None => format!(
                    "Prime-time booking restricted: patient has {effective_misses} effective missed visits in the last {window_months} months (policy limit {restrict_threshold}) unless an override is recorded."
                ),
            },
            effective_misses,
            restrict_threshold,
            window_months,
            release_hours,
            override_allowed: overridable,
        },
        BookingError::ReliabilityOverrideReasonRequired => refusal(
            "reason_required",
            "Enter a reason to override the reliability restriction.",
        ),
        BookingError::AppointmentNotToday => {
            refusal("appointment_not_today", "That visit is not today.")
        }
        BookingError::FlowStepAlreadyRecorded => refusal(
            "flow_step_already_recorded",
            "That step is already recorded.",
        ),
        BookingError::FlowOutOfOrder => refusal("flow_out_of_order", "That step is out of order."),
        BookingError::AppointmentAlreadyClosed => refusal(
            "appointment_already_closed",
            "That visit is already closed.",
        ),
        BookingError::NoShowAfterVisitStarted => refusal(
            "no_show_after_visit_started",
            "A no-show cannot be marked after the visit has started.",
        ),
        BookingError::CancelAfterCheckOut => refusal(
            "cancel_after_check_out",
            "A visit cannot be cancelled after check-out.",
        ),
        BookingError::AppointmentNotScheduled => refusal(
            "appointment_not_scheduled",
            "That visit is not on the schedule.",
        ),
        BookingError::AppointmentCompleted => {
            refusal("appointment_completed", "That visit is already completed.")
        }
        BookingError::ReplacementStillBooked { appointment_id } => {
            replacement_refusal(db, reader, &appointment_id)
        }
        BookingError::EventNotUndoable => {
            refusal("event_not_undoable", "That event cannot be undone.")
        }
        BookingError::EventAlreadyUndone => {
            refusal("event_already_undone", "That event is already undone.")
        }
        BookingError::NotTheLatestEvent => refusal(
            "not_the_latest_event",
            "Only the latest event can be undone.",
        ),
        BookingError::UndoByAnotherUser => refusal(
            "undo_by_another_user",
            "Only the person who recorded that event can undo it.",
        ),
        BookingError::UndoNotOnEventDay => refusal(
            "undo_not_on_event_day",
            "That event can only be undone on the day it was recorded.",
        ),
        BookingError::AlreadyReplaced => {
            refusal("already_replaced", "That visit has already been rebooked.")
        }
        BookingError::NoVisitType => refusal(
            "no_visit_type",
            "This visit has no visit type, so it can't be rebooked; book a new visit instead.",
        ),
        BookingError::NoVisitTypeToReschedule => refusal(
            "no_visit_type_to_reschedule",
            "This visit has no visit type, so it can't be rescheduled; book a new visit instead.",
        ),
        BookingError::VisitAlreadyBooked => {
            refusal("visit_already_booked", "That visit is already booked.")
        }
        BookingError::SegmentOutsideVisit { .. } => refusal(
            "segment_outside_visit",
            "A provider's time has to fall inside the visit.",
        ),
        BookingError::UnknownProvider { .. } => {
            refusal("unknown_provider", "That provider is not known.")
        }
        BookingError::ProviderNotAtOffice { .. } => refusal(
            "provider_not_at_office",
            "That provider does not work at this office.",
        ),
        BookingError::UnknownPlanItem | BookingError::ItemOnAnotherChart => {
            refusal("unknown_plan_item", "That plan item is not known.")
        }
        BookingError::DepositRequired { required_cents } => ApiError::Refused {
            code: "deposit_required",
            message: format!(
                "Collect the ${}.{:02} deposit before holding this appointment.",
                required_cents / 100,
                (required_cents % 100).abs(),
            ),
            visit: None,
        },
    }
}

fn dollars_commas(cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    let magnitude = cents.unsigned_abs();
    let whole = (magnitude / 100).to_string();
    let mut grouped = String::with_capacity(whole.len() + whole.len() / 3);
    for (index, ch) in whole.chars().enumerate() {
        let remaining = whole.len() - index;
        if index > 0 && remaining.is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    format!("{sign}${grouped}.{:02}", magnitude % 100)
}

fn clock_text(local: &str) -> String {
    parse_local_datetime(local)
        .map(|moment| moment.format("%H:%M").to_string())
        .unwrap_or_else(|| local.to_string())
}

fn reason_text(db: &Db, reader: &Reader, reason: ShiftReason) -> Result<String, ApiError> {
    match reason {
        ShiftReason::Taken {
            resource_name,
            at_local,
        } => Ok(format!(
            "{resource_name} is taken at {}",
            clock_text(&at_local)
        )),
        ShiftReason::Unavailable {
            resource_name,
            from_local,
            to_local,
        } => Ok(format!(
            "{resource_name} is not available from {} to {}",
            clock_text(&from_local),
            clock_text(&to_local)
        )),
        ShiftReason::PatientBusy { at_local } => Ok(format!(
            "the patient has another visit at {}",
            clock_text(&at_local)
        )),
        ShiftReason::AfterMidnight => Ok("it would end after midnight".to_string()),
        ShiftReason::Refused(cause) => match booking_refusal(db, reader, *cause) {
            ApiError::Refused { message, .. } | ApiError::SlotConflict { message, .. } => {
                Ok(message.trim_end_matches('.').to_string())
            }
            other => Err(other),
        },
    }
}

fn shift_blocked(
    db: &Db,
    reader: &Reader,
    starts_local: &str,
    minutes: i64,
    reason: ShiftReason,
) -> ApiError {
    match reason_text(db, reader, reason) {
        Ok(reason) => refused_with(
            "shift_blocked",
            format!(
                "The {} visit cannot move {minutes} minutes: {reason}. Nothing was moved.",
                clock_text(starts_local)
            ),
        ),
        Err(failure) => failure,
    }
}

fn refused_with(code: &'static str, message: String) -> ApiError {
    ApiError::Refused {
        code,
        message,
        visit: None,
    }
}

fn joined_with_or(names: &[String]) -> String {
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
        Some((only, _)) => only.clone(),
        None => String::new(),
    }
}

fn conflict_payloads(
    db: &Db,
    reader: &Reader,
    conflicts: Vec<ReservationConflict>,
) -> Result<Vec<ReservationConflictPayload>, ApiError> {
    let ids: Vec<String> = conflicts
        .iter()
        .filter_map(|conflict| conflict.appointment_id.clone())
        .collect();
    let labels = visit_labels(db, reader, &ids)?;
    Ok(conflicts
        .into_iter()
        .map(|conflict| {
            let label = conflict
                .appointment_id
                .as_ref()
                .and_then(|id| labels.iter().find(|label| label.appointment_id == *id));
            ReservationConflictPayload {
                role: conflict.role.into(),
                appointment_id: conflict.appointment_id,
                patient_name: label.map(|label| label.patient_name.clone()),
                starts_local: label.map(|label| local_datetime_text(label.starts_local)),
                ends_local: label.map(|label| local_datetime_text(label.ends_local)),
                office_id: label.map(|label| label.office_id.clone()),
            }
        })
        .collect())
}

fn visit_labels(
    db: &Db,
    reader: &Reader,
    appointment_ids: &[String],
) -> Result<Vec<day_book::AppointmentLabel>, ApiError> {
    match day_book::appointment_labels(db, reader, appointment_ids) {
        Ok(labels) => Ok(labels),
        Err(CommandError::Forbidden { .. }) => Ok(Vec::new()),
        Err(failure) => Err(booking_failure(db, reader, failure)),
    }
}

fn replacement_refusal(db: &Db, reader: &Reader, appointment_id: &str) -> ApiError {
    let labels = match visit_labels(db, reader, &[appointment_id.to_string()]) {
        Ok(labels) => labels,
        Err(failure) => return failure,
    };
    let Some(label) = labels.first() else {
        return refusal("replacement_still_booked", REPLACEMENT_STILL_BOOKED);
    };
    ApiError::Refused {
        code: "replacement_still_booked",
        message: REPLACEMENT_STILL_BOOKED.to_string(),
        visit: Some(ReplacementVisit {
            date: date_text(label.starts_local.date()),
            starts_local: local_datetime_text(label.starts_local),
            ends_local: local_datetime_text(label.ends_local),
        }),
    }
}

pub(super) fn booking_failure(db: &Db, reader: &Reader, failure: CommandError) -> ApiError {
    match failure {
        CommandError::SystemUser | CommandError::UnknownUser | CommandError::Deactivated => {
            ApiError::Unauthenticated
        }
        CommandError::Forbidden { .. } => ApiError::Forbidden,
        CommandError::IdempotencyKeyReused { .. } => ApiError::Conflict("idempotency_key_reused"),
        CommandError::OfflineClockSkewExceeded {
            office_pc_id,
            skew_ms,
            limit_ms,
        } => ApiError::offline_clock_skew_exceeded(office_pc_id, skew_ms, limit_ms),
        CommandError::Booking(failure) => booking_refusal(db, reader, failure),
        other => ApiError::internal(other),
    }
}

fn provider_choice(text: &str) -> Result<ProviderChoice<'_>, ApiError> {
    match text {
        "" => Err(ApiError::InvalidQuery),
        "preferred" => Ok(ProviderChoice::Preferred),
        "first_available" => Ok(ProviderChoice::FirstAvailable),
        id => Ok(ProviderChoice::Provider(id)),
    }
}

fn exam_dentist_choice(text: Option<&str>) -> Result<ExamDentistChoice<'_>, ApiError> {
    match text {
        None => Ok(ExamDentistChoice::Preferred),
        Some("") => Err(ApiError::InvalidQuery),
        Some("preferred") => Ok(ExamDentistChoice::Preferred),
        Some("first_available") => Ok(ExamDentistChoice::FirstAvailable),
        Some("none") => Ok(ExamDentistChoice::None),
        Some(id) => Ok(ExamDentistChoice::Dentist(id)),
    }
}

fn opening_window(
    query: &BookingOpeningsHttpQuery,
) -> Result<Option<(NaiveDate, NaiveDate)>, ApiError> {
    match (query.from.as_str(), query.through.as_deref()) {
        (RECALL_FROM, None) => Ok(None),
        (_, None) => Err(ApiError::InvalidQuery),
        (from, Some(through)) => {
            let from = parse_date(from).ok_or(ApiError::InvalidDate)?;
            let through = parse_date(through).ok_or(ApiError::InvalidDate)?;
            Ok(Some((from, through)))
        }
    }
}

fn visit_minutes(text: &str) -> Result<i64, ApiError> {
    text.parse::<i64>().map_err(|_| ApiError::InvalidQuery)
}

pub(super) async fn list_appointment_types(
    State(app): State<AppState>,
    caller: Authenticated,
    Params(query): Params<OfficeQuery>,
) -> Result<Json<Vec<BookingAppointmentTypePayload>>, ApiError> {
    let types = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            schedule::appointment_types(db, &reader, &query.office_id)
                .map(|types| types.into_iter().map(Into::into).collect())
                .map_err(|failure| booking_failure(db, &reader, failure))
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(types))
}

pub(super) async fn read_booking_providers(
    State(app): State<AppState>,
    caller: Authenticated,
    Params(query): Params<BookingProvidersHttpQuery>,
) -> Result<Json<BookingProvidersPayload>, ApiError> {
    let on = parse_date(&query.date).ok_or(ApiError::InvalidDate)?;
    let listed = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            let providers = BookingProviderQuery {
                office_id: &query.office_id,
                on,
                appointment_type_id: &query.appointment_type_id,
                patient_id: &query.patient_id,
            };
            schedule::booking_providers(db, &reader, &providers)
                .map(BookingProvidersPayload::from)
                .map_err(|failure| booking_failure(db, &reader, failure))
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(listed))
}

pub(super) async fn read_booking_openings(
    State(app): State<AppState>,
    caller: Authenticated,
    Params(query): Params<BookingOpeningsHttpQuery>,
) -> Result<Json<BookingOpeningsPayload>, ApiError> {
    let window = opening_window(&query)?;
    let minutes = visit_minutes(&query.minutes)?;
    let openings = app
        .store
        .call(move |db| {
            let provider = provider_choice(&query.provider)?;
            let exam_dentist = exam_dentist_choice(query.exam_dentist.as_deref())?;
            let reader = Reader {
                user_id: &caller.user_id,
            };
            let Some((from, through)) = window else {
                let recall = RecallOpeningsQuery {
                    office_id: &query.office_id,
                    appointment_type_id: &query.appointment_type_id,
                    patient_id: &query.patient_id,
                    minutes,
                    provider,
                    exam_dentist,
                };
                return schedule::recall_openings(db, &reader, &recall)
                    .map(BookingOpeningsPayload::from)
                    .map_err(|failure| booking_failure(db, &reader, failure));
            };
            let search = BookingOpeningsQuery {
                office_id: &query.office_id,
                appointment_type_id: &query.appointment_type_id,
                patient_id: &query.patient_id,
                minutes,
                from,
                through,
                provider,
                exam_dentist,
                except_appointment_id: query.appointment_id.as_deref(),
            };
            schedule::booking_openings(db, &reader, &search)
                .map(BookingOpeningsPayload::from)
                .map_err(|failure| booking_failure(db, &reader, failure))
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(openings))
}

#[derive(Serialize)]
struct CanonicalBooking<'a> {
    patient_id: &'a str,
    office_id: &'a str,
    appointment_type_id: &'a str,
    starts_local: &'a str,
    minutes: i64,
    operatory_id: &'a str,
    provider_id: &'a str,
    exam_dentist_id: Option<&'a str>,
    double_booking_override: Option<&'a str>,
    plan_item_ids: &'a [String],
    predetermination_override_reason: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reliability_override: Option<&'a ReliabilityOverrideRequest>,
}

#[derive(Serialize)]
struct CanonicalReschedule<'a> {
    appointment_id: &'a str,
    starts_local: &'a str,
    minutes: i64,
    operatory_id: &'a str,
    provider_id: &'a str,
    exam_dentist_id: Option<&'a str>,
    double_booking_override: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<CancelReasonPayload>,
    #[serde(skip_serializing_if = "Option::is_none")]
    initiator: Option<ChangeInitiatorPayload>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reliability_override: Option<&'a ReliabilityOverrideRequest>,
}

fn reschedule_request_hash(
    appointment_id: &str,
    body: &RescheduleAppointmentRequest,
) -> Result<String, ApiError> {
    let canonical = CanonicalReschedule {
        appointment_id,
        starts_local: &body.starts_local,
        minutes: body.minutes,
        operatory_id: &body.operatory_id,
        provider_id: &body.provider_id,
        exam_dentist_id: body.exam_dentist_id.as_deref(),
        double_booking_override: body.double_booking_override.as_deref(),
        reason: body.reason,
        initiator: body.initiator,
        reliability_override: body.reliability_override.as_ref(),
    };
    let text = serde_json::to_string(&canonical).map_err(ApiError::internal)?;
    Ok(sha256_hex(text.as_bytes()))
}

pub(super) async fn post_reschedule(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(appointment_id): Path<String>,
    body: Result<Json<RescheduleAppointmentRequest>, JsonRejection>,
) -> Result<Json<BookedAppointmentPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let booked = app
        .store
        .call(move |db| {
            let reader = Reader { user_id: &user_id };
            let request_hash = reschedule_request_hash(&appointment_id, &body)?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            let move_to = TypedMove {
                starts_local: &body.starts_local,
                minutes: body.minutes,
                operatory_id: &body.operatory_id,
                provider_id: &body.provider_id,
                exam_dentist_id: body.exam_dentist_id.as_deref(),
                double_booking_override: body.double_booking_override.as_deref(),
            };
            let reliability_override = body
                .reliability_override
                .as_ref()
                .map(ReliabilityOverrideRequest::as_domain);
            schedule::reschedule_typed_with_options(
                db,
                &request,
                &appointment_id,
                &move_to,
                body.reason.map(Into::into),
                body.initiator.map(Into::into),
                reliability_override.as_ref(),
            )
            .map(BookedAppointmentPayload::from)
            .map_err(|failure| booking_failure(db, &reader, failure))
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(booked))
}

pub(super) async fn post_shift(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(appointment_id): Path<String>,
    body: Result<Json<ShiftProviderDayRequest>, JsonRejection>,
) -> Result<Json<ShiftedDayPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let shifted = app
        .store
        .call(move |db| {
            let reader = Reader { user_id: &user_id };
            let request_hash = payload_hash(&(&appointment_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            let shift = ProviderShift {
                minutes: body.minutes,
                until_local: body.until_local.as_deref(),
            };
            schedule::shift_provider_day(db, &request, &appointment_id, &shift)
                .map(ShiftedDayPayload::from)
                .map_err(|failure| booking_failure(db, &reader, failure))
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(shifted))
}

fn rebook_request_hash(
    appointment_id: &str,
    body: &RebookAppointmentRequest,
) -> Result<String, ApiError> {
    let canonical = CanonicalReschedule {
        appointment_id,
        starts_local: &body.starts_local,
        minutes: body.minutes,
        operatory_id: &body.operatory_id,
        provider_id: &body.provider_id,
        exam_dentist_id: body.exam_dentist_id.as_deref(),
        double_booking_override: body.double_booking_override.as_deref(),
        reason: None,
        initiator: None,
        reliability_override: body.reliability_override.as_ref(),
    };
    let text = serde_json::to_string(&canonical).map_err(ApiError::internal)?;
    Ok(sha256_hex(format!("rebook\n{text}").as_bytes()))
}

pub(super) async fn post_rebook(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(appointment_id): Path<String>,
    body: Result<Json<RebookAppointmentRequest>, JsonRejection>,
) -> Result<Json<BookedAppointmentPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let booked = app
        .store
        .call(move |db| {
            let reader = Reader { user_id: &user_id };
            let request_hash = rebook_request_hash(&appointment_id, &body)?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            let placement = TypedMove {
                starts_local: &body.starts_local,
                minutes: body.minutes,
                operatory_id: &body.operatory_id,
                provider_id: &body.provider_id,
                exam_dentist_id: body.exam_dentist_id.as_deref(),
                double_booking_override: body.double_booking_override.as_deref(),
            };
            let reliability_override = body
                .reliability_override
                .as_ref()
                .map(ReliabilityOverrideRequest::as_domain);
            schedule::rebook_typed_with_override(
                db,
                &request,
                &appointment_id,
                &placement,
                reliability_override.as_ref(),
            )
            .map(BookedAppointmentPayload::from)
            .map_err(|failure| booking_failure(db, &reader, failure))
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(booked))
}

pub(super) async fn read_move_check(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(appointment_id): Path<String>,
    Params(query): Params<MoveCheckHttpQuery>,
) -> Result<Json<MoveCheckPayload>, ApiError> {
    let minutes = visit_minutes(&query.minutes)?;
    app.store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            let move_to = TypedMove {
                starts_local: &query.starts_local,
                minutes,
                operatory_id: &query.operatory_id,
                provider_id: &query.provider_id,
                exam_dentist_id: query.exam_dentist_id.as_deref(),
                double_booking_override: None,
            };
            schedule::check_move(db, &reader, &appointment_id, &move_to)
                .map(|()| MoveCheckPayload { free: true })
                .map_err(|failure| booking_failure(db, &reader, failure))
        })
        .await
        .map_err(ApiError::internal)?
        .map(Json)
}

fn booking_request_hash(body: &BookAppointmentRequest) -> Result<String, ApiError> {
    let canonical = CanonicalBooking {
        patient_id: &body.patient_id,
        office_id: &body.office_id,
        appointment_type_id: &body.appointment_type_id,
        starts_local: &body.starts_local,
        minutes: body.minutes,
        operatory_id: &body.operatory_id,
        provider_id: &body.provider_id,
        exam_dentist_id: body.exam_dentist_id.as_deref(),
        double_booking_override: body.double_booking_override.as_deref(),
        plan_item_ids: body.plan_item_ids.as_deref().unwrap_or(&[]),
        predetermination_override_reason: body.predetermination_override_reason.as_deref(),
        reliability_override: body.reliability_override.as_ref(),
    };
    let text = serde_json::to_string(&canonical).map_err(ApiError::internal)?;
    Ok(sha256_hex(text.as_bytes()))
}

pub(super) async fn post_appointment(
    State(app): State<AppState>,
    caller: Authenticated,
    body: Result<Json<BookAppointmentRequest>, JsonRejection>,
) -> Result<Json<BookedAppointmentPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let booked = app
        .store
        .call(move |db| {
            let reader = Reader { user_id: &user_id };
            let request_hash = booking_request_hash(&body)?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            let booking = TypedBooking {
                patient_id: &body.patient_id,
                office_id: &body.office_id,
                appointment_type_id: &body.appointment_type_id,
                starts_local: &body.starts_local,
                minutes: body.minutes,
                operatory_id: &body.operatory_id,
                provider_id: &body.provider_id,
                exam_dentist_id: body.exam_dentist_id.as_deref(),
                double_booking_override: body.double_booking_override.as_deref(),
            };
            let plan_item_ids = body.plan_item_ids.clone().unwrap_or_default();
            let reliability_override = body
                .reliability_override
                .as_ref()
                .map(ReliabilityOverrideRequest::as_domain);
            schedule::book_typed_with_overrides(
                db,
                &request,
                &booking,
                &plan_item_ids,
                body.predetermination_override_reason.as_deref(),
                reliability_override.as_ref(),
            )
            .map(BookedAppointmentPayload::from)
            .map_err(|failure| booking_failure(db, &reader, failure))
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(booked))
}

#[cfg(test)]
mod booking_refusal_tests {
    use super::*;
    use axum::body::to_bytes;
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use prakari::db::Clock;
    use serde_json::{Value, json};

    async fn assert_refusal(failure: BookingError, code: &str, message: &str) {
        let db = Db::create_prakari_in_memory(Clock::System).unwrap();
        let reader = Reader { user_id: "reader" };
        let response = booking_refusal(&db, &reader, failure).into_response();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["error"], code);
        assert_eq!(body["message"], message);
    }

    #[tokio::test]
    async fn every_visit_refusal_without_a_route_path_returns_its_code_and_staff_sentence() {
        let role = schedule::ReservationRole::Hygienist;
        assert_refusal(
            BookingError::AlreadyReplaced,
            "already_replaced",
            "That visit has already been rebooked.",
        )
        .await;
        assert_refusal(
            BookingError::NoVisitType,
            "no_visit_type",
            "This visit has no visit type, so it can't be rebooked; book a new visit instead.",
        )
        .await;
        assert_refusal(
            BookingError::NoVisitTypeToReschedule,
            "no_visit_type_to_reschedule",
            "This visit has no visit type, so it can't be rescheduled; book a new visit instead.",
        )
        .await;
        assert_refusal(
            BookingError::VisitAlreadyBooked,
            "visit_already_booked",
            "That visit is already booked.",
        )
        .await;
        assert_refusal(
            BookingError::SegmentOutsideVisit { role },
            "segment_outside_visit",
            "A provider's time has to fall inside the visit.",
        )
        .await;
        assert_refusal(
            BookingError::OperatoryNotCapable {
                appointment_type: "Surgical extraction".to_string(),
                operatories: vec!["Op 6".to_string()],
            },
            "operatory_not_capable",
            "Surgical extraction can only be booked in Op 6.",
        )
        .await;
        assert_refusal(
            BookingError::OperatoryNotCapable {
                appointment_type: "Surgical extraction".to_string(),
                operatories: vec!["Op 2".to_string(), "Op 6".to_string()],
            },
            "operatory_not_capable",
            "Surgical extraction can only be booked in Op 2 or Op 6.",
        )
        .await;
        assert_refusal(
            BookingError::OperatoryNotCapable {
                appointment_type: "Surgical extraction".to_string(),
                operatories: vec!["Op 1".to_string(), "Op 2".to_string(), "Op 6".to_string()],
            },
            "operatory_not_capable",
            "Surgical extraction can only be booked in Op 1, Op 2 or Op 6.",
        )
        .await;
        assert_refusal(
            BookingError::UnknownProvider { role },
            "unknown_provider",
            "That provider is not known.",
        )
        .await;
        assert_refusal(
            BookingError::ProviderNotAtOffice { role },
            "provider_not_at_office",
            "That provider does not work at this office.",
        )
        .await;
        assert_refusal(
            BookingError::ShiftMinutesInvalid,
            "shift_minutes_invalid",
            "Move the visits by 5 to 120 minutes, in steps of 5.",
        )
        .await;
        assert_refusal(
            BookingError::ShiftDayPast,
            "shift_day_past",
            "Visits on a past day cannot be shifted.",
        )
        .await;
        assert_refusal(
            BookingError::ShiftBlocked {
                starts_local: "2031-06-12T11:30:00".to_string(),
                minutes: 25,
                reason: schedule::ShiftReason::Taken {
                    resource_name: "Op 2".to_string(),
                    at_local: "2031-06-12T11:55:00".to_string(),
                },
            },
            "shift_blocked",
            "The 11:30 visit cannot move 25 minutes: Op 2 is taken at 11:55. Nothing was moved.",
        )
        .await;
        assert_refusal(
            BookingError::ShiftBlocked {
                starts_local: "2031-06-12T11:30:00".to_string(),
                minutes: 25,
                reason: schedule::ShiftReason::PatientBusy {
                    at_local: "2031-06-12T10:30:00".to_string(),
                },
            },
            "shift_blocked",
            "The 11:30 visit cannot move 25 minutes: the patient has another visit at 10:30. Nothing was moved.",
        )
        .await;
        assert_refusal(
            BookingError::ShiftBlocked {
                starts_local: "2031-06-12T11:30:00".to_string(),
                minutes: 25,
                reason: schedule::ShiftReason::Unavailable {
                    resource_name: "Op 1".to_string(),
                    from_local: "2031-06-12T11:55:00".to_string(),
                    to_local: "2031-06-12T12:25:00".to_string(),
                },
            },
            "shift_blocked",
            "The 11:30 visit cannot move 25 minutes: Op 1 is not available from 11:55 to 12:25. Nothing was moved.",
        )
        .await;
        assert_refusal(
            BookingError::ShiftBlocked {
                starts_local: "2031-06-12T11:30:00".to_string(),
                minutes: 25,
                reason: schedule::ShiftReason::AfterMidnight,
            },
            "shift_blocked",
            "The 11:30 visit cannot move 25 minutes: it would end after midnight. Nothing was moved.",
        )
        .await;
        assert_refusal(
            BookingError::ShiftBlocked {
                starts_local: "2031-06-12T11:30:00".to_string(),
                minutes: 25,
                reason: schedule::ShiftReason::Refused(Box::new(BookingError::NotAvailable { role })),
            },
            "shift_blocked",
            "The 11:30 visit cannot move 25 minutes: That time is outside availability. Nothing was moved.",
        )
        .await;
        assert_refusal(
            BookingError::PredeterminationOverrideReasonTooShort,
            "reason_too_short",
            "Enter an override reason of at least 10 characters.",
        )
        .await;
        let db = Db::create_prakari_in_memory(Clock::System).unwrap();
        let reader = Reader { user_id: "reader" };
        let predet_required = booking_failure(
            &db,
            &reader,
            CommandError::Booking(BookingError::PredeterminationRequired {
                planned_total_cents: 1_840_000,
                threshold_cents: 50_000,
                overridable: true,
            }),
        )
        .into_response();
        assert_eq!(predet_required.status(), StatusCode::CONFLICT);
        let predet_body = to_bytes(predet_required.into_body(), usize::MAX)
            .await
            .unwrap();
        let predet_body: Value = serde_json::from_slice(&predet_body).unwrap();
        assert_eq!(
            predet_body,
            json!({
                "error": "predetermination_required",
                "message": "Planned treatment ($18,400.00) exceeds the practice's $500.00 predetermination rule. A manager override with a reason is required.",
                "planned_total_cents": 1_840_000,
                "threshold_cents": 50_000,
                "overridable": true,
            })
        );
        let rel_restricted = booking_failure(
            &db,
            &reader,
            CommandError::Booking(BookingError::ReliabilityPrimeTimeRestricted {
                effective_misses: 3,
                restrict_threshold: 3,
                window_months: 24,
                release_hours: Some(24),
                overridable: true,
            }),
        )
        .into_response();
        assert_eq!(rel_restricted.status(), StatusCode::CONFLICT);
        let rel_body: Value = serde_json::from_slice(
            &to_bytes(rel_restricted.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            rel_body["error"],
            json!("reliability_prime_time_restricted")
        );
        assert_eq!(rel_body["effective_misses"], json!(3));
        assert_eq!(rel_body["restrict_threshold"], json!(3));
        assert_eq!(rel_body["window_months"], json!(24));
        assert_eq!(rel_body["release_hours"], json!(24));
        assert_eq!(rel_body["overridable"], json!(true));
        assert_refusal(
            BookingError::ReliabilityOverrideReasonRequired,
            "reason_required",
            "Enter a reason to override the reliability restriction.",
        )
        .await;
    }
}
