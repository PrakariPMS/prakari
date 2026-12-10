use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, TS)]
pub struct MenuOverlayPayload {
    #[ts(type = "Record<string, unknown> | null")]
    pub overlay: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SetMenuOverlayRequest {
    #[serde(default)]
    #[ts(optional)]
    pub idempotency_key: Option<String>,
    #[ts(type = "Record<string, unknown> | null")]
    pub overlay: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct PerioThresholdsPayload {
    pub perio_warn_mm: u8,
    pub perio_alert_mm: u8,
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SetPerioThresholdsRequest {
    #[serde(default)]
    #[ts(optional)]
    pub idempotency_key: Option<String>,
    pub perio_warn_mm: u8,
    pub perio_alert_mm: u8,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct AnalyticsGoalsPayload {
    #[ts(type = "number | null")]
    pub monthly_production_goal_cents: Option<i64>,
    pub collection_rate_target_pct: Option<u8>,
    pub case_acceptance_target_pct: Option<u8>,
    pub hygiene_reappointment_target_pct: Option<u8>,
    pub schedule_utilization_target_pct: Option<u8>,
    pub no_show_rate_max_pct: Option<u8>,
}

impl From<prakari::practice_preferences::AnalyticsGoals> for AnalyticsGoalsPayload {
    fn from(value: prakari::practice_preferences::AnalyticsGoals) -> Self {
        Self {
            monthly_production_goal_cents: value.monthly_production_goal_cents,
            collection_rate_target_pct: value.collection_rate_target_pct,
            case_acceptance_target_pct: value.case_acceptance_target_pct,
            hygiene_reappointment_target_pct: value.hygiene_reappointment_target_pct,
            schedule_utilization_target_pct: value.schedule_utilization_target_pct,
            no_show_rate_max_pct: value.no_show_rate_max_pct,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SetAnalyticsGoalsRequest {
    #[serde(default)]
    #[ts(optional)]
    pub idempotency_key: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable, type = "number | null")]
    pub monthly_production_goal_cents: Option<i64>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub collection_rate_target_pct: Option<u8>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub case_acceptance_target_pct: Option<u8>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub hygiene_reappointment_target_pct: Option<u8>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub schedule_utilization_target_pct: Option<u8>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub no_show_rate_max_pct: Option<u8>,
}
