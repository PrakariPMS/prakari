use axum::Json;
use axum::extract::State;
use axum::routing::get;
use prakari::commands::CommandError;
use prakari::exceptions::{
    self, DailyExceptionsFilter, ExceptionError, ExceptionRefusal, ThresholdUpdate,
};
use serde::Deserialize;

use super::{
    ApiError, ApiRoutes, AppState, Authenticated, ForbiddenMapping, IdempotencyMapping, Params,
    StrictJson, map_command_error_with, refusal,
};
use crate::payload::{
    DailyExceptionsFeedPayload, ExceptionKindPayload, ExceptionSeverityPayload,
    ExceptionThresholdPayload, SetExceptionThresholdsRequest,
};

pub(super) fn routes() -> ApiRoutes {
    ApiRoutes::new()
        .query_route("/daily-exceptions", get(read_daily_exceptions))
        .route(
            "/practice/exception-thresholds",
            get(read_exception_thresholds).put(put_exception_thresholds),
        )
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DailyExceptionsQuery {
    #[serde(default)]
    office_id: Option<String>,
    #[serde(default)]
    kind: Option<ExceptionKindPayload>,
    #[serde(default)]
    severity: Option<ExceptionSeverityPayload>,
}

async fn read_daily_exceptions(
    State(app): State<AppState>,
    caller: Authenticated,
    Params(query): Params<DailyExceptionsQuery>,
) -> Result<Json<DailyExceptionsFeedPayload>, ApiError> {
    if query
        .office_id
        .as_deref()
        .is_some_and(|value| value.trim().is_empty())
    {
        return Err(ApiError::InvalidQuery);
    }
    let feed = app
        .run_read(caller, move |db, reader| {
            let filter = DailyExceptionsFilter {
                office_id: query.office_id.as_deref(),
                kind: query.kind.map(Into::into),
                severity: query.severity.map(Into::into),
            };
            exceptions::daily_exceptions(db, reader, &filter)
                .map(DailyExceptionsFeedPayload::from)
                .map_err(exception_command_failure)
        })
        .await?;
    Ok(Json(feed))
}

async fn read_exception_thresholds(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<Vec<ExceptionThresholdPayload>>, ApiError> {
    let rows = app
        .run_read(caller, |db, reader| {
            exceptions::exception_thresholds(db, reader)
                .map(|items| items.into_iter().map(Into::into).collect())
                .map_err(exception_command_failure)
        })
        .await?;
    Ok(Json(rows))
}

async fn put_exception_thresholds(
    State(app): State<AppState>,
    caller: Authenticated,
    StrictJson(body): StrictJson<SetExceptionThresholdsRequest>,
) -> Result<Json<Vec<ExceptionThresholdPayload>>, ApiError> {
    let key = body.idempotency_key.trim().to_string();
    if key.is_empty() {
        return Err(ApiError::MalformedBody);
    }
    let updates: Vec<ThresholdUpdate> = body.thresholds.iter().map(Into::into).collect();
    let rows = app
        .run_command(caller, key, AppState::hash(&body), move |db, request| {
            exceptions::set_exception_thresholds(db, request, &updates)
                .map(|items| items.into_iter().map(Into::into).collect())
                .map_err(exception_command_failure)
        })
        .await?;
    Ok(Json(rows))
}

fn exception_command_failure(failure: CommandError) -> ApiError {
    map_command_error_with(
        failure,
        ForbiddenMapping::PermissionName,
        IdempotencyMapping::Conflict,
        |other| match other {
            CommandError::Exception(ExceptionError::Refused(reason)) => match reason {
                ExceptionRefusal::UnknownOffice => ApiError::NotFound,
                ExceptionRefusal::EmptyUpdates => refusal(
                    "empty_thresholds",
                    "Provide at least one exception threshold.",
                ),
                ExceptionRefusal::DuplicateKind(_) => refusal(
                    "duplicate_threshold_kind",
                    "Each exception kind may appear only once.",
                ),
                ExceptionRefusal::NegativeThreshold(_) => refusal(
                    "negative_threshold",
                    "Exception thresholds cannot be negative.",
                ),
                ExceptionRefusal::InvalidThresholdOrder(_) => refusal(
                    "invalid_threshold_order",
                    "Exception thresholds must be ordered monotonically from FYI to Important to Urgent.",
                ),
            },
            CommandError::Exception(ExceptionError::Database(err)) => ApiError::internal(err),
            other => ApiError::internal(format!("unexpected exception error: {other:?}")),
        },
    )
}
