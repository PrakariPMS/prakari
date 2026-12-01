use serde::Serialize;
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum OverallReplicationStatusPayload {
    Disabled,
    Healthy,
    Lagging,
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PracticeReplicationStatePayload {
    Healthy,
    Lagging,
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ReplicationAlertSeverityPayload {
    Warning,
    Critical,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct PracticeReplicationStatusPayload {
    pub practice_id: String,
    pub s3_path: String,
    pub state: PracticeReplicationStatePayload,
    pub lag_seconds: Option<u64>,
    pub last_sync_at: Option<String>,
    pub txid: Option<u64>,
    pub shadow_wal_size_bytes: Option<u64>,
    pub sync_count: u64,
    pub sync_error_count: u64,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ReplicationAlertPayload {
    pub practice_id: String,
    pub severity: ReplicationAlertSeverityPayload,
    pub state: PracticeReplicationStatePayload,
    pub lag_seconds: Option<u64>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct HostedReplicationStatusPayload {
    pub enabled: bool,
    pub overall_status: OverallReplicationStatusPayload,
    pub practices: Vec<PracticeReplicationStatusPayload>,
    pub alerts: Vec<ReplicationAlertPayload>,
}
