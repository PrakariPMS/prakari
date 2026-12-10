use axum::Json;
use axum::extract::State;
use axum::extract::rejection::JsonRejection;
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::ids::new_ulid;
use prakari::practice_preferences::{
    self, AnalyticsGoals, PerioThresholds, PracticePreferenceError,
};
use prakari::reliability::{self, ReliabilityError};

use super::{ApiError, AppState, Authenticated, payload_hash, refusal};
use crate::payload::{
    AnalyticsGoalsPayload, MenuOverlayPayload, PerioThresholdsPayload, ReliabilityPolicyPayload,
    SetAnalyticsGoalsRequest, SetMenuOverlayRequest, SetPerioThresholdsRequest,
    SetReliabilityPolicyRequest,
};

pub(super) async fn read_menu_overlay(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<MenuOverlayPayload>, ApiError> {
    let user_id = caller.user_id;
    let payload = app
        .store
        .call(move |db| {
            let reader = Reader { user_id: &user_id };
            let raw = practice_preferences::command_menu_overlay(db, &reader)
                .map_err(menu_overlay_failure)?;
            overlay_payload(raw)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(payload))
}

pub(super) async fn post_menu_overlay(
    State(app): State<AppState>,
    caller: Authenticated,
    body: Result<Json<SetMenuOverlayRequest>, JsonRejection>,
) -> Result<Json<MenuOverlayPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if matches!(body.idempotency_key.as_deref(), Some("")) {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let payload = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&body)?;
            let idempotency_key = match body.idempotency_key {
                Some(key) => key,
                None => new_ulid(db).map_err(ApiError::internal)?,
            };
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &idempotency_key,
                request_hash: &request_hash,
            };
            let serialized = match body.overlay {
                Some(value) => Some(serde_json::to_string(&value).map_err(ApiError::internal)?),
                None => None,
            };
            let stored =
                practice_preferences::set_command_menu_overlay(db, &request, serialized.as_deref())
                    .map_err(menu_overlay_failure)?;
            overlay_payload(stored)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(payload))
}

pub(super) async fn read_perio_thresholds(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<PerioThresholdsPayload>, ApiError> {
    let user_id = caller.user_id;
    let stored = app
        .store
        .call(move |db| {
            let reader = Reader { user_id: &user_id };
            practice_preferences::perio_thresholds(db, &reader).map_err(menu_overlay_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(PerioThresholdsPayload {
        perio_warn_mm: stored.perio_warn_mm,
        perio_alert_mm: stored.perio_alert_mm,
    }))
}

pub(super) async fn post_perio_thresholds(
    State(app): State<AppState>,
    caller: Authenticated,
    body: Result<Json<SetPerioThresholdsRequest>, JsonRejection>,
) -> Result<Json<PerioThresholdsPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if matches!(body.idempotency_key.as_deref(), Some("")) {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let stored = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&body)?;
            let idempotency_key = match body.idempotency_key {
                Some(key) => key,
                None => new_ulid(db).map_err(ApiError::internal)?,
            };
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &idempotency_key,
                request_hash: &request_hash,
            };
            practice_preferences::set_perio_thresholds(
                db,
                &request,
                PerioThresholds {
                    perio_warn_mm: body.perio_warn_mm,
                    perio_alert_mm: body.perio_alert_mm,
                },
            )
            .map_err(menu_overlay_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(PerioThresholdsPayload {
        perio_warn_mm: stored.perio_warn_mm,
        perio_alert_mm: stored.perio_alert_mm,
    }))
}

pub(super) async fn read_analytics_goals(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<AnalyticsGoalsPayload>, ApiError> {
    let user_id = caller.user_id;
    let stored = app
        .store
        .call(move |db| {
            let reader = Reader { user_id: &user_id };
            practice_preferences::analytics_goals(db, &reader).map_err(menu_overlay_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(stored.into()))
}

pub(super) async fn post_analytics_goals(
    State(app): State<AppState>,
    caller: Authenticated,
    body: Result<Json<SetAnalyticsGoalsRequest>, JsonRejection>,
) -> Result<Json<AnalyticsGoalsPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if matches!(body.idempotency_key.as_deref(), Some("")) {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let stored = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&body)?;
            let idempotency_key = match body.idempotency_key {
                Some(key) => key,
                None => new_ulid(db).map_err(ApiError::internal)?,
            };
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &idempotency_key,
                request_hash: &request_hash,
            };
            practice_preferences::set_analytics_goals(
                db,
                &request,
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
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(stored.into()))
}

pub(super) async fn read_reliability_policy(
    State(app): State<AppState>,
    caller: Authenticated,
) -> Result<Json<ReliabilityPolicyPayload>, ApiError> {
    let user_id = caller.user_id;
    let stored = app
        .store
        .call(move |db| {
            let reader = Reader { user_id: &user_id };
            reliability::reliability_policy(db, &reader).map_err(reliability_policy_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(stored.into()))
}

pub(super) async fn post_reliability_policy(
    State(app): State<AppState>,
    caller: Authenticated,
    body: Result<Json<SetReliabilityPolicyRequest>, JsonRejection>,
) -> Result<Json<ReliabilityPolicyPayload>, ApiError> {
    let Json(body) = body.map_err(|_| ApiError::MalformedBody)?;
    if matches!(body.idempotency_key.as_deref(), Some("")) {
        return Err(ApiError::EmptyIdempotencyKey);
    }
    let user_id = caller.user_id;
    let stored = app
        .store
        .call(move |db| {
            let request_hash = payload_hash(&body)?;
            let idempotency_key = match body.idempotency_key.clone() {
                Some(key) => key,
                None => new_ulid(db).map_err(ApiError::internal)?,
            };
            let request = CommandRequest {
                user_id: &user_id,
                idempotency_key: &idempotency_key,
                request_hash: &request_hash,
            };
            let policy = body.into_policy();
            reliability::set_reliability_policy(db, &request, &policy)
                .map_err(reliability_policy_failure)
        })
        .await
        .map_err(ApiError::internal)??;
    Ok(Json(stored.into()))
}

fn reliability_policy_failure(failure: CommandError) -> ApiError {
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
        CommandError::Reliability(ReliabilityError::InvalidPolicy(message)) => {
            refusal("invalid_reliability_policy", message)
        }
        other => ApiError::internal(other),
    }
}

fn overlay_payload(raw: Option<String>) -> Result<MenuOverlayPayload, ApiError> {
    let overlay = match raw {
        Some(text) => Some(serde_json::from_str(&text).map_err(ApiError::internal)?),
        None => None,
    };
    Ok(MenuOverlayPayload { overlay })
}

fn menu_overlay_failure(failure: CommandError) -> ApiError {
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
        CommandError::PracticePreference(PracticePreferenceError::InvalidOverlayJson) => {
            ApiError::InvalidMenuOverlay("Menu overlay must be valid JSON.".to_string())
        }
        CommandError::PracticePreference(PracticePreferenceError::OverlayNotObject) => {
            ApiError::InvalidMenuOverlay("Menu overlay must be a JSON object.".to_string())
        }
        CommandError::PracticePreference(PracticePreferenceError::OverlayTooLarge {
            limit,
            ..
        }) => ApiError::InvalidMenuOverlay(format!("Menu overlay exceeds the {limit}-byte limit.")),
        CommandError::PracticePreference(PracticePreferenceError::InvalidPerioThresholds {
            warn_mm,
            alert_mm,
        }) => ApiError::InvalidPerioThresholds(format!(
            "Perio thresholds require 1 <= warn ({warn_mm}) < alert ({alert_mm}) <= 15 mm."
        )),
        CommandError::PracticePreference(PracticePreferenceError::InvalidAnalyticsGoals(msg)) => {
            ApiError::InvalidAnalyticsGoals((*msg).to_string())
        }
        other => ApiError::internal(other),
    }
}
