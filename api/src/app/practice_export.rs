use axum::Json;
use axum::extract::State;
use axum::extract::rejection::JsonRejection;
use prakari::commands::CommandRequest;
use prakari::practice_export;

use super::ledger::money_failure;
use super::{ApiError, AppState, Authenticated, payload_hash};
use crate::payload::{PracticeExportPayload, PracticeExportRequest};

pub(super) async fn post_practice_export(
    State(app): State<AppState>,
    caller: Authenticated,
    body: Result<Json<PracticeExportRequest>, JsonRejection>,
) -> Result<Json<PracticeExportPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let request_hash = payload_hash(&body)?;
    let user_id = caller.user_id;
    let export_id = app
        .store
        .call(move |db| {
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            practice_export::record_export(db, &request).map_err(money_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    let package = app
        .store
        .report(move |db| {
            practice_export::build_package(db, export_id).map(PracticeExportPayload::from)
        })
        .await
        .map_err(ApiError::internal)?
        .map_err(money_failure)?;
    Ok(Json(package))
}
