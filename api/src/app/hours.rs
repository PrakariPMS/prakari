use axum::Json;
use axum::extract::State;
use axum::routing::post;
use prakari::commands::CommandError;
use prakari::dates::{parse_date, parse_time_of_day};
use prakari::hours::{self, DayHours, HoursChange, HoursError, HoursSubject, TimeRange};

use super::{
    ApiError, ApiRoutes, AppState, Authenticated, IdempotencyMapping, StrictJson,
    map_common_command_error, refusal, require_idempotency_key, zone_failure,
};
use crate::payload::{HoursSetPayload, HoursSubjectRequest, SetHoursRequest};

pub(super) fn routes() -> ApiRoutes {
    ApiRoutes::new().route("/hours", post(post_hours))
}

async fn post_hours(
    State(app): State<AppState>,
    caller: Authenticated,
    StrictJson(body): StrictJson<SetHoursRequest>,
) -> Result<Json<HoursSetPayload>, ApiError> {
    require_idempotency_key(&body.idempotency_key)?;
    let starts_on = parse_date(&body.starts_on).ok_or(ApiError::InvalidDate)?;
    let weeks = hours_weeks(&body)?;
    let key = body.idempotency_key.clone();
    let set = app
        .run_command(caller, key, AppState::hash(&body), move |db, request| {
            let subject = match &body.subject {
                HoursSubjectRequest::Office {} => HoursSubject::Office,
                HoursSubjectRequest::Provider { id } => HoursSubject::Provider(id),
                HoursSubjectRequest::Operatory { id } => HoursSubject::Operatory(id),
            };
            let change = HoursChange {
                office_id: &body.office_id,
                subject,
                starts_on,
                weeks: &weeks,
            };
            hours::set_hours(db, request, &change)
                .map(|stranded| HoursSetPayload {
                    stranded: stranded.into_iter().map(Into::into).collect(),
                })
                .map_err(hours_failure)
        })
        .await?;
    Ok(Json(set))
}

fn hours_weeks(body: &SetHoursRequest) -> Result<Vec<Vec<DayHours>>, ApiError> {
    body.weeks
        .iter()
        .map(|week| {
            week.iter()
                .map(|day| {
                    let ranges = day
                        .ranges
                        .iter()
                        .map(|range| {
                            Ok(TimeRange {
                                starts: parse_time_of_day(&range.starts)
                                    .ok_or(ApiError::MalformedBody)?,
                                ends: parse_time_of_day(&range.ends)
                                    .ok_or(ApiError::MalformedBody)?,
                            })
                        })
                        .collect::<Result<Vec<_>, ApiError>>()?;
                    Ok(DayHours {
                        weekday: day.weekday,
                        ranges,
                    })
                })
                .collect()
        })
        .collect()
}

pub(super) fn hours_failure(failure: CommandError) -> ApiError {
    map_common_command_error(failure, IdempotencyMapping::Conflict, |other| match other {
        CommandError::Hours(HoursError::UnreadableResult) => {
            ApiError::internal(CommandError::Hours(HoursError::UnreadableResult))
        }
        CommandError::Hours(failure) => refusal(failure.code(), failure.sentence()),
        CommandError::Zone(error) => zone_failure(error),
        other => ApiError::internal(other),
    })
}
