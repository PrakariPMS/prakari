use axum::Json;
use axum::extract::State;
use prakari::analytics::{self, ScorecardRequest};
use prakari::commands::{CommandError, Reader};
use prakari::dates::parse_date;
use prakari::day_book::DayBookError;
use prakari::local_time::ZoneError;
use prakari::reports::model::{PeriodName, ReportError};
use serde::Deserialize;

use super::ledger::money_failure;
use super::{ApiError, AppState, Authenticated, Params};
use crate::payload::{MorningHuddlePayload, PracticeScorecardPayload};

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
        DayBookError::Command(
            CommandError::SystemUser | CommandError::UnknownUser | CommandError::Deactivated,
        ) => ApiError::Unauthenticated,
        DayBookError::Command(CommandError::Forbidden { .. }) => ApiError::Forbidden,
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

pub(super) async fn read_morning_huddle(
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
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            analytics::morning_huddle(db, &reader, &office_id, date)
        })
        .await
        .map_err(ApiError::internal)?
        .map_err(huddle_failure)?;
    Ok(Json(huddle.into()))
}

pub(super) async fn read_practice_scorecard(
    State(app): State<AppState>,
    caller: Authenticated,
    Params(query): Params<ScorecardQuery>,
) -> Result<Json<PracticeScorecardPayload>, ApiError> {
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
    let req = ScorecardRequest {
        period,
        from,
        to,
        office_id: query.office_id,
    };
    let scorecard = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            analytics::practice_scorecard(db, &reader, &req)
        })
        .await
        .map_err(ApiError::internal)?
        .map_err(scorecard_failure)?;
    Ok(Json(scorecard.into()))
}
