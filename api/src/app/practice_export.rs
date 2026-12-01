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
    let user_id = caller.user_id;
    let package = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&body)?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            practice_export::practice_export(db, &request)
                .map(PracticeExportPayload::from)
                .map_err(money_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(package))
}
