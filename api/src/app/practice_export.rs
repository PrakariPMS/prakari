use axum::Json;
use axum::extract::State;
use axum::routing::post;
use prakari::practice_export;

use super::ledger::money_failure;
use super::{ApiError, ApiRoutes, AppState, Authenticated, StrictJson};
use crate::payload::{PracticeExportPayload, PracticeExportRequest};

pub(super) fn routes() -> ApiRoutes {
    ApiRoutes::new().route("/practice/export", post(post_practice_export))
}

async fn post_practice_export(
    State(app): State<AppState>,
    caller: Authenticated,
    StrictJson(body): StrictJson<PracticeExportRequest>,
) -> Result<Json<PracticeExportPayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let export_id = app
        .run_command(caller, key, AppState::hash(&body), move |db, request| {
            practice_export::record_export(db, request).map_err(money_failure)
        })
        .await?;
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
