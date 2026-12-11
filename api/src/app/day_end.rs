use axum::Json;
use axum::extract::State;
use axum::routing::{get, post};
use prakari::close;
use prakari::dates::parse_date;
use prakari::day_sheet;
use prakari::reports::{self, DepositKind, NewDeposit};
use serde::Deserialize;

use super::ledger::money_failure;
use super::{
    ApiError, ApiRoutes, AppState, Authenticated, Params, StrictJson, require_idempotency_key,
};
use crate::payload::{
    ClosePeriodRequest, DaySheetPayload, DepositRequest, DepositedPayload, PeriodClosedPayload,
    ReopenPeriodRequest,
};

pub(super) fn routes() -> ApiRoutes {
    ApiRoutes::new()
        .query_route("/day-sheet", get(read_day_sheet))
        .route("/deposits", post(post_deposit))
        .route("/close-period", post(post_close_period))
        .route("/reopen-period", post(post_reopen_period))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DaySheetQuery {
    office_id: String,
    #[serde(default)]
    day: Option<String>,
}

async fn read_day_sheet(
    State(app): State<AppState>,
    caller: Authenticated,
    Params(query): Params<DaySheetQuery>,
) -> Result<Json<DaySheetPayload>, ApiError> {
    let day = query
        .day
        .as_deref()
        .map(|text| parse_date(text).ok_or(ApiError::InvalidDate))
        .transpose()?;
    let sheet = app
        .run_read(caller, move |db, reader| {
            day_sheet::day_sheet(db, reader, &query.office_id, day).map_err(money_failure)
        })
        .await?;
    Ok(Json(sheet.into()))
}

async fn post_deposit(
    State(app): State<AppState>,
    caller: Authenticated,
    StrictJson(body): StrictJson<DepositRequest>,
) -> Result<Json<DepositedPayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let deposited = app
        .run_command(caller, key, AppState::hash(&body), move |db, request| {
            reports::post_deposit(
                db,
                request,
                &NewDeposit {
                    office_id: &body.office_id,
                    kind: body.kind.map_or(DepositKind::Bank, DepositKind::from),
                    amount_cents: body.amount_cents,
                    reason: body.reason.as_deref(),
                },
            )
            .map(|entry_id| DepositedPayload { entry_id })
            .map_err(money_failure)
        })
        .await?;
    Ok(Json(deposited))
}

async fn post_close_period(
    State(app): State<AppState>,
    caller: Authenticated,
    StrictJson(body): StrictJson<ClosePeriodRequest>,
) -> Result<Json<PeriodClosedPayload>, ApiError> {
    require_idempotency_key(&body.idempotency_key)?;
    let through = parse_date(&body.through).ok_or(ApiError::InvalidDate)?;
    let key = body.idempotency_key.clone();
    let closed = app
        .run_command(caller, key, AppState::hash(&body), move |db, request| {
            close::close_the_books(db, request, through, body.override_reason.as_deref())
                .map(|closed_through| PeriodClosedPayload { closed_through })
                .map_err(money_failure)
        })
        .await?;
    Ok(Json(closed))
}

async fn post_reopen_period(
    State(app): State<AppState>,
    caller: Authenticated,
    StrictJson(body): StrictJson<ReopenPeriodRequest>,
) -> Result<Json<PeriodClosedPayload>, ApiError> {
    require_idempotency_key(&body.idempotency_key)?;
    let through = parse_date(&body.through).ok_or(ApiError::InvalidDate)?;
    let key = body.idempotency_key.clone();
    let reopened = app
        .run_command(caller, key, AppState::hash(&body), move |db, request| {
            close::reopen_period(db, request, through, &body.reason)
                .map(|closed_through| PeriodClosedPayload { closed_through })
                .map_err(money_failure)
        })
        .await?;
    Ok(Json(reopened))
}
