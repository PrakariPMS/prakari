use prakari::exceptions::{
    DailyExceptionsFeed, ExceptionAction, ExceptionItem, ExceptionKind, ExceptionSeverity,
    ExceptionTargetKind, ExceptionThreshold, ThresholdDirection, ThresholdUpdate,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ExceptionKindPayload {
    UnconfirmedVisits,
    UnacknowledgedMedicalAlerts,
    OverdueLabCases,
    EligibilityReverification,
    UnsignedClinicalNotes,
    AgedOrDeniedClaims,
    OverduePaymentPlans,
    IntegrationSyncFailures,
    OverdueStaffTasks,
}

impl From<ExceptionKind> for ExceptionKindPayload {
    fn from(kind: ExceptionKind) -> Self {
        match kind {
            ExceptionKind::UnconfirmedVisits => Self::UnconfirmedVisits,
            ExceptionKind::UnacknowledgedMedicalAlerts => Self::UnacknowledgedMedicalAlerts,
            ExceptionKind::OverdueLabCases => Self::OverdueLabCases,
            ExceptionKind::EligibilityReverification => Self::EligibilityReverification,
            ExceptionKind::UnsignedClinicalNotes => Self::UnsignedClinicalNotes,
            ExceptionKind::AgedOrDeniedClaims => Self::AgedOrDeniedClaims,
            ExceptionKind::OverduePaymentPlans => Self::OverduePaymentPlans,
            ExceptionKind::IntegrationSyncFailures => Self::IntegrationSyncFailures,
            ExceptionKind::OverdueStaffTasks => Self::OverdueStaffTasks,
        }
    }
}

impl From<ExceptionKindPayload> for ExceptionKind {
    fn from(kind: ExceptionKindPayload) -> Self {
        match kind {
            ExceptionKindPayload::UnconfirmedVisits => Self::UnconfirmedVisits,
            ExceptionKindPayload::UnacknowledgedMedicalAlerts => Self::UnacknowledgedMedicalAlerts,
            ExceptionKindPayload::OverdueLabCases => Self::OverdueLabCases,
            ExceptionKindPayload::EligibilityReverification => Self::EligibilityReverification,
            ExceptionKindPayload::UnsignedClinicalNotes => Self::UnsignedClinicalNotes,
            ExceptionKindPayload::AgedOrDeniedClaims => Self::AgedOrDeniedClaims,
            ExceptionKindPayload::OverduePaymentPlans => Self::OverduePaymentPlans,
            ExceptionKindPayload::IntegrationSyncFailures => Self::IntegrationSyncFailures,
            ExceptionKindPayload::OverdueStaffTasks => Self::OverdueStaffTasks,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ExceptionSeverityPayload {
    Fyi,
    Important,
    Urgent,
}

impl From<ExceptionSeverity> for ExceptionSeverityPayload {
    fn from(severity: ExceptionSeverity) -> Self {
        match severity {
            ExceptionSeverity::Fyi => Self::Fyi,
            ExceptionSeverity::Important => Self::Important,
            ExceptionSeverity::Urgent => Self::Urgent,
        }
    }
}

impl From<ExceptionSeverityPayload> for ExceptionSeverity {
    fn from(severity: ExceptionSeverityPayload) -> Self {
        match severity {
            ExceptionSeverityPayload::Fyi => Self::Fyi,
            ExceptionSeverityPayload::Important => Self::Important,
            ExceptionSeverityPayload::Urgent => Self::Urgent,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ThresholdDirectionPayload {
    Lookahead,
    Aging,
}

impl From<ThresholdDirection> for ThresholdDirectionPayload {
    fn from(direction: ThresholdDirection) -> Self {
        match direction {
            ThresholdDirection::Lookahead => Self::Lookahead,
            ThresholdDirection::Aging => Self::Aging,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ExceptionTargetKindPayload {
    Appointment,
    LabCase,
    Note,
    Claim,
    PaymentPlan,
    Integration,
    StaffTask,
}

impl From<ExceptionTargetKind> for ExceptionTargetKindPayload {
    fn from(kind: ExceptionTargetKind) -> Self {
        match kind {
            ExceptionTargetKind::Appointment => Self::Appointment,
            ExceptionTargetKind::LabCase => Self::LabCase,
            ExceptionTargetKind::Note => Self::Note,
            ExceptionTargetKind::Claim => Self::Claim,
            ExceptionTargetKind::PaymentPlan => Self::PaymentPlan,
            ExceptionTargetKind::Integration => Self::Integration,
            ExceptionTargetKind::StaffTask => Self::StaffTask,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ExceptionActionPayload {
    ConfirmVisit,
    OpenSchedule,
    OpenChart,
    SignNote,
    OpenPatient,
    VerifyCoverage,
    OpenClaims,
    OpenLedger,
    OpenIntegrations,
    OpenTasks,
    CompleteTask,
}

impl From<ExceptionAction> for ExceptionActionPayload {
    fn from(action: ExceptionAction) -> Self {
        match action {
            ExceptionAction::ConfirmVisit => Self::ConfirmVisit,
            ExceptionAction::OpenSchedule => Self::OpenSchedule,
            ExceptionAction::OpenChart => Self::OpenChart,
            ExceptionAction::SignNote => Self::SignNote,
            ExceptionAction::OpenPatient => Self::OpenPatient,
            ExceptionAction::VerifyCoverage => Self::VerifyCoverage,
            ExceptionAction::OpenClaims => Self::OpenClaims,
            ExceptionAction::OpenLedger => Self::OpenLedger,
            ExceptionAction::OpenIntegrations => Self::OpenIntegrations,
            ExceptionAction::OpenTasks => Self::OpenTasks,
            ExceptionAction::CompleteTask => Self::CompleteTask,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ExceptionThresholdPayload {
    pub kind: ExceptionKindPayload,
    pub direction: ThresholdDirectionPayload,
    #[ts(type = "number")]
    pub fyi_threshold: i64,
    #[ts(type = "number")]
    pub important_threshold: i64,
    #[ts(type = "number")]
    pub urgent_threshold: i64,
}

impl From<ExceptionThreshold> for ExceptionThresholdPayload {
    fn from(row: ExceptionThreshold) -> Self {
        ExceptionThresholdPayload {
            kind: row.kind.into(),
            direction: row.direction.into(),
            fyi_threshold: row.fyi_threshold,
            important_threshold: row.important_threshold,
            urgent_threshold: row.urgent_threshold,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ExceptionThresholdUpdateRequest {
    pub kind: ExceptionKindPayload,
    #[ts(type = "number")]
    pub fyi_threshold: i64,
    #[ts(type = "number")]
    pub important_threshold: i64,
    #[ts(type = "number")]
    pub urgent_threshold: i64,
}

impl From<&ExceptionThresholdUpdateRequest> for ThresholdUpdate {
    fn from(req: &ExceptionThresholdUpdateRequest) -> Self {
        ThresholdUpdate {
            kind: req.kind.into(),
            fyi_threshold: req.fyi_threshold,
            important_threshold: req.important_threshold,
            urgent_threshold: req.urgent_threshold,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SetExceptionThresholdsRequest {
    pub idempotency_key: String,
    pub thresholds: Vec<ExceptionThresholdUpdateRequest>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ExceptionItemPayload {
    pub kind: ExceptionKindPayload,
    pub severity: ExceptionSeverityPayload,
    pub summary: String,
    pub target_kind: ExceptionTargetKindPayload,
    pub target_id: String,
    pub office_id: Option<String>,
    pub patient_id: Option<String>,
    pub patient_name: Option<String>,
    pub chart_id: Option<String>,
    #[ts(type = "number")]
    pub age_days: i64,
    #[ts(type = "number")]
    pub count: i64,
    pub allowed_actions: Vec<ExceptionActionPayload>,
}

impl From<ExceptionItem> for ExceptionItemPayload {
    fn from(item: ExceptionItem) -> Self {
        ExceptionItemPayload {
            kind: item.kind.into(),
            severity: item.severity.into(),
            summary: item.summary,
            target_kind: item.target_kind.into(),
            target_id: item.target_id,
            office_id: item.office_id,
            patient_id: item.patient_id,
            patient_name: item.patient_name,
            chart_id: item.chart_id,
            age_days: item.age_days,
            count: item.count,
            allowed_actions: item.allowed_actions.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct DailyExceptionsFeedPayload {
    pub thresholds: Vec<ExceptionThresholdPayload>,
    pub urgent_count: usize,
    pub important_count: usize,
    pub fyi_count: usize,
    pub items: Vec<ExceptionItemPayload>,
}

impl From<DailyExceptionsFeed> for DailyExceptionsFeedPayload {
    fn from(feed: DailyExceptionsFeed) -> Self {
        DailyExceptionsFeedPayload {
            thresholds: feed.thresholds.into_iter().map(Into::into).collect(),
            urgent_count: feed.urgent_count,
            important_count: feed.important_count,
            fyi_count: feed.fyi_count,
            items: feed.items.into_iter().map(Into::into).collect(),
        }
    }
}
