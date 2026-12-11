use axum::Json;
use axum::extract::State;
use axum::routing::get;
use prakari::commands::{CommandError, CommandRequest};
use prakari::ids::new_ulid;
use prakari::practice_preferences::{
    self, AnalyticsGoals, PerioThresholds, PracticePreferenceError,
};
use prakari::reliability::{self, ReliabilityError};

use super::{
    ApiError, ApiRoutes, AppState, Authenticated, IdempotencyMapping, StrictJson,
    map_common_command_error, refusal,
};
use crate::payload::{
    AnalyticsGoalsPayload, MenuOverlayPayload, PerioThresholdsPayload, ReliabilityPolicyPayload,
    SetAnalyticsGoalsRequest, SetMenuOverlayRequest, SetPerioThresholdsRequest,
    SetReliabilityPolicyRequest,
};

pub(super) fn routes() -> ApiRoutes {
    ApiRoutes::new()
        .route(
            "/practice/menu-overlay",
            get(read_menu_overlay).post(post_menu_overlay),
        )
        .route(
            "/practice/perio-thresholds",
            get(read_perio_thresholds).post(post_perio_thresholds),
        )
        .route(
            "/practice/analytics-goals",
            get(read_analytics_goals).post(post_analytics_goals),
        )
        .route(
            "/practice/reliability-policy",
            get(read_reliability_policy).post(post_reliability_policy),
        )
}

async fn run_optional_key_command<T, F>(
    app: &AppState,
    caller: Authenticated,
    idempotency_key: Option<String>,
    request_hash: Result<String, ApiError>,
    f: F,
) -> Result<T, ApiError>
where
    T: Send + 'static,
    F: FnOnce(&prakari::db::Db, &CommandRequest<'_>) -> Result<T, ApiError> + Send + 'static,
{
    if matches!(idempotency_key.as_deref(), Some("")) {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let request_hash = request_hash?;
    app.run_call(move |db| {
        let key = match idempotency_key {
            Some(key) => key,
            None => new_ulid(db).map_err(ApiError::internal)?,
        };
        let request = CommandRequest {
            user_id: &caller.user_id,
            idempotency_key: &key,
            request_hash: &request_hash,
        };
        f(db, &request)
    })
    .await
}

async fn read_menu_overlay(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<MenuOverlayPayload>, ApiError> {
    let payload = app
        .run_read(caller, |db, reader| {
            let raw = practice_preferences::command_menu_overlay(db, reader)
                .map_err(menu_overlay_failure)?;
            overlay_payload(raw)
        })
        .await?;
    Ok(Json(payload))
}

async fn post_menu_overlay(
    State(app): State<AppState>,
    caller: Authenticated,
    StrictJson(body): StrictJson<SetMenuOverlayRequest>,
) -> Result<Json<MenuOverlayPayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let payload = run_optional_key_command(
        &app,
        caller,
        key,
        AppState::hash(&body),
        move |db, request| {
            let serialized = match body.overlay {
                Some(value) => Some(serde_json::to_string(&value).map_err(ApiError::internal)?),
                None => None,
            };
            let stored =
                practice_preferences::set_command_menu_overlay(db, request, serialized.as_deref())
                    .map_err(menu_overlay_failure)?;
            overlay_payload(stored)
        },
    )
    .await?;
    Ok(Json(payload))
}

async fn read_perio_thresholds(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<PerioThresholdsPayload>, ApiError> {
    let stored = app
        .run_read(caller, |db, reader| {
            practice_preferences::perio_thresholds(db, reader).map_err(menu_overlay_failure)
        })
        .await?;
    Ok(Json(PerioThresholdsPayload {
        perio_warn_mm: stored.perio_warn_mm,
        perio_alert_mm: stored.perio_alert_mm,
    }))
}

async fn post_perio_thresholds(
    State(app): State<AppState>,
    caller: Authenticated,
    StrictJson(body): StrictJson<SetPerioThresholdsRequest>,
) -> Result<Json<PerioThresholdsPayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let stored = run_optional_key_command(
        &app,
        caller,
        key,
        AppState::hash(&body),
        move |db, request| {
            practice_preferences::set_perio_thresholds(
                db,
                request,
                PerioThresholds {
                    perio_warn_mm: body.perio_warn_mm,
                    perio_alert_mm: body.perio_alert_mm,
                },
            )
            .map_err(menu_overlay_failure)
        },
    )
    .await?;
    Ok(Json(PerioThresholdsPayload {
        perio_warn_mm: stored.perio_warn_mm,
        perio_alert_mm: stored.perio_alert_mm,
    }))
}

async fn read_analytics_goals(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<AnalyticsGoalsPayload>, ApiError> {
    let stored = app
        .run_read(caller, |db, reader| {
            practice_preferences::analytics_goals(db, reader).map_err(menu_overlay_failure)
        })
        .await?;
    Ok(Json(stored.into()))
}

async fn post_analytics_goals(
    State(app): State<AppState>,
    caller: Authenticated,
    StrictJson(body): StrictJson<SetAnalyticsGoalsRequest>,
) -> Result<Json<AnalyticsGoalsPayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let stored = run_optional_key_command(
        &app,
        caller,
        key,
        AppState::hash(&body),
        move |db, request| {
            practice_preferences::set_analytics_goals(
                db,
                request,
                AnalyticsGoals {
                    monthly_production_goal_cents: body.monthly_production_goal_cents,
                    collection_rate_target_pct: body.collection_rate_target_pct,
                    case_acceptance_target_pct: body.case_acceptance_target_pct,
                    hygiene_reappointment_target_pct: body.hygiene_reappointment_target_pct,
                    schedule_utilization_target_pct: body.schedule_utilization_target_pct,
                    no_show_rate_max_pct: body.no_show_rate_max_pct,
                },
            )
            .map_err(menu_overlay_failure)
        },
    )
    .await?;
    Ok(Json(stored.into()))
}

async fn read_reliability_policy(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<ReliabilityPolicyPayload>, ApiError> {
    let stored = app
        .run_read(caller, |db, reader| {
            reliability::reliability_policy(db, reader).map_err(reliability_policy_failure)
        })
        .await?;
    Ok(Json(stored.into()))
}

async fn post_reliability_policy(
    State(app): State<AppState>,
    caller: Authenticated,
    StrictJson(body): StrictJson<SetReliabilityPolicyRequest>,
) -> Result<Json<ReliabilityPolicyPayload>, ApiError> {
    let key = body.idempotency_key.clone();
    let stored = run_optional_key_command(
        &app,
        caller,
        key,
        AppState::hash(&body),
        move |db, request| {
            let policy = body.into_policy();
            reliability::set_reliability_policy(db, request, &policy)
                .map_err(reliability_policy_failure)
        },
    )
    .await?;
    Ok(Json(stored.into()))
}

fn reliability_policy_failure(failure: CommandError) -> ApiError {
    map_common_command_error(failure, IdempotencyMapping::Conflict, |other| match other {
        CommandError::Reliability(ReliabilityError::InvalidPolicy(message)) => {
            refusal("invalid_reliability_policy", message)
        }
        other => ApiError::internal(other),
    })
}

fn overlay_payload(raw: Option<String>) -> Result<MenuOverlayPayload, ApiError> {
    let overlay = match raw {
        Some(text) => Some(serde_json::from_str(&text).map_err(ApiError::internal)?),
        None => None,
    };
    Ok(MenuOverlayPayload { overlay })
}

fn menu_overlay_failure(failure: CommandError) -> ApiError {
    map_common_command_error(failure, IdempotencyMapping::Conflict, |other| match other {
        CommandError::PracticePreference(error) => match error {
            PracticePreferenceError::InvalidOverlayJson => {
                ApiError::InvalidMenuOverlay("Menu overlay must be valid JSON.".to_string())
            }
            PracticePreferenceError::OverlayNotObject => {
                ApiError::InvalidMenuOverlay("Menu overlay must be a JSON object.".to_string())
            }
            PracticePreferenceError::OverlayTooLarge { limit, .. } => ApiError::InvalidMenuOverlay(
                format!("Menu overlay exceeds the {limit}-byte limit."),
            ),
            PracticePreferenceError::InvalidPerioThresholds { warn_mm, alert_mm } => {
                ApiError::InvalidPerioThresholds(format!(
                    "Perio thresholds require 1 <= warn ({warn_mm}) < alert ({alert_mm}) <= 15 mm."
                ))
            }
            PracticePreferenceError::InvalidAnalyticsGoals(msg) => {
                ApiError::InvalidAnalyticsGoals((*msg).to_string())
            }
            PracticePreferenceError::Database(err) => ApiError::internal(err),
        },
        other => ApiError::internal(other),
    })
}
