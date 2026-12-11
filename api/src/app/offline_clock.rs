use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use prakari::commands::CommandError;
use prakari::offline_clock::{self, HeartbeatInput, OfflineClockError};
use serde::Deserialize;

use super::{
    ApiError, ApiRoutes, AppState, Authenticated, IdempotencyMapping, Params, StrictJson,
    map_common_command_error, refusal,
};
use crate::payload::{
    HeartbeatStatusPayload, OfficeClockStatusPayload, OfflineCommandInstantPayload,
    RecordHeartbeatRequest,
};

pub(super) fn routes() -> ApiRoutes {
    ApiRoutes::new()
        .route("/offline/heartbeat", post(post_offline_heartbeat))
        .query_route("/offline/clock-status", get(read_offline_clock_status))
        .query_route("/offline/commands", get(read_offline_commands))
}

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

async fn post_offline_heartbeat(
    State(app): State<AppState>,
    caller: Authenticated,
    StrictJson(body): StrictJson<RecordHeartbeatRequest>,
) -> Result<(StatusCode, Json<HeartbeatStatusPayload>), ApiError> {
    let key = body.idempotency_key.clone();
    let recorded = app
        .run_command(caller, key, AppState::hash(&body), move |db, request| {
            let input = HeartbeatInput {
                office_pc_id: &body.office_pc_id,
                office_id: &body.office_id,
                office_clock_utc: &body.office_clock_utc,
                limit_ms: body.limit_ms,
            };
            offline_clock::record_heartbeat(db, request, &input)
                .map(HeartbeatStatusPayload::from)
                .map_err(offline_clock_failure)
        })
        .await?;
    Ok((StatusCode::CREATED, Json(recorded)))
}

async fn read_offline_clock_status(
    State(app): State<AppState>,
    caller: Authenticated,
    Params(query): Params<OfflineClockStatusQuery>,
) -> Result<Json<OfficeClockStatusPayload>, ApiError> {
    let status = app
        .run_read(caller, move |db, reader| {
            offline_clock::office_clock_status(db, reader, &query.office_id, &query.office_pc_id)
                .map(OfficeClockStatusPayload::from)
                .map_err(offline_clock_failure)
        })
        .await?;
    Ok(Json(status))
}

async fn read_offline_commands(
    State(app): State<AppState>,
    caller: Authenticated,
    Params(query): Params<OfflineCommandsQuery>,
) -> Result<Json<Vec<OfflineCommandInstantPayload>>, ApiError> {
    let instants = app
        .run_read(caller, move |db, reader| {
            offline_clock::replay_offline_command_instants(db, reader, query.flag_threshold_ms)
                .map(|rows| {
                    rows.into_iter()
                        .map(OfflineCommandInstantPayload::from)
                        .collect()
                })
                .map_err(offline_clock_failure)
        })
        .await?;
    Ok(Json(instants))
}

fn offline_clock_failure(failure: CommandError) -> ApiError {
    map_common_command_error(failure, IdempotencyMapping::Conflict, |other| match other {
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
    })
}
