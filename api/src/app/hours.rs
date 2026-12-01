use axum::Json;
use axum::extract::State;
use axum::extract::rejection::JsonRejection;
use prakari::commands::{CommandError, CommandRequest};
use prakari::dates::{parse_date, parse_time_of_day};
use prakari::hours::{self, DayHours, HoursChange, HoursError, HoursSubject, TimeRange};
use prakari::local_time::ZoneError;

use super::{ApiError, AppState, Authenticated, payload_hash};
use crate::payload::{HoursSetPayload, HoursSubjectRequest, SetHoursRequest};

pub(super) async fn post_hours(
    State(app): State<AppState>,
    caller: Authenticated,
    body: Result<Json<SetHoursRequest>, JsonRejection>,
) -> Result<Json<HoursSetPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if body.idempotency_key.is_empty() {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let starts_on = parse_date(&body.starts_on).ok_or(ApiError::InvalidDate)?;
    let weeks = hours_weeks(&body)?;
    let user_id = caller.user_id;
    let set = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&body)?;
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &body.idempotency_key,
                request_hash: &request_hash,
            };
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
            hours::set_hours(db, &request, &change)
                .map(|stranded| HoursSetPayload {
                    stranded: stranded.into_iter().map(Into::into).collect(),
                })
                .map_err(hours_failure)
        })
        .await
        .map_err(ApiError::internal)??;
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
    match failure {
        CommandError::SystemUser | CommandError::UnknownUser | CommandError::Deactivated => {
            ApiError::Unauthenticated
        }
        CommandError::Forbidden { .. } => ApiError::Forbidden,
        CommandError::IdempotencyKeyReused { .. } => ApiError::Conflict("idempotency_key_reused"),
        CommandError::OfflineClockSkewExceeded {
            office_pc_id,
            skew_ms,
            limit_ms,
        } => ApiError::offline_clock_skew_exceeded(office_pc_id, skew_ms, limit_ms),
        CommandError::Hours(HoursError::UnreadableResult) => {
            ApiError::internal(CommandError::Hours(HoursError::UnreadableResult))
        }
        CommandError::Hours(failure) => ApiError::Refused {
            code: failure.code(),
            message: failure.sentence().to_string(),
            visit: None,
        },
        CommandError::Zone(ZoneError::UnknownOffice | ZoneError::UnknownPractice) => {
            ApiError::NotFound
        }
        other => ApiError::internal(other),
    }
}
