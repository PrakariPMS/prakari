use axum::Json;
use axum::extract::{Path, State};
use axum::routing::{get, post};
use prakari::closures;
use prakari::commands::CommandError;
use prakari::dates::parse_date;
use serde::Deserialize;

use super::{
    ApiError, ApiRoutes, AppState, Authenticated, IdempotencyMapping, Params, StrictJson,
    map_common_command_error, refusal, require_idempotency_key, zone_failure,
};
use crate::payload::{CloseOfficeDayRequest, ClosureVisitPayload, OfficeClosedPayload};

pub(super) fn routes() -> ApiRoutes {
    ApiRoutes::new()
        .route("/offices/{office_id}/closures", post(post_closure))
        .query_route(
            "/offices/{office_id}/closures/preview",
            get(read_closure_preview),
        )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ClosurePreviewQuery {
    on: String,
}

async fn post_closure(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(office_id): Path<String>,
    StrictJson(body): StrictJson<CloseOfficeDayRequest>,
) -> Result<Json<OfficeClosedPayload>, ApiError> {
    require_idempotency_key(&body.idempotency_key)?;
    let on = parse_date(&body.on).ok_or(ApiError::InvalidDate)?;
    let key = body.idempotency_key.clone();
    let closed = app
        .run_command(
            caller,
            key,
            AppState::hash(&(&office_id, &body)),
            move |db, request| {
                closures::close_office_day(db, request, &office_id, on, &body.name)
                    .map(|on| OfficeClosedPayload { on })
                    .map_err(closure_failure)
            },
        )
        .await?;
    Ok(Json(closed))
}

async fn read_closure_preview(
    State(app): State<AppState>,
    caller: Authenticated,
    Path(office_id): Path<String>,
    Params(query): Params<ClosurePreviewQuery>,
) -> Result<Json<Vec<ClosureVisitPayload>>, ApiError> {
    let on = parse_date(&query.on).ok_or(ApiError::InvalidDate)?;
    let visits = app
        .run_read(caller, move |db, reader| {
            closures::closure_preview(db, reader, &office_id, on)
                .map(|visits| visits.into_iter().map(Into::into).collect())
                .map_err(closure_failure)
        })
        .await?;
    Ok(Json(visits))
}

fn closure_failure(failure: CommandError) -> ApiError {
    map_common_command_error(failure, IdempotencyMapping::Conflict, |other| match other {
        CommandError::Setup(failure) => refusal(failure.code(), failure.sentence()),
        CommandError::Zone(error) => zone_failure(error),
        other => ApiError::internal(other),
    })
}
