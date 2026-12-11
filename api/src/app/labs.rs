use axum::Json;
use axum::extract::State;
use axum::routing::get;
use prakari::commands::CommandError;
use prakari::labs;

use super::{
    ApiError, ApiRoutes, AppState, Authenticated, IdempotencyMapping, StrictJson,
    map_common_command_error, refusal, zone_failure,
};
use crate::payload::{LabPayload, LabSetPayload, SetLabRequest};

pub(super) fn routes() -> ApiRoutes {
    ApiRoutes::new().route("/labs", get(read_labs).post(post_lab))
}

async fn read_labs(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<Vec<LabPayload>>, ApiError> {
    let labs = app
        .run_read(caller, |db, reader| {
            labs::lab_directory(db, reader)
                .map(|rows| rows.into_iter().map(LabPayload::from).collect())
                .map_err(lab_read_failure)
        })
        .await?;
    Ok(Json(labs))
}

async fn post_lab(
    State(app): State<AppState>,
    caller: Authenticated,
    StrictJson(body): StrictJson<SetLabRequest>,
) -> Result<Json<LabSetPayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let set = app
        .run_command(caller, key, AppState::hash(&body), move |db, request| {
            labs::set_lab(
                db,
                request,
                &body.name,
                body.phone.as_deref(),
                body.turnaround_business_days,
            )
            .map(|id| LabSetPayload { id })
            .map_err(lab_write_failure)
        })
        .await?;
    Ok(Json(set))
}

fn lab_read_failure(failure: CommandError) -> ApiError {
    map_common_command_error(failure, IdempotencyMapping::Unexpected, ApiError::internal)
}

fn lab_write_failure(failure: CommandError) -> ApiError {
    map_common_command_error(failure, IdempotencyMapping::Conflict, |other| match other {
        CommandError::Setup(error) => refusal(error.code(), error.sentence()),
        CommandError::Zone(error) => zone_failure(error),
        other => ApiError::internal(other),
    })
}
