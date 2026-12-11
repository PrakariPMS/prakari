use axum::Json;
use axum::extract::{Path, State};
use axum::routing::get;
use prakari::chart_state::{self, PlanView, SelectedPlan};
use prakari::chart_summary;
use prakari::dates::parse_date;
use prakari::estimates;
use prakari::history;
use prakari::notes;
use prakari::plans;
use prakari::procedure_codes;
use prakari::staging_evidence;
use serde::Deserialize;

use super::{
    ApiError, ApiRoutes, AppState, Authenticated, OfficeQuery, Params, chart_read_failure, nonempty,
};
use crate::payload::StagingEvidencePayload;
use crate::payload::{
    self, ChartEntryPayload, ChartHeaderPayload, ChartNotePayload, ChartStatePayload,
    ChartStopPayload, MedicalHistoryPayload, OpenPlannedItemPayload, PlanVersionPayload,
    ProcedureCodeCatalogPayload,
};

pub(super) fn routes() -> ApiRoutes {
    ApiRoutes::new()
        .query_route("/charts/{chart_id}/state", get(read_chart_state))
        .route("/charts/{chart_id}/header", get(read_chart_header))
        .query_route("/charts/{chart_id}/summary", get(read_chart_summary))
        .query_route("/charts/{chart_id}/estimate", get(read_chart_estimate))
        .route("/charts/{chart_id}/history", get(read_medical_history))
        .route("/charts/{chart_id}/notes", get(read_chart_notes))
        .route("/charts/{chart_id}/plan-version", get(read_plan_version))
        .route(
            "/charts/{chart_id}/perio/staging-evidence",
            get(read_staging_evidence),
        )
        .route("/charts/{chart_id}/entries", get(read_chart_entries))
        .route(
            "/charts/{chart_id}/procedure-codes",
            get(read_chart_procedure_codes),
        )
        .route(
            "/charts/{chart_id}/planned-items",
            get(read_chart_planned_items),
        )
        .query_route(
            "/charts/{chart_id}/bookable-plan-items",
            get(read_bookable_plan_items),
        )
        .query_route(
            "/charts/{chart_id}/booking-history",
            get(read_booking_history),
        )
        .route("/charts/{chart_id}/stops", get(read_chart_stops))
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(super) struct ChartStateQuery {
    #[serde(default)]
    as_of: Option<String>,
    #[serde(default)]
    plan_version_id: Option<String>,
    #[serde(default)]
    plan_view: Option<String>,
}

fn parse_plan_view(text: &str) -> Option<PlanView> {
    match text {
        "current" => Some(PlanView::Current),
        "after" => Some(PlanView::After),
        other => other.parse::<i64>().ok().map(PlanView::Visit),
    }
}

fn selected_plan<'a>(
    version_id: Option<&'a str>,
    view: Option<&str>,
) -> Result<Option<SelectedPlan<'a>>, ApiError> {
    match (nonempty(version_id), nonempty(view)) {
        (None, None) => Ok(None),
        (Some(version_id), Some(view)) => Ok(Some(SelectedPlan {
            version_id,
            view: parse_plan_view(view).ok_or(ApiError::InvalidPlan)?,
        })),
        _ => Err(ApiError::InvalidPlan),
    }
}

async fn read_chart_state(
    State(app): State<AppState>,
    Path(chart_id): Path<String>,
    caller: Authenticated,
    Params(query): Params<ChartStateQuery>,
) -> Result<Json<ChartStatePayload>, ApiError> {
    let requested = query
        .as_of
        .as_deref()
        .map(|text| parse_date(text).ok_or(ApiError::InvalidDate))
        .transpose()?;
    let state = app
        .run_read(caller, move |db, reader| {
            let selected =
                selected_plan(query.plan_version_id.as_deref(), query.plan_view.as_deref())?;
            let state = match requested {
                Some(day) => chart_state::chart_state(db, reader, &chart_id, day, selected),
                None => chart_state::chart_state_on_building_day(db, reader, &chart_id, selected),
            };
            state
                .map(ChartStatePayload::from)
                .map_err(chart_read_failure)
        })
        .await?;
    Ok(Json(state))
}

async fn read_chart_header(
    State(app): State<AppState>,
    Path(chart_id): Path<String>,
    caller: Authenticated,
) -> Result<Json<ChartHeaderPayload>, ApiError> {
    let header = app
        .run_read(caller, move |db, reader| {
            history::chart_header(db, reader, &chart_id)
                .map(ChartHeaderPayload::from)
                .map_err(chart_read_failure)
        })
        .await?;
    Ok(Json(header))
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(super) struct ChartSummaryQuery {
    #[serde(default)]
    deciding: Option<String>,
}

fn deciding_ids(text: Option<&str>) -> Result<Vec<String>, ApiError> {
    let Some(text) = text else {
        return Ok(Vec::new());
    };
    let ids: Vec<String> = text.split(',').map(str::to_string).collect();
    if ids.iter().any(|id| id.is_empty()) {
        return Err(ApiError::MalformedBody);
    }
    Ok(ids)
}

async fn read_chart_summary(
    State(app): State<AppState>,
    Path(chart_id): Path<String>,
    caller: Authenticated,
    Params(query): Params<ChartSummaryQuery>,
) -> Result<Json<payload::ChartSummaryPayload>, ApiError> {
    let deciding = deciding_ids(query.deciding.as_deref())?;
    let summary = app
        .run_read(caller, move |db, reader| {
            let deciding: Vec<&str> = deciding.iter().map(String::as_str).collect();
            chart_summary::chart_summary_deciding(db, reader, &chart_id, &deciding)
                .map(payload::ChartSummaryPayload::from)
                .map_err(chart_read_failure)
        })
        .await?;
    Ok(Json(summary))
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(super) struct ChartEstimateQuery {
    #[serde(default)]
    provider_id: Option<String>,
}

async fn read_chart_estimate(
    State(app): State<AppState>,
    Path(chart_id): Path<String>,
    caller: Authenticated,
    Params(query): Params<ChartEstimateQuery>,
) -> Result<Json<payload::ChartEstimatePayload>, ApiError> {
    if query.provider_id.as_deref() == Some("") {
        return Err(ApiError::InvalidQuery);
    }
    let estimate = app
        .run_read(caller, move |db, reader| {
            estimates::patient_estimate_for_provider(
                db,
                reader,
                &chart_id,
                query.provider_id.as_deref(),
            )
            .map(payload::ChartEstimatePayload::from)
            .map_err(chart_read_failure)
        })
        .await?;
    Ok(Json(estimate))
}

async fn read_chart_notes(
    State(app): State<AppState>,
    Path(chart_id): Path<String>,
    caller: Authenticated,
) -> Result<Json<Vec<ChartNotePayload>>, ApiError> {
    let chart_notes = app
        .run_read(caller, move |db, reader| {
            notes::chart_notes(db, reader, &chart_id)
                .map(|rows| rows.into_iter().map(ChartNotePayload::from).collect())
                .map_err(chart_read_failure)
        })
        .await?;
    Ok(Json(chart_notes))
}

async fn read_medical_history(
    State(app): State<AppState>,
    Path(chart_id): Path<String>,
    caller: Authenticated,
) -> Result<Json<MedicalHistoryPayload>, ApiError> {
    let medical_history = app
        .run_read(caller, move |db, reader| {
            history::medical_history(db, reader, &chart_id)
                .map(MedicalHistoryPayload::from)
                .map_err(chart_read_failure)
        })
        .await?;
    Ok(Json(medical_history))
}

async fn read_plan_version(
    State(app): State<AppState>,
    Path(chart_id): Path<String>,
    caller: Authenticated,
) -> Result<Json<PlanVersionPayload>, ApiError> {
    let version_id = app
        .run_read(caller, move |db, reader| {
            plans::latest_plan_version_id(db, reader, &chart_id).map_err(chart_read_failure)
        })
        .await?;
    Ok(Json(PlanVersionPayload { version_id }))
}

async fn read_staging_evidence(
    State(app): State<AppState>,
    Path(chart_id): Path<String>,
    caller: Authenticated,
) -> Result<Json<Option<StagingEvidencePayload>>, ApiError> {
    let evidence = app
        .run_read(caller, move |db, reader| {
            staging_evidence::staging_evidence(db, reader, &chart_id)
                .map(|evidence| evidence.map(StagingEvidencePayload::from))
                .map_err(chart_read_failure)
        })
        .await?;
    Ok(Json(evidence))
}

async fn read_chart_entries(
    State(app): State<AppState>,
    Path(chart_id): Path<String>,
    caller: Authenticated,
) -> Result<Json<Vec<ChartEntryPayload>>, ApiError> {
    let entries = app
        .run_read(caller, move |db, reader| {
            chart_state::chart_entries(db, reader, &chart_id)
                .map(|entries| entries.into_iter().map(ChartEntryPayload::from).collect())
                .map_err(chart_read_failure)
        })
        .await?;
    Ok(Json(entries))
}

async fn read_chart_procedure_codes(
    State(app): State<AppState>,
    Path(chart_id): Path<String>,
    caller: Authenticated,
) -> Result<Json<ProcedureCodeCatalogPayload>, ApiError> {
    let catalog = app
        .run_read(caller, move |db, reader| {
            procedure_codes::chart_procedure_codes(db, reader, &chart_id)
                .map(ProcedureCodeCatalogPayload::from)
                .map_err(chart_read_failure)
        })
        .await?;
    Ok(Json(catalog))
}

async fn read_bookable_plan_items(
    State(app): State<AppState>,
    Path(chart_id): Path<String>,
    caller: Authenticated,
    Params(query): Params<OfficeQuery>,
) -> Result<Json<Vec<payload::BookablePlanItemPayload>>, ApiError> {
    let items = app
        .run_read(caller, move |db, reader| {
            chart_summary::bookable_plan_items(db, reader, &chart_id, &query.office_id)
                .map(|items| {
                    items
                        .into_iter()
                        .map(payload::BookablePlanItemPayload::from)
                        .collect()
                })
                .map_err(chart_read_failure)
        })
        .await?;
    Ok(Json(items))
}

async fn read_booking_history(
    State(app): State<AppState>,
    Path(chart_id): Path<String>,
    caller: Authenticated,
    Params(query): Params<OfficeQuery>,
) -> Result<Json<payload::BookingHistoryPayload>, ApiError> {
    let history = app
        .run_read(caller, move |db, reader| {
            chart_summary::booking_history(db, reader, &chart_id, &query.office_id)
                .map(payload::BookingHistoryPayload::from)
                .map_err(chart_read_failure)
        })
        .await?;
    Ok(Json(history))
}

async fn read_chart_planned_items(
    State(app): State<AppState>,
    Path(chart_id): Path<String>,
    caller: Authenticated,
) -> Result<Json<Vec<OpenPlannedItemPayload>>, ApiError> {
    let items = app
        .run_read(caller, move |db, reader| {
            plans::open_planned_items(db, reader, &chart_id)
                .map(|items| {
                    items
                        .into_iter()
                        .map(OpenPlannedItemPayload::from)
                        .collect()
                })
                .map_err(chart_read_failure)
        })
        .await?;
    Ok(Json(items))
}

async fn read_chart_stops(
    State(app): State<AppState>,
    Path(chart_id): Path<String>,
    caller: Authenticated,
) -> Result<Json<Vec<ChartStopPayload>>, ApiError> {
    let stops = app
        .run_read(caller, move |db, reader| {
            chart_state::chart_stops(db, reader, &chart_id)
                .map(|stops| stops.into_iter().map(ChartStopPayload::from).collect())
                .map_err(chart_read_failure)
        })
        .await?;
    Ok(Json(stops))
}
