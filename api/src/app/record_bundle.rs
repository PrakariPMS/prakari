use axum::Json;
use axum::extract::{Path, State};
use axum::routing::get;
use prakari::commands::CommandError;
use prakari::record_bundle::{self, RecordBundleError};
use serde::Deserialize;

use super::{
    ApiError, ApiRoutes, AppState, Authenticated, IdempotencyMapping, Params,
    map_common_command_error, refusal,
};
use crate::payload::RecordBundlePayload;

pub(super) fn routes() -> ApiRoutes {
    ApiRoutes::new().query_route(
        "/patients/{patient_id}/record-bundle",
        get(read_record_bundle),
    )
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RecordBundleQuery {
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    procedure_id: Option<String>,
}

fn record_bundle_failure(failure: CommandError) -> ApiError {
    map_common_command_error(
        failure,
        IdempotencyMapping::Unexpected,
        |other| match other {
            CommandError::RecordBundle(inner) => match inner {
                RecordBundleError::BlankReason => refusal(
                    "blank_reason",
                    "Enter a reason for pulling this record bundle.",
                ),
                RecordBundleError::UnknownPatient
                | RecordBundleError::UnknownProcedure
                | RecordBundleError::ProcedureOnAnotherPatient => ApiError::NotFound,
                RecordBundleError::Zone(err) | RecordBundleError::Clinical(err) => {
                    ApiError::internal(err)
                }
                RecordBundleError::Database(err) => ApiError::internal(err),
            },
            other => ApiError::internal(other),
        },
    )
}

async fn read_record_bundle(
    State(app): State<AppState>,
    Path(patient_id): Path<String>,
    Params(query): Params<RecordBundleQuery>,
    caller: Authenticated,
) -> Result<Json<RecordBundlePayload>, ApiError> {
    let reason = query.reason.unwrap_or_default();
    let procedure_id = query.procedure_id.filter(|value| !value.trim().is_empty());
    let bundle = app
        .run_read(caller, move |db, reader| {
            record_bundle::pull_record_bundle(
                db,
                reader,
                &patient_id,
                procedure_id.as_deref(),
                &reason,
            )
            .map(RecordBundlePayload::from)
            .map_err(record_bundle_failure)
        })
        .await?;
    Ok(Json(bundle))
}
