use axum::Json;
use axum::extract::State;
use axum::extract::rejection::JsonRejection;
use axum::http::StatusCode;
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::offline_clock::{self, HeartbeatInput, OfflineClockError};
use serde::Deserialize;

use super::{ApiError, AppState, Authenticated, Params, payload_hash, refusal};
use crate::payload::{
    HeartbeatStatusPayload, OfficeClockStatusPayload, OfflineCommandInstantPayload,
    RecordHeartbeatRequest,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct OfflineClockStatusQuery {
    office_id: String,
    office_pc_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct OfflineCommandsQuery {
    #[serde(default)]
    flag_threshold_ms: Option<i64>,
}

pub(super) async fn post_offline_heartbeat(
    State(app): State<AppState>,
    caller: Authenticated,
    body: Result<Json<RecordHeartbeatRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<HeartbeatStatusPayload>), ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.trim().is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let hash = payload_hash(&body)?;
    let recorded = app
        .store
        .call(move |db| {
            let request = CommandRequest {
                user_id: &caller.user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &hash,
            };
            let input = HeartbeatInput {
                office_pc_id: &body.office_pc_id,
                office_id: &body.office_id,
                office_clock_utc: &body.office_clock_utc,
                limit_ms: body.limit_ms,
            };
            offline_clock::record_heartbeat(db, &request, &input)
                .map(HeartbeatStatusPayload::from)
                .map_err(offline_clock_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok((StatusCode::CREATED, Json(recorded)))
}

pub(super) async fn read_offline_clock_status(
    State(app): State<AppState>,
    caller: Authenticated,
    Params(query): Params<OfflineClockStatusQuery>,
) -> Result<Json<OfficeClockStatusPayload>, ApiError> {
    let status = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            offline_clock::office_clock_status(db, &reader, &query.office_id, &query.office_pc_id)
                .map(OfficeClockStatusPayload::from)
                .map_err(offline_clock_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(status))
}

pub(super) async fn read_offline_commands(
    State(app): State<AppState>,
    caller: Authenticated,
    Params(query): Params<OfflineCommandsQuery>,
) -> Result<Json<Vec<OfflineCommandInstantPayload>>, ApiError> {
    let instants = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            offline_clock::replay_offline_command_instants(db, &reader, query.flag_threshold_ms)
                .map(|rows| {
                    rows.into_iter()
                        .map(OfflineCommandInstantPayload::from)
                        .collect()
                })
                .map_err(offline_clock_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(instants))
}

fn offline_clock_failure(failure: CommandError) -> ApiError {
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
        CommandError::OfflineClock(inner) => match inner {
            OfflineClockError::BlankOfficePcId => {
                refusal("office_pc_id_blank", "Enter an office PC identifier.")
            }
            OfflineClockError::UnknownOffice => ApiError::UnknownResource("unknown_office"),
            OfflineClockError::InvalidOfficeClock => ApiError::InvalidDate,
            OfflineClockError::InvalidLimit => refusal(
                "offline_skew_limit_invalid",
                "Clock skew limit must be greater than zero.",
            ),
            OfflineClockError::InvalidThreshold => ApiError::InvalidQueryParameter(
                "flag_threshold_ms must be zero or greater.".to_string(),
            ),
            OfflineClockError::Database(err) => ApiError::internal(err),
        },
        other => ApiError::internal(other),
    }
}
