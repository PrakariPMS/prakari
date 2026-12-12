use axum::Json;
use axum::extract::State;
use axum::routing::get;
use prakari::analytics::{self, ScorecardRequest};
use prakari::dates::parse_date;
use prakari::day_book::DayBookError;
use prakari::local_time::ZoneError;
use prakari::reports::model::{PeriodName, ReportError};
use serde::Deserialize;

use super::ledger::money_failure;
use super::{
    ApiError, ApiRoutes, AppState, Authenticated, IdempotencyMapping, Params,
    map_common_command_error,
};
use crate::payload::{
    MorningHuddlePayload, PracticeScorecardPayload, PracticeScorecardTrendsPayload,
};

pub(super) fn routes() -> ApiRoutes {
    ApiRoutes::new()
        .query_route("/huddle", get(read_morning_huddle))
        .query_route("/scorecard", get(read_practice_scorecard))
        .query_route("/scorecard/trends", get(read_practice_scorecard_trends))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct HuddleQuery {
    office_id: String,
    date: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ScorecardQuery {
    period: Option<String>,
    from: Option<String>,
    to: Option<String>,
    office_id: Option<String>,
}

fn huddle_failure(failure: DayBookError) -> ApiError {
    match failure {
        DayBookError::Command(err) => {
            map_common_command_error(err, IdempotencyMapping::Unexpected, ApiError::internal)
        }
        DayBookError::Zone(ZoneError::UnknownOffice) => ApiError::NotFound,
        other => ApiError::internal(other),
    }
}

fn scorecard_failure(failure: ReportError) -> ApiError {
    match failure {
        ReportError::NotFound => ApiError::NotFound,
        ReportError::InvalidDate => ApiError::InvalidDate,
        ReportError::Invalid(_) => ApiError::InvalidQuery,
        ReportError::MissingDate(name) => ApiError::InvalidQueryParameter(format!(
            "Give {name} as well: explicit dates need both from and to."
        )),
        ReportError::Command(failure) => money_failure(failure),
    }
}

async fn read_morning_huddle(
    State(app): State<AppState>,
    caller: Authenticated,
    Params(query): Params<HuddleQuery>,
) -> Result<Json<MorningHuddlePayload>, ApiError> {
    let date = query
        .date
        .as_deref()
        .map(|raw| parse_date(raw).ok_or(ApiError::InvalidDate))
        .transpose()?;
    let office_id = query.office_id;
    let huddle = app
        .run_read(caller, move |db, reader| {
            analytics::morning_huddle(db, reader, &office_id, date)
                .map(Into::into)
                .map_err(huddle_failure)
        })
        .await?;
    Ok(Json(huddle))
}

fn parse_scorecard_request(query: ScorecardQuery) -> Result<ScorecardRequest, ApiError> {
    let period = query
        .period
        .as_deref()
        .map(|text| PeriodName::parse(text).ok_or(ApiError::InvalidQuery))
        .transpose()?;
    let from = query
        .from
        .as_deref()
        .map(|text| parse_date(text).ok_or(ApiError::InvalidDate))
        .transpose()?;
    let to = query
        .to
        .as_deref()
        .map(|text| parse_date(text).ok_or(ApiError::InvalidDate))
        .transpose()?;
    Ok(ScorecardRequest {
        period,
        from,
        to,
        office_id: query.office_id,
    })
}

async fn read_practice_scorecard(
    State(app): State<AppState>,
    caller: Authenticated,
    Params(query): Params<ScorecardQuery>,
) -> Result<Json<PracticeScorecardPayload>, ApiError> {
    let req = parse_scorecard_request(query)?;
    let scorecard = app
        .run_read(caller, move |db, reader| {
            analytics::practice_scorecard(db, reader, &req)
                .map(Into::into)
                .map_err(scorecard_failure)
        })
        .await?;
    Ok(Json(scorecard))
}

async fn read_practice_scorecard_trends(
    State(app): State<AppState>,
    caller: Authenticated,
    Params(query): Params<ScorecardQuery>,
) -> Result<Json<PracticeScorecardTrendsPayload>, ApiError> {
    let req = parse_scorecard_request(query)?;
    let trends = app
        .run_read(caller, move |db, reader| {
            analytics::practice_scorecard_trends(db, reader, &req)
                .map(Into::into)
                .map_err(scorecard_failure)
        })
        .await?;
    Ok(Json(trends))
}
