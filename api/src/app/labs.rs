use axum::Json;
use axum::extract::State;
use axum::extract::rejection::JsonRejection;
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::labs;

use super::{ApiError, AppState, Authenticated, payload_hash, refusal, zone_failure};
use crate::payload::{LabPayload, LabSetPayload, SetLabRequest};

pub(super) async fn read_labs(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<Vec<LabPayload>>, ApiError> {
    let labs = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            labs::lab_directory(db, &reader)
                .map(|rows| rows.into_iter().map(LabPayload::from).collect::<Vec<_>>())
                .map_err(lab_read_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(labs))
}

pub(super) async fn post_lab(
    State(app): State<AppState>,
    caller: Authenticated,
    body: Result<Json<SetLabRequest>, JsonRejection>,
) -> Result<Json<LabSetPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let set = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&body)?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            labs::set_lab(
                db,
                &request,
                &body.name,
                body.phone.as_deref(),
                body.turnaround_business_days,
            )
            .map(|id| LabSetPayload { id })
            .map_err(lab_write_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(set))
}

fn lab_read_failure(failure: CommandError) -> ApiError {
    match failure {
        CommandError::SystemUser | CommandError::UnknownUser | CommandError::Deactivated => {
            ApiError::Unauthenticated
        }
        CommandError::Forbidden { .. } => ApiError::Forbidden,
        other => ApiError::internal(other),
    }
}

fn lab_write_failure(failure: CommandError) -> ApiError {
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
        CommandError::Setup(error) => refusal(error.code(), error.sentence()),
        CommandError::Zone(error) => zone_failure(error),
        other => ApiError::internal(other),
    }
}
