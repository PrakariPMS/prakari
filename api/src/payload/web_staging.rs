use prakari::web_staging::{
    ProcessedWebSubmission, StagedSubmissionResult, WebSubmissionAction, WebSubmissionKind,
    WebSubmissionOutcome, WebSubmissionView,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{
    RegisterPersonPayload, ReliabilityOverrideRequest, ReliabilitySummaryPayload,
    ReliabilityWarningPayload, ZoneWarningPayload,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum WebSubmissionKindPayload {
    OnlineBooking,
    IntakeForm,
}

impl From<WebSubmissionKind> for WebSubmissionKindPayload {
    fn from(kind: WebSubmissionKind) -> Self {
        match kind {
            WebSubmissionKind::OnlineBooking => Self::OnlineBooking,
            WebSubmissionKind::IntakeForm => Self::IntakeForm,
        }
    }
}

impl From<WebSubmissionKindPayload> for WebSubmissionKind {
    fn from(kind: WebSubmissionKindPayload) -> Self {
        match kind {
            WebSubmissionKindPayload::OnlineBooking => Self::OnlineBooking,
            WebSubmissionKindPayload::IntakeForm => Self::IntakeForm,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum WebSubmissionOutcomePayload {
    Pending,
    MatchedExisting,
    CreatedNew,
    Booked,
    Declined,
}

impl From<WebSubmissionOutcome> for WebSubmissionOutcomePayload {
    fn from(outcome: WebSubmissionOutcome) -> Self {
        match outcome {
            WebSubmissionOutcome::Pending => Self::Pending,
            WebSubmissionOutcome::MatchedExisting => Self::MatchedExisting,
            WebSubmissionOutcome::CreatedNew => Self::CreatedNew,
            WebSubmissionOutcome::Booked => Self::Booked,
            WebSubmissionOutcome::Declined => Self::Declined,
        }
    }
}

impl From<WebSubmissionOutcomePayload> for WebSubmissionOutcome {
    fn from(outcome: WebSubmissionOutcomePayload) -> Self {
        match outcome {
            WebSubmissionOutcomePayload::Pending => Self::Pending,
            WebSubmissionOutcomePayload::MatchedExisting => Self::MatchedExisting,
            WebSubmissionOutcomePayload::CreatedNew => Self::CreatedNew,
            WebSubmissionOutcomePayload::Booked => Self::Booked,
            WebSubmissionOutcomePayload::Declined => Self::Declined,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum WebSubmissionActionPayload {
    MatchExisting,
    CreatePatient,
    Decline,
}

impl From<WebSubmissionAction> for WebSubmissionActionPayload {
    fn from(action: WebSubmissionAction) -> Self {
        match action {
            WebSubmissionAction::MatchExisting => Self::MatchExisting,
            WebSubmissionAction::CreatePatient => Self::CreatePatient,
            WebSubmissionAction::Decline => Self::Decline,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct StageWebSubmissionRequest {
    pub office_id: String,
    pub source: String,
    pub external_id: String,
    pub kind: WebSubmissionKindPayload,
    pub raw_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct StagedSubmissionPayload {
    pub id: String,
    pub deduplicated: bool,
}

impl From<StagedSubmissionResult> for StagedSubmissionPayload {
    fn from(result: StagedSubmissionResult) -> Self {
        Self {
            id: result.id,
            deduplicated: result.deduplicated,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct WebSubmissionPayload {
    pub id: String,
    pub office_id: String,
    pub source: String,
    pub external_id: String,
    pub kind: WebSubmissionKindPayload,
    pub raw_json: String,
    pub received_at: String,
    pub processed_command_id: Option<String>,
    pub outcome: WebSubmissionOutcomePayload,
    pub allowed_actions: Vec<WebSubmissionActionPayload>,
    pub matched_person_id: Option<String>,
    pub matched_patient_id: Option<String>,
    pub booked_appointment_id: Option<String>,
    pub matched_patient_reliability: Option<ReliabilitySummaryPayload>,
}

impl From<WebSubmissionView> for WebSubmissionPayload {
    fn from(view: WebSubmissionView) -> Self {
        Self {
            id: view.id,
            office_id: view.office_id,
            source: view.source,
            external_id: view.external_id,
            kind: view.kind.into(),
            raw_json: view.raw_json,
            received_at: view.received_at,
            processed_command_id: view.processed_command_id,
            outcome: view.outcome.into(),
            allowed_actions: view.allowed_actions.into_iter().map(Into::into).collect(),
            matched_person_id: view.matched_person_id,
            matched_patient_id: view.matched_patient_id,
            booked_appointment_id: view.booked_appointment_id,
            matched_patient_reliability: view.matched_patient_reliability.map(Into::into),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SubmissionBookingRequest {
    pub appointment_type_id: String,
    pub starts_local: String,
    pub minutes: i64,
    pub operatory_id: String,
    pub provider_id: String,
    #[serde(default)]
    #[ts(optional)]
    pub exam_dentist_id: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub double_booking_override: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub reliability_override: Option<ReliabilityOverrideRequest>,
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum ProcessWebSubmissionAction {
    MatchPerson {
        person_id: String,
        #[serde(default)]
        #[ts(optional)]
        patient_id: Option<String>,
    },
    CreatePatient {
        person: Box<RegisterPersonPayload>,
        #[serde(default)]
        #[ts(optional)]
        responsible_person_id: Option<String>,
        #[serde(default)]
        #[ts(optional)]
        duplicate_override: Option<String>,
        #[serde(default)]
        #[ts(optional)]
        referral_source_id: Option<String>,
        #[serde(default)]
        #[ts(optional)]
        referral_note: Option<String>,
        #[serde(default)]
        #[ts(optional)]
        referring_provider_id: Option<String>,
        #[serde(default)]
        #[ts(optional)]
        incoming_referral_reason: Option<String>,
    },
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ProcessWebSubmissionRequest {
    pub idempotency_key: String,
    pub resolution: ProcessWebSubmissionAction,
    #[serde(default)]
    #[ts(optional)]
    pub booking: Option<SubmissionBookingRequest>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ProcessedWebSubmissionPayload {
    pub submission: WebSubmissionPayload,
    pub command_id: String,
    pub matched_person_id: String,
    pub matched_patient_id: Option<String>,
    pub chart_id: Option<String>,
    pub booked_appointment_id: Option<String>,
    pub warnings: Vec<ZoneWarningPayload>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reliability_warning: Option<ReliabilityWarningPayload>,
}

impl From<ProcessedWebSubmission> for ProcessedWebSubmissionPayload {
    fn from(processed: ProcessedWebSubmission) -> Self {
        Self {
            submission: processed.submission.into(),
            command_id: processed.command_id,
            matched_person_id: processed.matched_person_id,
            matched_patient_id: processed.matched_patient_id,
            chart_id: processed.chart_id,
            booked_appointment_id: processed.booked_appointment_id,
            warnings: processed.warnings.into_iter().map(Into::into).collect(),
            reliability_warning: processed.reliability_warning.map(Into::into),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct DeclineWebSubmissionRequest {
    pub idempotency_key: String,
    pub reason: String,
}
