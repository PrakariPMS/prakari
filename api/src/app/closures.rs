use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use prakari::closures;
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::dates::parse_date;
use prakari::local_time::ZoneError;
use serde::Deserialize;

use super::{ApiError, AppState, Authenticated, Params, payload_hash};
use crate::payload::{CloseOfficeDayRequest, ClosureVisitPayload, OfficeClosedPayload};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ClosurePreviewQuery {
    on: String,
}

pub(super) async fn post_closure(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(office_id): Path<String>,
    body: Result<Json<CloseOfficeDayRequest>, JsonRejection>,
) -> Result<Json<OfficeClosedPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let on = parse_date(&body.on).ok_or(ApiError::InvalidDate)?;
    let user_id = caller.user_id;
    let closed = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&(&office_id, &body))?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            closures::close_office_day(db, &request, &office_id, on, &body.name)
                .map(|on| OfficeClosedPayload { on })
                .map_err(closure_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(closed))
}

pub(super) async fn read_closure_preview(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(office_id): Path<String>,
    Params(query): Params<ClosurePreviewQuery>,
) -> Result<Json<Vec<ClosureVisitPayload>>, ApiError> {
    let on = parse_date(&query.on).ok_or(ApiError::InvalidDate)?;
    let visits = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            closures::closure_preview(db, &reader, &office_id, on)
        })
        .await
        .map_err(ApiError::internal)?
        .map_err(closure_failure)?;
    Ok(Json(visits.into_iter().map(Into::into).collect()))
}

fn closure_failure(failure: CommandError) -> ApiError {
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
        CommandError::Setup(failure) => ApiError::Refused {
            code: failure.code(),
            message: failure.sentence().to_string(),
            visit: None,
        },
        CommandError::Zone(ZoneError::UnknownOffice | ZoneError::UnknownPractice) => {
            ApiError::NotFound
        }
        other => ApiError::internal(other),
    }
}
