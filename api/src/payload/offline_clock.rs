use prakari::dates::instant_text;
use prakari::offline_clock::{HeartbeatStatus, OfficeClockStatus, OfflineCommandInstant};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct RecordHeartbeatRequest {
    pub idempotency_key: String,
    pub office_pc_id: String,
    pub office_id: String,
    pub office_clock_utc: String,
    #[serde(default)]
    pub limit_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct HeartbeatStatusPayload {
    pub id: String,
    pub office_pc_id: String,
    pub office_id: String,
    pub office_clock_utc: String,
    pub server_clock_utc: String,
    pub skew_ms: i64,
    pub limit_ms: i64,
    pub exceeds_limit: bool,
    pub offline_writes_blocked: bool,
    pub tray_warning: Option<String>,
    pub recorded_at: String,
}

impl From<HeartbeatStatus> for HeartbeatStatusPayload {
    fn from(status: HeartbeatStatus) -> Self {
        Self {
            id: status.id,
            office_pc_id: status.office_pc_id,
            office_id: status.office_id,
            office_clock_utc: instant_text(status.office_clock_utc),
            server_clock_utc: instant_text(status.server_clock_utc),
            skew_ms: status.skew_ms,
            limit_ms: status.limit_ms,
            exceeds_limit: status.exceeds_limit,
            offline_writes_blocked: status.offline_writes_blocked,
            tray_warning: status.tray_warning,
            recorded_at: instant_text(status.recorded_at),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct OfficeClockStatusPayload {
    pub office_id: String,
    pub office_pc_id: String,
    pub skew_ms: Option<i64>,
    pub limit_ms: i64,
    pub offline_writes_blocked: bool,
    pub tray_warning: Option<String>,
    pub last_heartbeat_at: Option<String>,
    pub office_clock_utc: Option<String>,
    pub server_clock_utc: Option<String>,
}

impl From<OfficeClockStatus> for OfficeClockStatusPayload {
    fn from(status: OfficeClockStatus) -> Self {
        Self {
            office_id: status.office_id,
            office_pc_id: status.office_pc_id,
            skew_ms: status.skew_ms,
            limit_ms: status.limit_ms,
            offline_writes_blocked: status.offline_writes_blocked,
            tray_warning: status.tray_warning,
            last_heartbeat_at: status.last_heartbeat_at.map(instant_text),
            office_clock_utc: status.office_clock_utc.map(instant_text),
            server_clock_utc: status.server_clock_utc.map(instant_text),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct OfflineCommandInstantPayload {
    pub command_id: String,
    pub operation: String,
    pub raw_received_at: String,
    pub skew_ms: i64,
    pub corrected_received_at: String,
    pub flagged: bool,
}

impl From<OfflineCommandInstant> for OfflineCommandInstantPayload {
    fn from(instant: OfflineCommandInstant) -> Self {
        Self {
            command_id: instant.command_id,
            operation: instant.operation,
            raw_received_at: instant_text(instant.raw_received_at),
            skew_ms: instant.skew_ms,
            corrected_received_at: instant_text(instant.corrected_received_at),
            flagged: instant.flagged,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct OfflineClockSkewExceededPayload {
    pub error: String,
    pub message: String,
    pub office_pc_id: String,
    pub skew_ms: i64,
    pub limit_ms: i64,
}
