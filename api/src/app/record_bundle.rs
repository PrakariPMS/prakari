use axum::Json;
use axum::extract::{Path, State};
use prakari::commands::{CommandError, Reader};
use prakari::record_bundle::{self, RecordBundleError};
use serde::Deserialize;

use super::{ApiError, AppState, Authenticated, Params, refusal};
use crate::payload::RecordBundlePayload;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RecordBundleQuery {
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    procedure_id: Option<String>,
}

fn record_bundle_failure(failure: CommandError) -> ApiError {
    match failure {
        CommandError::SystemUser | CommandError::UnknownUser | CommandError::Deactivated => {
            ApiError::Unauthenticated
        }
        CommandError::Forbidden { .. } => ApiError::Forbidden,
        CommandError::RecordBundle(RecordBundleError::BlankReason) => refusal(
            "blank_reason",
            "Enter a reason for pulling this record bundle.",
        ),
        CommandError::RecordBundle(
            RecordBundleError::UnknownPatient
            | RecordBundleError::UnknownProcedure
            | RecordBundleError::ProcedureOnAnotherPatient,
        ) => ApiError::NotFound,
        other => ApiError::internal(other),
    }
}

pub(super) async fn read_record_bundle(
    State(app): State<AppState>,
    Path(patient_id): Path<String>,
    Params(query): Params<RecordBundleQuery>,
    caller: Authenticated,
) -> Result<Json<RecordBundlePayload>, ApiError> {
    let reason = query.reason.unwrap_or_default();
    let procedure_id = query.procedure_id.filter(|value| !value.trim().is_empty());
    let bundle = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            record_bundle::pull_record_bundle(
                db,
                &reader,
                &patient_id,
                procedure_id.as_deref(),
                &reason,
            )
            .map(RecordBundlePayload::from)
            .map_err(record_bundle_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(bundle))
}
