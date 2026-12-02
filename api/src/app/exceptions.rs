use axum::Json;
use axum::extract::State;
use axum::extract::rejection::JsonRejection;
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::exceptions::{
    self, DailyExceptionsFilter, ExceptionError, ExceptionRefusal, ThresholdUpdate,
};
use serde::Deserialize;

use super::{ApiError, AppState, Authenticated, Params, payload_hash, refusal};
use crate::payload::{
    DailyExceptionsFeedPayload, ExceptionKindPayload, ExceptionSeverityPayload,
    ExceptionThresholdPayload, SetExceptionThresholdsRequest,
};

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

pub(super) async fn read_daily_exceptions(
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
    let user_id = caller.user_id;
    let feed = app
        .store
        .call(move |db| {
            let reader = Reader { user_id: &user_id };
            let filter = DailyExceptionsFilter {
                office_id: query.office_id.as_deref(),
                kind: query.kind.map(Into::into),
                severity: query.severity.map(Into::into),
            };
            exceptions::daily_exceptions(db, &reader, &filter)
                .map(DailyExceptionsFeedPayload::from)
                .map_err(exception_command_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(feed))
}

pub(super) async fn read_exception_thresholds(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<Vec<ExceptionThresholdPayload>>, ApiError> {
    let user_id = caller.user_id;
    let rows = app
        .store
        .call(move |db| {
            let reader = Reader { user_id: &user_id };
            exceptions::exception_thresholds(db, &reader)
                .map(|items| items.into_iter().map(Into::into).collect())
                .map_err(exception_command_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(rows))
}

pub(super) async fn put_exception_thresholds(
    State(app): State<AppState>,
    caller: Authenticated,
    body: Result<Json<SetExceptionThresholdsRequest>, JsonRejection>,
) -> Result<Json<Vec<ExceptionThresholdPayload>>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    let key = body.idempotency_key.trim().to_string();
    if key.is_empty() {
        return Err(ApiError::MalformedBody);
    }
    let hash = payload_hash(&body)?;
    let user_id = caller.user_id;
    let updates: Vec<ThresholdUpdate> = body.thresholds.iter().map(Into::into).collect();
    let rows = app
        .store
        .call(move |db| {
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &key,
                request_hash: &hash,
            };
            exceptions::set_exception_thresholds(db, &request, &updates)
                .map(|items| items.into_iter().map(Into::into).collect())
                .map_err(exception_command_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(rows))
}

fn exception_command_failure(failure: CommandError) -> ApiError {
    match failure {
        CommandError::Forbidden { permission } => ApiError::Denied(permission.as_str()),
        CommandError::IdempotencyKeyReused { .. } => ApiError::Conflict("idempotency_key_reused"),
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
        CommandError::SystemUser | CommandError::UnknownUser | CommandError::Deactivated => {
            ApiError::Unauthenticated
        }
        other => ApiError::internal(format!("unexpected exception error: {other:?}")),
    }
}
