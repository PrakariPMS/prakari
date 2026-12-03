use prakari::api_clients::{
    ApiClientLogEntry, ApiClientSummary, CreatedApiClient, V1AppointmentRow, V1ProductionRow,
};
use prakari::dates::instant_text;
use prakari::imaging_bridge::IngestedImage;
use prakari::integrations::{
    IntegrationAction, IntegrationAlert, IntegrationSummary, IntegrationSyncRecord, RerunResult,
    SyncRecordAction,
};
use prakari::payloads::DocumentKindPayload;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct CreateApiClientRequest {
    pub idempotency_key: String,
    pub name: String,
    pub scopes: Vec<String>,
    #[serde(default)]
    pub office_id: Option<String>,
    #[serde(default)]
    pub acting_user_id: Option<String>,
    #[serde(default)]
    pub rate_limit_per_minute: Option<i64>,
    #[serde(default)]
    pub sandbox: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ApiClientActionRequest {
    pub idempotency_key: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct CreatedApiClientPayload {
    pub id: String,
    pub name: String,
    pub key_prefix: String,
    pub token: Option<String>,
    pub scopes: Vec<String>,
    pub office_id: Option<String>,
    pub rate_limit_per_minute: i64,
    pub sandbox: bool,
    pub created_at: String,
}

impl From<CreatedApiClient> for CreatedApiClientPayload {
    fn from(client: CreatedApiClient) -> Self {
        Self {
            id: client.id,
            name: client.name,
            key_prefix: client.key_prefix,
            token: client.token,
            scopes: client.scopes,
            office_id: client.office_id,
            rate_limit_per_minute: client.rate_limit_per_minute,
            sandbox: client.sandbox,
            created_at: instant_text(client.created_at),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ApiClientLogPayload {
    pub id: String,
    pub method: String,
    pub path: String,
    pub status: i64,
    pub rate_limited: bool,
    pub occurred_at: String,
}

impl From<ApiClientLogEntry> for ApiClientLogPayload {
    fn from(entry: ApiClientLogEntry) -> Self {
        Self {
            id: entry.id,
            method: entry.method,
            path: entry.path,
            status: entry.status,
            rate_limited: entry.rate_limited,
            occurred_at: instant_text(entry.occurred_at),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ApiClientPayload {
    pub id: String,
    pub name: String,
    pub key_prefix: String,
    pub scopes: Vec<String>,
    pub office_id: Option<String>,
    pub office_name: Option<String>,
    pub rate_limit_per_minute: i64,
    pub sandbox: bool,
    pub created_at: String,
    pub revoked_at: Option<String>,
    pub total_requests: i64,
    pub rate_limited_requests: i64,
    pub recent_logs: Vec<ApiClientLogPayload>,
}

impl From<ApiClientSummary> for ApiClientPayload {
    fn from(client: ApiClientSummary) -> Self {
        Self {
            id: client.id,
            name: client.name,
            key_prefix: client.key_prefix,
            scopes: client.scopes,
            office_id: client.office_id,
            office_name: client.office_name,
            rate_limit_per_minute: client.rate_limit_per_minute,
            sandbox: client.sandbox,
            created_at: instant_text(client.created_at),
            revoked_at: client.revoked_at.map(instant_text),
            total_requests: client.total_requests,
            rate_limited_requests: client.rate_limited_requests,
            recent_logs: client
                .recent_logs
                .into_iter()
                .map(ApiClientLogPayload::from)
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ApiClientRevokedPayload {
    pub id: String,
}

#[derive(Debug, Clone, Copy, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum IntegrationActionPayload {
    Rerun,
    Pause,
    Resume,
}

impl From<IntegrationAction> for IntegrationActionPayload {
    fn from(action: IntegrationAction) -> Self {
        match action {
            IntegrationAction::Rerun => Self::Rerun,
            IntegrationAction::Pause => Self::Pause,
            IntegrationAction::Resume => Self::Resume,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SyncRecordActionPayload {
    Rerun,
}

impl From<SyncRecordAction> for SyncRecordActionPayload {
    fn from(action: SyncRecordAction) -> Self {
        match action {
            SyncRecordAction::Rerun => Self::Rerun,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct IntegrationAlertPayload {
    pub id: i64,
    pub user_id: String,
    pub user_name: String,
    pub role_name: String,
    pub message: String,
    pub created_at: String,
    pub read_at: Option<String>,
}

impl From<IntegrationAlert> for IntegrationAlertPayload {
    fn from(alert: IntegrationAlert) -> Self {
        Self {
            id: alert.id,
            user_id: alert.user_id,
            user_name: alert.user_name,
            role_name: alert.role_name,
            message: alert.message,
            created_at: instant_text(alert.created_at),
            read_at: alert.read_at.map(instant_text),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct IntegrationSyncRecordPayload {
    pub id: String,
    pub entity_type: String,
    pub entity_id: String,
    pub status: String,
    pub error_message: Option<String>,
    pub attempts: i64,
    pub last_attempt_at: Option<String>,
    pub synced_at: Option<String>,
    pub allowed_actions: Vec<SyncRecordActionPayload>,
}

impl From<IntegrationSyncRecord> for IntegrationSyncRecordPayload {
    fn from(record: IntegrationSyncRecord) -> Self {
        Self {
            id: record.id,
            entity_type: record.entity_type,
            entity_id: record.entity_id,
            status: record.status.as_str().to_string(),
            error_message: record.error_message,
            attempts: record.attempts,
            last_attempt_at: record.last_attempt_at.map(instant_text),
            synced_at: record.synced_at.map(instant_text),
            allowed_actions: record
                .allowed_actions
                .into_iter()
                .map(SyncRecordActionPayload::from)
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct IntegrationPayload {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub alert_role_name: String,
    pub status: String,
    pub last_success_at: Option<String>,
    pub last_failure_at: Option<String>,
    pub last_error: Option<String>,
    pub allowed_actions: Vec<IntegrationActionPayload>,
    pub unsynced_records: Vec<IntegrationSyncRecordPayload>,
    pub active_alerts: Vec<IntegrationAlertPayload>,
}

impl From<IntegrationSummary> for IntegrationPayload {
    fn from(summary: IntegrationSummary) -> Self {
        Self {
            id: summary.id,
            name: summary.name,
            kind: summary.kind.as_str().to_string(),
            alert_role_name: summary.alert_role_name,
            status: summary.status.as_str().to_string(),
            last_success_at: summary.last_success_at.map(instant_text),
            last_failure_at: summary.last_failure_at.map(instant_text),
            last_error: summary.last_error,
            allowed_actions: summary
                .allowed_actions
                .into_iter()
                .map(IntegrationActionPayload::from)
                .collect(),
            unsynced_records: summary
                .unsynced_records
                .into_iter()
                .map(IntegrationSyncRecordPayload::from)
                .collect(),
            active_alerts: summary
                .active_alerts
                .into_iter()
                .map(IntegrationAlertPayload::from)
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct IntegrationActionRequest {
    pub idempotency_key: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct IntegrationRerunPayload {
    pub integration_id: String,
    pub rerun_count: usize,
    pub status: String,
    pub last_success_at: String,
}

impl From<RerunResult> for IntegrationRerunPayload {
    fn from(result: RerunResult) -> Self {
        Self {
            integration_id: result.integration_id,
            rerun_count: result.rerun_count,
            status: result.status.as_str().to_string(),
            last_success_at: instant_text(result.last_success_at),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct IntegrationStatePayload {
    pub integration_id: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct V1SandboxStatusPayload {
    pub api_version: &'static str,
    pub environment: &'static str,
    pub sandbox: bool,
    pub client_id: String,
    pub client_name: String,
    pub scopes: Vec<String>,
    pub rate_limit_per_minute: i64,
    pub remaining_in_window: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct V1ProductionRowPayload {
    pub provider_id: Option<String>,
    pub provider_name: String,
    pub gross_cents: i64,
    pub adjustment_cents: i64,
    pub net_cents: i64,
}

impl From<V1ProductionRow> for V1ProductionRowPayload {
    fn from(row: V1ProductionRow) -> Self {
        Self {
            provider_id: row.provider_id,
            provider_name: row.provider_name,
            gross_cents: row.gross_cents,
            adjustment_cents: row.adjustment_cents,
            net_cents: row.net_cents,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct V1AppointmentRowPayload {
    pub id: String,
    pub office_id: String,
    pub patient_id: String,
    pub provider_id: Option<String>,
    pub operatory_id: Option<String>,
    pub starts_local: String,
    pub ends_local: String,
    pub status: String,
    pub confirmation: String,
    pub flow: Option<String>,
}

impl From<V1AppointmentRow> for V1AppointmentRowPayload {
    fn from(row: V1AppointmentRow) -> Self {
        Self {
            id: row.id,
            office_id: row.office_id,
            patient_id: row.patient_id,
            provider_id: row.provider_id,
            operatory_id: row.operatory_id,
            starts_local: row.starts_local,
            ends_local: row.ends_local,
            status: row.status,
            confirmation: row.confirmation,
            flow: row.flow,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct V1BookAppointmentRequest {
    pub idempotency_key: String,
    pub office_id: String,
    pub patient_id: String,
    #[serde(default)]
    pub operatory_id: Option<String>,
    #[serde(default)]
    pub provider_id: Option<String>,
    pub starts_local: String,
    pub ends_local: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct V1BookedAppointmentPayload {
    pub appointment_id: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct V1PaymentRequest {
    pub idempotency_key: String,
    pub patient_id: String,
    pub tender: String,
    pub amount_cents: i64,
    #[serde(default)]
    pub source: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct V1PaymentPayload {
    pub receipt_id: String,
    pub allocated_cents: i64,
    pub credit_cents: i64,
    pub balance_after_cents: i64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct V1IngestImageRequest {
    pub idempotency_key: String,
    #[serde(default)]
    pub chart_id: Option<String>,
    #[serde(default)]
    pub patient_id: Option<String>,
    #[serde(default)]
    pub teeth: Vec<String>,
    #[serde(default)]
    pub tooth: Option<String>,
    pub kind: DocumentKindPayload,
    #[serde(default)]
    pub acquired_on: Option<String>,
    #[serde(default)]
    pub provider_id: Option<String>,
    #[serde(default)]
    pub procedure_id: Option<String>,
    pub file_name: String,
    pub content_base64: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct V1IngestedImagePayload {
    pub document_id: String,
    pub chart_id: String,
    pub patient_id: String,
    pub relative_path: String,
    pub checksum: String,
    pub kind: String,
    pub media_type: String,
    pub teeth: Vec<String>,
    pub file_url: String,
}

impl From<IngestedImage> for V1IngestedImagePayload {
    fn from(image: IngestedImage) -> Self {
        let file_url = format!(
            "/api/charts/{}/documents/{}/file",
            image.chart_id, image.document_id
        );
        Self {
            document_id: image.document_id,
            chart_id: image.chart_id,
            patient_id: image.patient_id,
            relative_path: image.relative_path,
            checksum: image.checksum,
            kind: image.kind,
            media_type: image.media_type,
            teeth: image.teeth,
            file_url,
        }
    }
}
