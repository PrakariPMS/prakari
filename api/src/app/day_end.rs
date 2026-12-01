use axum::Json;
use axum::extract::State;
use axum::extract::rejection::JsonRejection;
use prakari::close;
use prakari::commands::{CommandRequest, Reader};
use prakari::dates::parse_date;
use prakari::day_sheet;
use prakari::reports::{self, DepositKind, NewDeposit};
use serde::Deserialize;

use super::ledger::money_failure;
use super::{ApiError, AppState, Authenticated, Params, payload_hash};
use crate::payload::{
    ClosePeriodRequest, DaySheetPayload, DepositRequest, DepositedPayload, PeriodClosedPayload,
    ReopenPeriodRequest,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DaySheetQuery {
    office_id: String,
    #[serde(default)]
    day: Option<String>,
}

pub(super) async fn read_day_sheet(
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
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            day_sheet::day_sheet(db, &reader, &query.office_id, day).map_err(money_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(sheet.into()))
}

pub(super) async fn post_deposit(
    State(app): State<AppState>,
    caller: Authenticated,
    body: Result<Json<DepositRequest>, JsonRejection>,
) -> Result<Json<DepositedPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let deposited = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&body)?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            reports::post_deposit(
                db,
                &request,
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
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(deposited))
}

pub(super) async fn post_close_period(
    State(app): State<AppState>,
    caller: Authenticated,
    body: Result<Json<ClosePeriodRequest>, JsonRejection>,
) -> Result<Json<PeriodClosedPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let through = parse_date(&body.through).ok_or(ApiError::InvalidDate)?;
    let user_id = caller.user_id;
    let closed = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&body)?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            close::close_the_books(db, &request, through, body.override_reason.as_deref())
                .map(|closed_through| PeriodClosedPayload { closed_through })
                .map_err(money_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(closed))
}

pub(super) async fn post_reopen_period(
    State(app): State<AppState>,
    caller: Authenticated,
    body: Result<Json<ReopenPeriodRequest>, JsonRejection>,
) -> Result<Json<PeriodClosedPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let through = parse_date(&body.through).ok_or(ApiError::InvalidDate)?;
    let user_id = caller.user_id;
    let reopened = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&body)?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
            close::reopen_period(db, &request, through, &body.reason)
                .map(|closed_through| PeriodClosedPayload { closed_through })
                .map_err(money_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(reopened))
}
