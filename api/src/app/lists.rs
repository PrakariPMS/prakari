use axum::Json;
use axum::extract::{RawQuery, State};
use prakari::commands::{CommandError, Reader};
use prakari::dates::{local_datetime_text, parse_date};
use prakari::db::Db;
use prakari::lists;
use prakari::local_time::{self, ZoneError};
use prakari::preference_zones::{self, OpeningSearch, Resource};
use prakari::schedule::{self};
use serde::Deserialize;

use super::{
    ApiError, AppState, Authenticated, form_decode, nonempty, parse_query, repeated_query_values,
    zone_failure,
};
use crate::payload::{CancelledVisitPayload, DueRecallPayload, OpeningPayload, ShortNoticePayload};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct OpeningsQuery {
    #[serde(default)]
    office_id: String,
    #[serde(default)]
    date: String,
    #[serde(default)]
    minutes: String,
    #[serde(default)]
    appointment_type_id: String,
}

fn valid_minutes(text: &str) -> Option<i64> {
    let minutes = text.parse::<i64>().ok()?;
    if minutes <= 0 {
        return None;
    }
    minutes.checked_mul(60)?.checked_mul(1_000).map(|_| minutes)
}

const PROVIDER_PARAMETER: &str = "provider_id";

fn without_repeated_providers(query: Option<&str>) -> String {
    query
        .unwrap_or("")
        .split('&')
        .filter(|pair| form_decode(pair.split('=').next().unwrap_or("")) != PROVIDER_PARAMETER)
        .collect::<Vec<_>>()
        .join("&")
}

fn provider_resources(ids: &[String]) -> Vec<Resource> {
    let mut resources = Vec::new();
    for id in ids {
        let id = id.trim();
        if id.is_empty() {
            continue;
        }
        let resource = Resource::Provider(id.to_string());
        if !resources.contains(&resource) {
            resources.push(resource);
        }
    }
    resources
}

fn openings_failure(failure: CommandError) -> ApiError {
    match failure {
        CommandError::SystemUser | CommandError::UnknownUser | CommandError::Deactivated => {
            ApiError::Unauthenticated
        }
        CommandError::Forbidden { .. } => ApiError::Forbidden,
        CommandError::Zone(ZoneError::UnknownOffice | ZoneError::UnknownPractice) => {
            ApiError::NotFound
        }
        other => ApiError::internal(other),
    }
}

pub(super) async fn read_recall_due(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<Vec<DueRecallPayload>>, ApiError> {
    read_recall(app, caller, lists::due_recall).await
}

pub(super) async fn read_recall_unbooked(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<Vec<DueRecallPayload>>, ApiError> {
    read_recall(app, caller, lists::due_recall_unbooked).await
}

async fn read_recall(
    app: AppState,
    caller: Authenticated,
    list: fn(&Db, &Reader) -> Result<Vec<lists::DueRecall>, CommandError>,
) -> Result<Json<Vec<DueRecallPayload>>, ApiError> {
    let rows = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            list(db, &reader)
        })
        .await
        .map_err(ApiError::internal)?
        .map_err(openings_failure)?;
    Ok(Json(rows.into_iter().map(DueRecallPayload::from).collect()))
}

pub(super) async fn read_short_notice(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<Vec<ShortNoticePayload>>, ApiError> {
    let rows = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            lists::short_notice(db, &reader)
        })
        .await
        .map_err(ApiError::internal)?
        .map_err(openings_failure)?;
    Ok(Json(
        rows.into_iter().map(ShortNoticePayload::from).collect(),
    ))
}

pub(super) async fn read_cancelled_visits(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<Vec<CancelledVisitPayload>>, ApiError> {
    let rows = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &caller.user_id,
            };
            schedule::cancelled_visits(db, &reader)
        })
        .await
        .map_err(ApiError::internal)?
        .map_err(openings_failure)?;
    Ok(Json(
        rows.into_iter().map(CancelledVisitPayload::from).collect(),
    ))
}

pub(super) async fn read_openings(
    State(app): State<AppState>,
    caller: Authenticated,
    RawQuery(raw): RawQuery,
) -> Result<Json<Vec<OpeningPayload>>, ApiError> {
    let query: OpeningsQuery = parse_query(&without_repeated_providers(raw.as_deref()))?;
    let office_id = query.office_id.trim().to_string();
    if office_id.is_empty() {
        return Err(ApiError::InvalidQuery);
    }
    let date = parse_date(query.date.trim()).ok_or(ApiError::InvalidQuery)?;
    let minutes = valid_minutes(query.minutes.trim()).ok_or(ApiError::InvalidQuery)?;
    let appointment_type_id =
        nonempty(Some(query.appointment_type_id.trim())).map(ToOwned::to_owned);
    let provider_ids = repeated_query_values(raw.as_deref(), "provider_id");
    let providers = provider_resources(&provider_ids);
    let user_id = caller.user_id;
    let openings = app
        .store
        .call(move |db| {
            let search = OpeningSearch {
                office_id: &office_id,
                appointment_type_id: appointment_type_id.as_deref(),
                from: date,
                through: date,
                length_minutes: minutes,
                resources: &providers,
            };
            let reader = Reader { user_id: &user_id };
            let openings =
                preference_zones::find_openings(db, &reader, &search).map_err(openings_failure)?;
            let zone = local_time::building_zone(db, &office_id).map_err(zone_failure)?;
            Ok::<Vec<OpeningPayload>, ApiError>(
                openings
                    .into_iter()
                    .map(|opening| OpeningPayload {
                        starts_local: local_datetime_text(opening.starts_local(zone)),
                        ends_local: local_datetime_text(opening.ends_local(zone)),
                        in_matching_zone: opening.in_matching_zone,
                        resource: opening.resource.into(),
                    })
                    .collect(),
            )
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(openings))
}
