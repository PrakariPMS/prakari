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
