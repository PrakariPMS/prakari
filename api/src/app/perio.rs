use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use prakari::clinical::ClinicalError;
use prakari::clinical_corrections::UndoBlock;
use prakari::commands::CommandRequest;
use prakari::dates::parse_date;
use prakari::perio::{self, SrpDecisionInput, SurfaceRecessionInput};
use prakari::perio_comparison;
use prakari::sha256::sha256_hex;
use serde::Deserialize;

use super::chart_refusals::{chart_command_failure, clinical_command_failure};
use super::{ApiError, ApiRoutes, AppState, Authenticated, Params, StrictJson, chart_read_failure};
use crate::payload::PerioComparisonPayload;
use crate::payload::{
    self, DecideSrpRecommendationRequest, PerioExamExportPayload, PerioExamPayload,
    PerioExamSummaryPayload, PerioExamVersionsPayload, RecordPerioSurfaceRecessionRequest,
    RecordPerioSurfaceRecessionResponse, SrpDecisionOutcomePayload,
};

pub(super) fn routes() -> ApiRoutes {
    ApiRoutes::new()
        .route("/charts/{chart_id}/perio", get(read_current_perio))
        .query_route("/charts/{chart_id}/perio/exams", get(read_perio_exams))
        .route(
            "/charts/{chart_id}/perio/exams/{exam_id}",
            get(read_past_perio_exam),
        )
        .route(
            "/charts/{chart_id}/perio/exams/{exam_id}/comparison",
            get(read_perio_comparison),
        )
        .route(
            "/charts/{chart_id}/perio/exams/{exam_id}/export",
            get(export_perio_exam),
        )
        .route(
            "/charts/{chart_id}/perio/exams/{exam_id}/versions",
            get(read_perio_versions),
        )
        .route(
            "/charts/{chart_id}/perio/exams/{exam_id}/srp-decisions",
            post(post_srp_decision),
        )
        .route(
            "/charts/{chart_id}/perio/surface-recession",
            post(post_perio_surface_recession),
        )
        .route("/charts/{chart_id}/perio/print", post(record_perio_print))
}

async fn read_current_perio(
    State(app): State<AppState>,
    Path(chart_id): Path<String>,
    caller: Authenticated,
) -> Result<Json<Option<PerioExamPayload>>, ApiError> {
    let exam = app
        .run_read(caller, move |db, reader| {
            let exam =
                perio::current_perio_exam(db, reader, &chart_id).map_err(chart_read_failure)?;
            Ok(exam.map(perio_exam_payload))
        })
        .await?;
    Ok(Json(exam))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PerioExamsQuery {
    on: String,
}

async fn read_perio_exams(
    State(app): State<AppState>,
    Path(chart_id): Path<String>,
    caller: Authenticated,
    Params(query): Params<PerioExamsQuery>,
) -> Result<Json<Vec<PerioExamSummaryPayload>>, ApiError> {
    let on = parse_date(&query.on).ok_or(ApiError::InvalidDate)?;
    let exams = app
        .run_read(caller, move |db, reader| {
            perio::list_perio_exams(db, reader, &chart_id, on)
                .map_err(chart_read_failure)
                .map(|exams| {
                    exams
                        .into_iter()
                        .map(PerioExamSummaryPayload::from)
                        .collect()
                })
        })
        .await?;
    Ok(Json(exams))
}

async fn read_past_perio_exam(
    State(app): State<AppState>,
    Path((chart_id, exam_id)): Path<(String, String)>,
    caller: Authenticated,
) -> Result<Json<PerioExamPayload>, ApiError> {
    let exam = app
        .run_read(caller, move |db, reader| {
            let exam =
                perio::replay_perio_exam(db, reader, &exam_id).map_err(chart_read_failure)?;
            match exam {
                Some(read) if read.exam.chart_id == chart_id => Ok(Some(perio_exam_payload(read))),
                _ => Ok(None),
            }
        })
        .await?;
    exam.map(Json).ok_or(ApiError::NotFound)
}

async fn read_perio_comparison(
    State(app): State<AppState>,
    Path((chart_id, exam_id)): Path<(String, String)>,
    caller: Authenticated,
) -> Result<Json<PerioComparisonPayload>, ApiError> {
    let comparison = app
        .run_read(caller, move |db, reader| {
            perio_comparison::compare_perio_exam(db, reader, &exam_id)
                .map(|comparison| {
                    comparison
                        .filter(|comparison| comparison.chart_id == chart_id)
                        .map(PerioComparisonPayload::from)
                })
                .map_err(chart_read_failure)
        })
        .await?;
    comparison.map(Json).ok_or(ApiError::NotFound)
}

async fn read_perio_versions(
    State(app): State<AppState>,
    Path((chart_id, exam_id)): Path<(String, String)>,
    caller: Authenticated,
) -> Result<Json<PerioExamVersionsPayload>, ApiError> {
    let versions = app
        .run_read(caller, move |db, reader| {
            perio::perio_exam_versions(db, reader, &chart_id, &exam_id)
                .map(|versions| versions.map(PerioExamVersionsPayload::from))
                .map_err(chart_read_failure)
        })
        .await?;
    versions.map(Json).ok_or(ApiError::NotFound)
}

async fn record_perio_print(
    State(app): State<AppState>,
    Path(chart_id): Path<String>,
    caller: Authenticated,
) -> Result<StatusCode, ApiError> {
    app.run_read(caller, move |db, reader| {
        perio::print_perio_report(db, reader, &chart_id).map_err(chart_read_failure)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn export_perio_exam(
    State(app): State<AppState>,
    Path((chart_id, exam_id)): Path<(String, String)>,
    caller: Authenticated,
) -> Result<Json<PerioExamExportPayload>, ApiError> {
    let exported = app
        .run_read(caller, move |db, reader| {
            perio::export_perio_exam(db, reader, &chart_id, &exam_id)
                .map(|exam| exam.map(PerioExamExportPayload::from))
                .map_err(chart_read_failure)
        })
        .await?;
    exported.map(Json).ok_or(ApiError::NotFound)
}

async fn post_perio_surface_recession(
    State(app): State<AppState>,
    Path(chart_id): Path<String>,
    caller: Authenticated,
    StrictJson(body): StrictJson<RecordPerioSurfaceRecessionRequest>,
) -> Result<Json<RecordPerioSurfaceRecessionResponse>, ApiError> {
    let exam_on = match body.exam_on.as_deref() {
        Some(text) => Some(parse_date(text).ok_or(ApiError::InvalidDate)?),
        None => None,
    };
    let canonical = serde_json::to_string(&body).map_err(ApiError::internal)?;
    let request_hash = sha256_hex(format!("{canonical}\n{chart_id}").as_bytes());
    let exam_id = app
        .run_call(move |db| {
            let request = CommandRequest {
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
                user_id: &caller.user_id,
            };
            perio::record_perio_surface_recession(
                db,
                &request,
                &SurfaceRecessionInput {
                    chart_id: &chart_id,
                    exam_id: body.exam_id.as_deref(),
                    exam_on,
                    tooth: body.tooth,
                    surface: body.surface,
                    max_recession_mm: body.max_recession_mm,
                },
            )
            .map_err(chart_command_failure)
        })
        .await?;
    Ok(Json(RecordPerioSurfaceRecessionResponse { exam_id }))
}

async fn post_srp_decision(
    State(app): State<AppState>,
    Path((chart_id, exam_id)): Path<(String, String)>,
    caller: Authenticated,
    StrictJson(body): StrictJson<DecideSrpRecommendationRequest>,
) -> Result<Json<SrpDecisionOutcomePayload>, ApiError> {
    let canonical = serde_json::to_string(&body).map_err(ApiError::internal)?;
    let request_hash = sha256_hex(format!("{canonical}\n{chart_id}\n{exam_id}").as_bytes());
    let outcome = app
        .run_call(move |db| {
            let request = CommandRequest {
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
                user_id: &caller.user_id,
            };
            perio::decide_srp_recommendation(
                db,
                &request,
                &SrpDecisionInput {
                    chart_id: &chart_id,
                    exam_id: &exam_id,
                    quadrant: body.quadrant,
                    decision: body.decision,
                    override_reason: body.override_reason.as_deref(),
                },
            )
            .map(SrpDecisionOutcomePayload::from)
            .map_err(chart_command_failure)
        })
        .await?;
    Ok(Json(outcome))
}

pub fn perio_exam_payload(read: perio::PerioExamRead) -> PerioExamPayload {
    let perio::PerioExamRead { exam, corrections } = read;
    let staged = exam.stage.is_some();
    let refusals = corrections
        .undo_blocks
        .into_iter()
        .map(|(command_id, block)| (command_id, undo_block_sentence(block, staged)))
        .collect();
    let undo = payload::PerioUndo {
        command_of_author_event: corrections.command_of_author_event,
        refusals,
    };
    PerioExamPayload::new(
        exam,
        corrections.allowed_actions,
        (corrections.sites_assessed, corrections.sites_eligible),
        corrections.report,
        corrections.carried_from,
        &undo,
        corrections.srp_recommendations,
    )
}

const UNDO_FOR_ANOTHER_READER: &str = "Only the person who entered this, on the same day, or someone who may correct any entry can undo it.";
const VALUE_WAS_REVISED: &str =
    "This value was revised. Revise it again with a reason, or mark the exam entered in error.";
const EXAM_WAS_STAGED: &str =
    "This exam has been staged, so its readings can't be undone. Revise the value with a reason.";
const LATER_ENTRY_STANDS: &str = "A later entry on this exam still stands, so this recording can't be undone. Undo that entry first, or mark the exam entered in error.";

fn undo_block_sentence(block: UndoBlock, staged: bool) -> String {
    match block {
        UndoBlock::Reader => UNDO_FOR_ANOTHER_READER.to_string(),
        UndoBlock::Clinical(ClinicalError::CommandCreatedNoClinicalStream) => {
            VALUE_WAS_REVISED.to_string()
        }
        UndoBlock::Clinical(ClinicalError::StreamChangedAfterCommand) if staged => {
            EXAM_WAS_STAGED.to_string()
        }
        UndoBlock::Clinical(ClinicalError::StreamChangedAfterCommand) => {
            LATER_ENTRY_STANDS.to_string()
        }
        UndoBlock::Clinical(error) => match clinical_command_failure(error) {
            ApiError::Refused { message, .. } => message,
            _ => UNDO_UNAVAILABLE.to_string(),
        },
    }
}

const UNDO_UNAVAILABLE: &str = "These readings cannot be undone.";
