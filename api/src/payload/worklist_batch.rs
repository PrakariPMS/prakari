use prakari::dates::{SqlDate, parse_date};
use prakari::messaging::{MessagingChannel, MessagingPurpose};
use prakari::outreach::{ContactOutcome, ContactPurpose};
use prakari::tasks::TaskPriority;
use prakari::worklist_batch::{
    BatchActionSpec, BatchPreviewRow, BatchSkipReason, BatchSkippedRow, WorklistBatchPolicy,
    WorklistBatchPreview, WorklistBatchResult, WorklistBatchTarget,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::SavedWorklistFiltersPayload;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum WorklistBatchTargetPayload {
    Saved {
        worklist_id: String,
    },
    BuiltIn {
        report_name: String,
        #[serde(default)]
        filters: Box<SavedWorklistFiltersPayload>,
    },
}

impl From<WorklistBatchTargetPayload> for WorklistBatchTarget {
    fn from(value: WorklistBatchTargetPayload) -> Self {
        match value {
            WorklistBatchTargetPayload::Saved { worklist_id } => {
                WorklistBatchTarget::Saved { worklist_id }
            }
            WorklistBatchTargetPayload::BuiltIn {
                report_name,
                filters,
            } => WorklistBatchTarget::BuiltIn {
                report_name,
                filters: Box::new((*filters).into()),
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum BatchContactPurposePayload {
    Recall,
    Treatment,
    Reactivation,
}

impl From<BatchContactPurposePayload> for ContactPurpose {
    fn from(value: BatchContactPurposePayload) -> Self {
        match value {
            BatchContactPurposePayload::Recall => ContactPurpose::Recall,
            BatchContactPurposePayload::Treatment => ContactPurpose::Treatment,
            BatchContactPurposePayload::Reactivation => ContactPurpose::Reactivation,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum BatchContactOutcomePayload {
    WillCall,
    LeftMessage,
    NoAnswer,
    Declined,
    Booked,
}

impl From<BatchContactOutcomePayload> for ContactOutcome {
    fn from(value: BatchContactOutcomePayload) -> Self {
        match value {
            BatchContactOutcomePayload::WillCall => ContactOutcome::WillCall,
            BatchContactOutcomePayload::LeftMessage => ContactOutcome::LeftMessage,
            BatchContactOutcomePayload::NoAnswer => ContactOutcome::NoAnswer,
            BatchContactOutcomePayload::Declined => ContactOutcome::Declined,
            BatchContactOutcomePayload::Booked => ContactOutcome::Booked,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum BatchMessageChannelPayload {
    Sms,
    Email,
    Phone,
}

impl From<BatchMessageChannelPayload> for MessagingChannel {
    fn from(value: BatchMessageChannelPayload) -> Self {
        match value {
            BatchMessageChannelPayload::Sms => MessagingChannel::Sms,
            BatchMessageChannelPayload::Email => MessagingChannel::Email,
            BatchMessageChannelPayload::Phone => MessagingChannel::Phone,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum BatchMessagePurposePayload {
    AppointmentReminders,
    Recall,
    Marketing,
}

impl From<BatchMessagePurposePayload> for MessagingPurpose {
    fn from(value: BatchMessagePurposePayload) -> Self {
        match value {
            BatchMessagePurposePayload::AppointmentReminders => {
                MessagingPurpose::AppointmentReminders
            }
            BatchMessagePurposePayload::Recall => MessagingPurpose::Recall,
            BatchMessagePurposePayload::Marketing => MessagingPurpose::Marketing,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum BatchActionSpecPayload {
    RecordOutreach {
        purpose: BatchContactPurposePayload,
        outcome: BatchContactOutcomePayload,
    },
    QueueMessage {
        channel: BatchMessageChannelPayload,
        purpose: BatchMessagePurposePayload,
        payload: String,
    },
    CreateStaffTask {
        title: String,
        #[serde(default)]
        notes: Option<String>,
        priority: super::TaskPriorityPayload,
        #[serde(default)]
        assigned_user_id: Option<String>,
        #[serde(default)]
        assigned_role_id: Option<String>,
        #[serde(default)]
        due_on: Option<String>,
        #[serde(default)]
        office_id: Option<String>,
    },
}

impl BatchActionSpecPayload {
    pub fn into_core(self) -> Result<BatchActionSpec, &'static str> {
        match self {
            BatchActionSpecPayload::RecordOutreach { purpose, outcome } => {
                Ok(BatchActionSpec::RecordOutreach {
                    purpose: purpose.into(),
                    outcome: outcome.into(),
                })
            }
            BatchActionSpecPayload::QueueMessage {
                channel,
                purpose,
                payload,
            } => Ok(BatchActionSpec::QueueMessage {
                channel: channel.into(),
                purpose: purpose.into(),
                payload,
            }),
            BatchActionSpecPayload::CreateStaffTask {
                title,
                notes,
                priority,
                assigned_user_id,
                assigned_role_id,
                due_on,
                office_id,
            } => {
                let parsed_due = match due_on.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    Some(raw) => Some(SqlDate(parse_date(raw).ok_or("invalid_date")?)),
                    None => None,
                };
                let core_priority = match priority {
                    super::TaskPriorityPayload::Urgent => TaskPriority::Urgent,
                    super::TaskPriorityPayload::Important => TaskPriority::Important,
                    super::TaskPriorityPayload::Fyi => TaskPriority::Fyi,
                };
                Ok(BatchActionSpec::CreateStaffTask {
                    title,
                    notes,
                    priority: core_priority,
                    assigned_user_id,
                    assigned_role_id,
                    due_on: parsed_due,
                    office_id,
                })
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum BatchSkipReasonPayload {
    MissingPatient,
    DuplicatePatient,
    Deceased,
    OutreachStop,
    ConsentRevoked,
    NoConsent,
    MissingContactPoint,
    ChannelPreference,
}

impl From<BatchSkipReason> for BatchSkipReasonPayload {
    fn from(value: BatchSkipReason) -> Self {
        match value {
            BatchSkipReason::MissingPatient => BatchSkipReasonPayload::MissingPatient,
            BatchSkipReason::DuplicatePatient => BatchSkipReasonPayload::DuplicatePatient,
            BatchSkipReason::Deceased => BatchSkipReasonPayload::Deceased,
            BatchSkipReason::OutreachStop => BatchSkipReasonPayload::OutreachStop,
            BatchSkipReason::ConsentRevoked => BatchSkipReasonPayload::ConsentRevoked,
            BatchSkipReason::NoConsent => BatchSkipReasonPayload::NoConsent,
            BatchSkipReason::MissingContactPoint => BatchSkipReasonPayload::MissingContactPoint,
            BatchSkipReason::ChannelPreference => BatchSkipReasonPayload::ChannelPreference,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct BatchPreviewRowPayload {
    pub row_key: String,
    pub patient_id: Option<String>,
    pub patient_name: Option<String>,
    pub office_id: Option<String>,
    pub summary: String,
}

impl From<BatchPreviewRow> for BatchPreviewRowPayload {
    fn from(value: BatchPreviewRow) -> Self {
        Self {
            row_key: value.row_key,
            patient_id: value.patient_id,
            patient_name: value.patient_name,
            office_id: value.office_id,
            summary: value.summary,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct BatchSkippedRowPayload {
    pub row_key: String,
    pub patient_id: Option<String>,
    pub patient_name: Option<String>,
    pub reason: BatchSkipReasonPayload,
    pub detail: String,
}

impl From<BatchSkippedRow> for BatchSkippedRowPayload {
    fn from(value: BatchSkippedRow) -> Self {
        Self {
            row_key: value.row_key,
            patient_id: value.patient_id,
            patient_name: value.patient_name,
            reason: value.reason.into(),
            detail: value.detail,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct WorklistBatchPreviewPayload {
    pub source_title: String,
    pub action_kind: String,
    pub preview_hash: String,
    pub max_batch_size: usize,
    pub exceeds_cap: bool,
    pub total_matched: usize,
    pub eligible_count: usize,
    pub skipped_outreach_stop: usize,
    pub skipped_consent: usize,
    pub skipped_missing_contact: usize,
    pub skipped_other: usize,
    pub eligible: Vec<BatchPreviewRowPayload>,
    pub skipped: Vec<BatchSkippedRowPayload>,
}

impl From<WorklistBatchPreview> for WorklistBatchPreviewPayload {
    fn from(value: WorklistBatchPreview) -> Self {
        Self {
            source_title: value.source_title,
            action_kind: value.action_kind,
            preview_hash: value.preview_hash,
            max_batch_size: value.max_batch_size,
            exceeds_cap: value.exceeds_cap,
            total_matched: value.total_matched,
            eligible_count: value.eligible_count,
            skipped_outreach_stop: value.skipped_outreach_stop,
            skipped_consent: value.skipped_consent,
            skipped_missing_contact: value.skipped_missing_contact,
            skipped_other: value.skipped_other,
            eligible: value.eligible.into_iter().map(Into::into).collect(),
            skipped: value.skipped.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct WorklistBatchResultPayload {
    pub batch_run_id: String,
    pub action_kind: String,
    pub preview_hash: String,
    pub succeeded: usize,
    pub skipped_consent: usize,
    pub skipped_outreach_stop: usize,
    pub skipped_missing_contact: usize,
    pub skipped_other: usize,
    pub failed: usize,
    pub created_ids: Vec<String>,
    pub skipped: Vec<BatchSkippedRowPayload>,
}

impl From<WorklistBatchResult> for WorklistBatchResultPayload {
    fn from(value: WorklistBatchResult) -> Self {
        Self {
            batch_run_id: value.batch_run_id,
            action_kind: value.action_kind,
            preview_hash: value.preview_hash,
            succeeded: value.succeeded,
            skipped_consent: value.skipped_consent,
            skipped_outreach_stop: value.skipped_outreach_stop,
            skipped_missing_contact: value.skipped_missing_contact,
            skipped_other: value.skipped_other,
            failed: value.failed,
            created_ids: value.created_ids,
            skipped: value.skipped.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct WorklistBatchPolicyPayload {
    pub max_batch_size: usize,
}

impl From<WorklistBatchPolicy> for WorklistBatchPolicyPayload {
    fn from(value: WorklistBatchPolicy) -> Self {
        Self {
            max_batch_size: value.max_batch_size,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct PreviewWorklistBatchRequest {
    pub target: WorklistBatchTargetPayload,
    pub action: BatchActionSpecPayload,
}

#[derive(Debug, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ExecuteWorklistBatchRequest {
    pub idempotency_key: String,
    pub target: WorklistBatchTargetPayload,
    pub action: BatchActionSpecPayload,
    pub preview_hash: String,
}

#[derive(Debug, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SetWorklistBatchPolicyRequest {
    pub idempotency_key: String,
    pub max_batch_size: usize,
}
