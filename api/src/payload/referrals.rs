use prakari::dates::date_text;
use prakari::referrals::{
    IncomingReferralRecorded, IncomingReferralView, OutgoingReferralView, ReferralAction,
    ReferralDirection, ReferralDocumentSummary, ReferralProvider, ReferralProviderSet,
    ReferralState, ReferralUrgency,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ReferralDirectionPayload {
    Outgoing,
    Incoming,
    Both,
}

impl From<ReferralDirection> for ReferralDirectionPayload {
    fn from(direction: ReferralDirection) -> Self {
        match direction {
            ReferralDirection::Outgoing => Self::Outgoing,
            ReferralDirection::Incoming => Self::Incoming,
            ReferralDirection::Both => Self::Both,
        }
    }
}

impl From<ReferralDirectionPayload> for ReferralDirection {
    fn from(direction: ReferralDirectionPayload) -> Self {
        match direction {
            ReferralDirectionPayload::Outgoing => Self::Outgoing,
            ReferralDirectionPayload::Incoming => Self::Incoming,
            ReferralDirectionPayload::Both => Self::Both,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ReferralUrgencyPayload {
    Routine,
    Soon,
    Urgent,
}

impl From<ReferralUrgency> for ReferralUrgencyPayload {
    fn from(urgency: ReferralUrgency) -> Self {
        match urgency {
            ReferralUrgency::Routine => Self::Routine,
            ReferralUrgency::Soon => Self::Soon,
            ReferralUrgency::Urgent => Self::Urgent,
        }
    }
}

impl From<ReferralUrgencyPayload> for ReferralUrgency {
    fn from(urgency: ReferralUrgencyPayload) -> Self {
        match urgency {
            ReferralUrgencyPayload::Routine => Self::Routine,
            ReferralUrgencyPayload::Soon => Self::Soon,
            ReferralUrgencyPayload::Urgent => Self::Urgent,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ReferralStatePayload {
    Sent,
    Scheduled,
    Completed,
    Lost,
}

impl From<ReferralState> for ReferralStatePayload {
    fn from(state: ReferralState) -> Self {
        match state {
            ReferralState::Sent => Self::Sent,
            ReferralState::Scheduled => Self::Scheduled,
            ReferralState::Completed => Self::Completed,
            ReferralState::Lost => Self::Lost,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ReferralStatusUpdatePayload {
    Scheduled,
    Lost,
}

impl From<ReferralStatusUpdatePayload> for ReferralState {
    fn from(status: ReferralStatusUpdatePayload) -> Self {
        match status {
            ReferralStatusUpdatePayload::Scheduled => Self::Scheduled,
            ReferralStatusUpdatePayload::Lost => Self::Lost,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ReferralActionPayload {
    Schedule,
    Complete,
    MarkLost,
}

impl From<ReferralAction> for ReferralActionPayload {
    fn from(action: ReferralAction) -> Self {
        match action {
            ReferralAction::Schedule => Self::Schedule,
            ReferralAction::Complete => Self::Complete,
            ReferralAction::MarkLost => Self::MarkLost,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ReferralProviderPayload {
    pub id: String,
    pub name: String,
    pub specialty: String,
    pub practice_name: Option<String>,
    pub phone: Option<String>,
    pub email: Option<String>,
    pub direction: ReferralDirectionPayload,
    pub referral_source_id: Option<String>,
    pub retired: bool,
}

impl From<ReferralProvider> for ReferralProviderPayload {
    fn from(provider: ReferralProvider) -> Self {
        Self {
            id: provider.id,
            name: provider.name,
            specialty: provider.specialty,
            practice_name: provider.practice_name,
            phone: provider.phone,
            email: provider.email,
            direction: provider.direction.into(),
            referral_source_id: provider.referral_source_id,
            retired: provider.retired,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SetReferralProviderRequest {
    pub idempotency_key: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub id: Option<String>,
    pub name: String,
    pub specialty: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub practice_name: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub phone: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub email: Option<String>,
    pub direction: ReferralDirectionPayload,
    #[serde(default)]
    pub retired: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ReferralProviderSetPayload {
    pub id: String,
    pub referral_source_id: Option<String>,
}

impl From<ReferralProviderSet> for ReferralProviderSetPayload {
    fn from(set: ReferralProviderSet) -> Self {
        Self {
            id: set.id,
            referral_source_id: set.referral_source_id,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct CreateOutgoingReferralRequest {
    pub idempotency_key: String,
    pub recipient_provider_id: String,
    pub referring_provider_id: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub plan_item_id: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub tooth: Option<String>,
    pub reason: String,
    pub urgency: ReferralUrgencyPayload,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub sent_on: Option<String>,
    #[serde(default)]
    pub document_ids: Vec<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub note_id: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub coverage_id: Option<String>,
    #[serde(default)]
    pub attach_active_coverage: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct OutgoingReferralCreatedPayload {
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct UpdateOutgoingReferralStatusRequest {
    pub idempotency_key: String,
    pub status: ReferralStatusUpdatePayload,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub scheduled_on: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct FileSpecialistReportRequest {
    pub idempotency_key: String,
    pub completed_on: String,
    pub report_summary: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub report_document_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct OutgoingReferralUpdatedPayload {
    pub id: String,
    pub status: ReferralStatePayload,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ReferralDocumentSummaryPayload {
    pub document_id: String,
    pub kind: String,
    pub relative_path: String,
    pub teeth: Vec<String>,
    pub acquired_on: Option<String>,
}

impl From<ReferralDocumentSummary> for ReferralDocumentSummaryPayload {
    fn from(doc: ReferralDocumentSummary) -> Self {
        Self {
            document_id: doc.document_id,
            kind: doc.kind,
            relative_path: doc.relative_path,
            teeth: doc.teeth,
            acquired_on: doc.acquired_on.map(date_text),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct OutgoingReferralPayload {
    pub id: String,
    pub chart_id: String,
    pub patient_id: String,
    pub office_id: String,
    pub recipient_provider_id: String,
    pub recipient_name: String,
    pub recipient_specialty: String,
    pub recipient_practice_name: Option<String>,
    pub referring_provider_id: String,
    pub referring_provider_name: String,
    pub plan_item_id: Option<String>,
    pub plan_item_text: Option<String>,
    pub tooth: Option<String>,
    pub reason: String,
    pub urgency: ReferralUrgencyPayload,
    pub status: ReferralStatePayload,
    pub sent_on: String,
    pub scheduled_on: Option<String>,
    pub completed_on: Option<String>,
    pub note_id: Option<String>,
    pub coverage_id: Option<String>,
    pub insurance_summary: Option<String>,
    pub perio_diagnosis_summary: Option<String>,
    pub documents: Vec<ReferralDocumentSummaryPayload>,
    pub report_document_id: Option<String>,
    pub report_summary: Option<String>,
    pub allowed_actions: Vec<ReferralActionPayload>,
}

impl From<OutgoingReferralView> for OutgoingReferralPayload {
    fn from(view: OutgoingReferralView) -> Self {
        Self {
            id: view.id,
            chart_id: view.chart_id,
            patient_id: view.patient_id,
            office_id: view.office_id,
            recipient_provider_id: view.recipient_provider_id,
            recipient_name: view.recipient_name,
            recipient_specialty: view.recipient_specialty,
            recipient_practice_name: view.recipient_practice_name,
            referring_provider_id: view.referring_provider_id,
            referring_provider_name: view.referring_provider_name,
            plan_item_id: view.plan_item_id,
            plan_item_text: view.plan_item_text,
            tooth: view.tooth,
            reason: view.reason,
            urgency: view.urgency.into(),
            status: view.status.into(),
            sent_on: date_text(view.sent_on),
            scheduled_on: view.scheduled_on.map(date_text),
            completed_on: view.completed_on.map(date_text),
            note_id: view.note_id,
            coverage_id: view.coverage_id,
            insurance_summary: view.insurance_summary,
            perio_diagnosis_summary: view.perio_diagnosis_summary,
            documents: view.documents.into_iter().map(Into::into).collect(),
            report_document_id: view.report_document_id,
            report_summary: view.report_summary,
            allowed_actions: view.allowed_actions.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct RecordIncomingReferralRequest {
    pub idempotency_key: String,
    pub referring_provider_id: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub reason: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub received_on: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct IncomingReferralCreatedPayload {
    pub id: String,
    pub referral_source_id: String,
}

impl From<IncomingReferralRecorded> for IncomingReferralCreatedPayload {
    fn from(recorded: IncomingReferralRecorded) -> Self {
        Self {
            id: recorded.id,
            referral_source_id: recorded.referral_source_id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct IncomingReferralPayload {
    pub id: String,
    pub patient_id: String,
    pub office_id: String,
    pub referring_provider_id: String,
    pub referring_provider_name: String,
    pub referring_provider_specialty: String,
    pub referring_provider_practice_name: Option<String>,
    pub referral_source_id: String,
    pub referral_source_name: String,
    pub reason: Option<String>,
    pub received_on: String,
    pub consult_report_sent_on: Option<String>,
    pub consult_report_summary: Option<String>,
    pub consult_report_sent_by_name: Option<String>,
}

impl From<IncomingReferralView> for IncomingReferralPayload {
    fn from(view: IncomingReferralView) -> Self {
        Self {
            id: view.id,
            patient_id: view.patient_id,
            office_id: view.office_id,
            referring_provider_id: view.referring_provider_id,
            referring_provider_name: view.referring_provider_name,
            referring_provider_specialty: view.referring_provider_specialty,
            referring_provider_practice_name: view.referring_provider_practice_name,
            referral_source_id: view.referral_source_id,
            referral_source_name: view.referral_source_name,
            reason: view.reason,
            received_on: date_text(view.received_on),
            consult_report_sent_on: view.consult_report_sent_on.map(date_text),
            consult_report_summary: view.consult_report_summary,
            consult_report_sent_by_name: view.consult_report_sent_by_name,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SendConsultReportRequest {
    pub idempotency_key: String,
    pub summary: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub sent_on: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ConsultReportSentPayload {
    pub id: String,
    pub sent_on: String,
}
