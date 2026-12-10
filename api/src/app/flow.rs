use axum::Json;
use axum::body::Bytes;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, header};
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::day_book::{self};
use prakari::db::Db;
use prakari::ids::new_ulid;
use prakari::reliability::{self, ReliabilityError};
use prakari::schedule::{self};
use prakari::sha256::sha256_hex;
use serde::Deserialize;

use super::booking::booking_refusal;
use super::{ApiError, AppState, Authenticated, chart_read_failure, payload_hash, refusal};
use crate::payload::{
    self, FlowEventPayload, PatientReliabilityPayload, ReliabilityExcusePayload,
    ReliabilityExcuseRequest, UndoAppointmentEventRequest,
};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PatientReliabilityQuery {
    #[serde(default)]
    office_id: Option<String>,
}

fn reliability_failure(err: ReliabilityError) -> ApiError {
    match err {
        ReliabilityError::UnknownEvent | ReliabilityError::UnknownPatient => ApiError::NotFound,
        ReliabilityError::EventNotExcusable => refusal(
            "event_not_excusable",
            "Only live cancelled or no-show events can be excused.",
        ),
        ReliabilityError::BlankReason => refusal(
            "reason_required",
            "Enter a reason to excuse or un-excuse an event.",
        ),
        ReliabilityError::BlankOverrideReason => refusal(
            "reason_required",
            "Enter a reason to override the reliability restriction.",
        ),
        ReliabilityError::InvalidPolicy(message) => refusal("invalid_reliability_policy", message),
        other => ApiError::internal(other),
    }
}

fn flow_failure(db: &Db, reader: &Reader, failure: CommandError) -> ApiError {
    match failure {
        CommandError::SystemUser | CommandError::UnknownUser | CommandError::Deactivated => {
            ApiError::Unauthenticated
        }
        CommandError::Forbidden { .. } => ApiError::Forbidden,
        CommandError::OfflineClockSkewExceeded {
            office_pc_id,
            skew_ms,
            limit_ms,
        } => ApiError::offline_clock_skew_exceeded(office_pc_id, skew_ms, limit_ms),
        CommandError::Booking(failure) => booking_refusal(db, reader, failure),
        CommandError::Reliability(failure) => reliability_failure(failure),
        other => ApiError::internal(other),
    }
}

async fn post_flow(
    app: AppState,
    caller: Authenticated,
    appointment_id: String,
    operation: &'static str,
    run: fn(&Db, &CommandRequest, &str) -> Result<String, CommandError>,
) -> Result<Json<FlowEventPayload>, ApiError> {
    let event_id = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            let key = new_ulid(db).map_err(ApiError::internal)?;
            let request_hash = sha256_hex(format!("{operation}\n{appointment_id}").as_bytes());
            let request = CommandRequest {
                user_id: &caller.user_id,
                idempotency_key: &key,
                request_hash: &request_hash,
            };
            run(db, &request, &appointment_id).map_err(|failure| flow_failure(db, &reader, failure))
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(FlowEventPayload { event_id }))
}

pub(super) async fn mark_arrived(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(appointment_id): Path<String>,
) -> Result<Json<FlowEventPayload>, ApiError> {
    post_flow(
        app,
        caller,
        appointment_id,
        "mark_arrived",
        schedule::mark_arrived,
    )
    .await
}

pub(super) async fn seat_patient(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(appointment_id): Path<String>,
) -> Result<Json<FlowEventPayload>, ApiError> {
    post_flow(
        app,
        caller,
        appointment_id,
        "seat_patient",
        schedule::seat_patient,
    )
    .await
}

pub(super) async fn check_out(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(appointment_id): Path<String>,
) -> Result<Json<FlowEventPayload>, ApiError> {
    post_flow(
        app,
        caller,
        appointment_id,
        "check_out",
        schedule::check_out,
    )
    .await
}

pub(super) async fn confirm_appointment(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(appointment_id): Path<String>,
) -> Result<Json<FlowEventPayload>, ApiError> {
    post_flow(
        app,
        caller,
        appointment_id,
        "confirm_appointment",
        schedule::confirm_appointment,
    )
    .await
}

pub(super) async fn leave_message(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(appointment_id): Path<String>,
) -> Result<Json<FlowEventPayload>, ApiError> {
    post_flow(
        app,
        caller,
        appointment_id,
        "leave_message",
        schedule::leave_message,
    )
    .await
}

pub(super) async fn mark_no_show(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(appointment_id): Path<String>,
) -> Result<Json<FlowEventPayload>, ApiError> {
    post_flow(
        app,
        caller,
        appointment_id,
        "mark_no_show",
        schedule::mark_no_show,
    )
    .await
}

pub(super) async fn cancel_appointment(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(appointment_id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<payload::CancelAppointmentPayload>, ApiError> {
    let reason = cancel_reason(&headers, &body)?;
    let cancelled = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            let key = new_ulid(db).map_err(ApiError::internal)?;
            let request_hash = cancel_request_hash(&appointment_id, reason);
            let request = CommandRequest {
                user_id: &caller.user_id,
                idempotency_key: &key,
                request_hash: &request_hash,
            };
            let detail = schedule::cancel_appointment_detail(db, &request, &appointment_id, reason)
                .map_err(|failure| flow_failure(db, &reader, failure))?;
            Ok(payload::CancelAppointmentPayload::from(detail))
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(cancelled))
}

fn cancel_request_hash(appointment_id: &str, reason: Option<schedule::CancelReason>) -> String {
    match reason {
        Some(reason) => sha256_hex(
            format!("cancel_appointment\n{appointment_id}\n{}", reason.as_str()).as_bytes(),
        ),
        None => sha256_hex(format!("cancel_appointment\n{appointment_id}").as_bytes()),
    }
}

fn cancel_reason(
    headers: &HeaderMap,
    body: &[u8],
) -> Result<Option<schedule::CancelReason>, ApiError> {
    if body.is_empty() {
        return Ok(None);
    }
    if !json_content_type(headers) {
        return Err(ApiError::MalformedBody);
    }
    let parsed: payload::CancelAppointmentRequest =
        serde_json::from_slice(body).map_err(|_| ApiError::MalformedBody)?;
    Ok(parsed.reason.map(schedule::CancelReason::from))
}

fn json_content_type(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("application/json"))
}

pub(super) async fn undo_appointment_event(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(appointment_id): Path<String>,
    body: Result<Json<UndoAppointmentEventRequest>, JsonRejection>,
) -> Result<Json<FlowEventPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    let event_id = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            let key = new_ulid(db).map_err(ApiError::internal)?;
            let operation = "undo_appointment_event";
            let named = body.event_id.as_str();
            let request_hash =
                sha256_hex(format!("{operation}\n{appointment_id}\n{named}").as_bytes());
            let request = CommandRequest {
                user_id: &caller.user_id,
                idempotency_key: &key,
                request_hash: &request_hash,
            };
            schedule::undo_appointment_event(db, &request, &appointment_id, named)
                .map_err(|failure| flow_failure(db, &reader, failure))
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(FlowEventPayload { event_id }))
}

pub(super) async fn read_todays_visit(
    State(app): State<AppState>,
    Path(chart_id): Path<String>,
    caller: Authenticated,
) -> Result<Json<Option<payload::ChartVisitPayload>>, ApiError> {
    let visit = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            day_book::todays_visit(db, &reader, &chart_id).map_err(chart_read_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(visit.map(payload::ChartVisitPayload::from)))
}

pub(super) async fn post_reliability_excuse(
    State(app): State<AppState>,
    caller: Authenticated,
    Path((appointment_id, event_id)): Path<(String, String)>,
    body: Result<Json<ReliabilityExcuseRequest>, JsonRejection>,
) -> Result<Json<ReliabilityExcusePayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let excused = body.excused;
    let excuse_id = app
        .store
        .call(move |db| {
            let reader = Reader { user_id: &user_id };
            let request_hash =
                payload_hash(&(&appointment_id, &event_id, body.excused, &body.reason))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            reliability::set_reliability_event_excuse(
                db,
                &request,
                &event_id,
                Some(&appointment_id),
                body.excused,
                &body.reason,
            )
            .map_err(|failure| flow_failure(db, &reader, failure))
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(ReliabilityExcusePayload { excuse_id, excused }))
}

pub(super) async fn read_patient_reliability(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(patient_id): Path<String>,
    super::Params(query): super::Params<PatientReliabilityQuery>,
) -> Result<Json<PatientReliabilityPayload>, ApiError> {
    let user_id = caller.user_id;
    let report = app
        .store
        .call(move |db| {
            let reader = Reader { user_id: &user_id };
            reliability::patient_reliability(db, &reader, &patient_id, query.office_id.as_deref())
                .map(PatientReliabilityPayload::from)
                .map_err(|failure| flow_failure(db, &reader, failure))
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(report))
}
