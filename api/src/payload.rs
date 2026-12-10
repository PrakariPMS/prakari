mod analytics;
mod claims;
mod exceptions;
mod good_faith;
mod hosted_replication;
mod integrations;
mod labs;
mod ledger;
mod membership;
mod offline_clock;
mod online_intake;
mod patient_merge;
mod practice_export;
mod practice_preferences;
mod prescriptions;
mod record_bundle;
mod referrals;
mod remittance;
mod saved_worklists;
mod tasks;
mod tls;
mod waitlist_policy;
mod web_staging;
mod workflows;
mod worklist_batch;

pub use analytics::*;
pub use claims::*;
pub use exceptions::*;
pub use good_faith::*;
pub use hosted_replication::*;
pub use integrations::*;
pub use labs::*;
pub use ledger::*;
pub use membership::*;
pub use offline_clock::*;
pub use online_intake::*;
pub use patient_merge::*;
pub use practice_export::*;
pub use practice_preferences::*;
pub use prescriptions::*;
pub use record_bundle::*;
pub use referrals::*;
pub use remittance::*;
pub use saved_worklists::*;
pub use tasks::*;
pub use tls::*;
pub use waitlist_policy::*;
pub use web_staging::*;
pub use workflows::*;
pub use worklist_batch::*;

use std::collections::BTreeMap;
use std::fmt;

use crate::app::Mode;
use prakari::benefit_year::{AccumulatorCorrectionResult, AccumulatorScope, AnnualMaxSource};
use prakari::breakglass::{
    self, PendingReview, ReasonCode, ReviewCounts, ReviewCtx, ReviewEvent, ReviewOutcome,
    ReviewState,
};
use prakari::chart_events::Provenance;
use prakari::chart_state::{
    ChartEntryRef, ChartEntryStream, ChartState, ChartStop, EntryId, Layer, LayerKind,
    LayerSubject, Legend, Presence, RegionState, ToothState, Unplaced,
};
use prakari::chart_summary::{
    BookablePlanItem, BookingHistory, ChartSummary, SummaryCoverage, SummaryDecision,
    SummaryPerioExam, SummaryPlan, SummaryPlanItem, SummaryPlanPhase,
};
use prakari::clinical::finding_lifecycle::{self, FindingContext, FindingEvent, FindingState};
use prakari::clinical::procedure_lifecycle::{
    self, ProcedureContext, ProcedureEvent, ProcedureState,
};
use prakari::clinical::{ProcedureCompletion, TargetProjection};
use prakari::close::Item;
use prakari::closures::BookedVisit;
use prakari::code_anatomy::{CodeAnatomyWarning, TreatmentArea};
use prakari::communication::{
    CampaignRecipient, CommunicationChannel, CommunicationPreference, MarketingConsent,
    ReminderTarget,
};
use prakari::coverage::{Basis, Limit, PayerAmounts};
use prakari::dates::{date_text, instant_text, local_datetime_text};
use prakari::day_book::{
    AppointmentTypeSummary, AvailabilityBand, Blockout, ChartVisit, DayAppointment, DayBook,
    DayProduction, DayUtilization, GapCandidate, GapCandidateSource, MonthDayOpenings, OpenHours,
    OperatoryColumn, ProviderSegment, UpcomingCoverage, VisitItem, VisitLab, ZoneBand,
};
use prakari::day_sheet::{Block, CorrectionKind, DaySheet, TenderLine};
use prakari::demo::{DEMO_ROLE_USERS, DemoRoleUser};
use prakari::documents::ListedDocument;
use prakari::estimates::{EstimateCoverage, EstimateLine, EstimateTotals, PatientEstimate};
use prakari::fee_catalog::{
    FeeScheduleSummary, NetworkPlan, NetworkProvider, PlanOfficeFeeSchedule,
    ProviderPlanNetworkStatus, ProviderPlanNetworks,
};
use prakari::finding_types::{AlloyGrade, FindingType, Material, MissingReason};
use prakari::forms::{
    FiledForm, FormStatus, FormSummary, FormType, HipaaRefusalReason, PatientForms, RecordedRefusal,
};
use prakari::history::{
    AllergyStatus, ChartHeader, EntryAction, HistoryRecord, LastReview, MedicalHistory,
    MedicalHistoryAcknowledgment, PremedTaken, SupersededVersion,
};
use prakari::hours::StrandedVisit;
use prakari::lab_cases::{LabCaseAction, LabCaseContactOutcome, VisitLabAction};
use prakari::lists::{ChartRecall, DueRecall, NextVisit, RecallKind, ShortNotice, ShortNoticeItem};
use prakari::notes::{ChartNote, NoteAction, NoteSigned};
use prakari::organization::{OfficeBillingSummary, OfficeSummary, OperatoryKind};
use prakari::outreach::{
    ContactOutcome, ContactPurpose, LastContact, OutreachReason, OutreachStop,
};
use prakari::patients::{
    PatientRecallPlan, PatientView, PeopleHit, PersonHit, ProviderOfRecord, Sex,
};
use prakari::payloads::{AnatomicalTargetPayload, CoreCommandPayload, ImpressionMethodPayload};
use prakari::perio::exam_lifecycle::{ExamEvent, ExamState};
use prakari::perio::{
    CarriedFrom, DisplayedSite, ExamReport, PerioCoverage, PerioExamExport, PerioExamProjection,
    PerioExamSnapshot, PerioExamSummary, PerioExamVersions, PerioExportCalState,
    PerioExportDepthState, PerioExportRecessionState, PerioExportSite,
    PerioExportSurfaceObservation, PerioMaintenanceStatus, PerioRevisionChange,
    PerioRevisionRecord, PerioSite, PerioSiteReading, PerioSurface, PerioToothReading,
    SURFACE_OBSERVATION_SCOPE, SrpDecisionKind, SrpDecisionOutcome, SrpDecisionRecord,
    SrpQuadrantRecommendation, ValueOrigin, WrittenSite,
};
use prakari::perio_comparison::{
    ComparedExam, ComparedSite, ComparedTooth, ComparisonCounts, DepthState, PerioComparison,
};
use prakari::perio_rules::PerioQuadrant;
use prakari::permissions::{OfficePermissions, ROLE_TEMPLATES};
use prakari::plans::{OpenPlannedItem, PlanItemWarning, PlanWarning, SavedPlanVersion};
use prakari::preference_zones::{Resource, ZoneWarning};
use prakari::procedure_codes::{ProcedureCodeCatalog, ProcedureCodeRow, ProcedureCodeSummary};
use prakari::receipts::PatientMoney;
use prakari::referral_sources::{PatientReferral, ReferralSource};
use prakari::registration::{
    CoverageCardSide, CoverageDocumentView, CoverageOrderReason, CoverageOrderSuggestion,
    CoverageOrdinal, CoverageView, DuplicateCandidate, PlanKind, PlanListing, Registered,
    RegistrationView, ResponsibleView, ScannedCoverageCard, SubscriberRelationship,
};
use prakari::reliability::{
    PatientReliability, PrimeTimeWindow, ReliabilityIncident, ReliabilityIncidentKind,
    ReliabilityOverride, ReliabilityOverrideKind, ReliabilityPolicy, ReliabilitySummary,
    ReliabilityWarning,
};
use prakari::reports::DepositKind;
use prakari::reports::model::{Cell, Column, ColumnKind, Report, ReportDef, Row};
use prakari::schedule::{
    BookedAppointment, BookingOpenings, BookingProviders, BookingSlot, CancelReason,
    CancelledVisit, ChangeInitiator, ListedAppointmentType, ListedProvider, NamedProvider,
    RecallOpenings, ReservationRole, ShiftedDay, VisitAction, VisitFlow,
};
use prakari::staging_evidence::{LostTooth, StagingEvidence};
use prakari::users::User;
use prakari::verifications::{VerificationOutcome, VerificationSource, VerificationView};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SignInRequest {
    pub user_id: String,
}

const REDACTED: &str = "<redacted>";

#[derive(Clone, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct CredentialsRequest {
    pub login: String,
    pub password: String,
}

impl fmt::Debug for CredentialsRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CredentialsRequest")
            .field("login", &self.login)
            .field("password", &REDACTED)
            .finish()
    }
}

#[derive(Clone, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct PasswordResetRequest {
    pub login: String,
    pub password: String,
}

impl fmt::Debug for PasswordResetRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PasswordResetRequest")
            .field("login", &self.login)
            .field("password", &REDACTED)
            .finish()
    }
}

#[derive(Clone, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct PasswordChangeRequest {
    pub old_password: String,
    pub new_password: String,
}

impl fmt::Debug for PasswordChangeRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PasswordChangeRequest")
            .field("old_password", &REDACTED)
            .field("new_password", &REDACTED)
            .finish()
    }
}

#[derive(Clone, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct UnlockRequest {
    pub password: String,
}

impl fmt::Debug for UnlockRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("UnlockRequest")
            .field("password", &REDACTED)
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SetIdleLockRequest {
    pub idempotency_key: String,
    pub minutes: i64,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct IdleLockPayload {
    pub idle_lock_minutes: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SessionActionPayload {
    End,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ActiveSessionPayload {
    pub id: String,
    pub user_id: String,
    pub user_name: String,
    pub started_at: String,
    pub address: String,
    pub device: String,
    pub outside_office: bool,
    pub second_factor: bool,
    pub is_current: bool,
    pub allowed_actions: Vec<SessionActionPayload>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct EndSessionRequest {
    pub idempotency_key: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct SessionEndedPayload {
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct SecondFactorChallengePayload {
    pub challenge_id: String,
}

#[derive(Clone, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SecondFactorVerifyRequest {
    pub challenge_id: String,
    pub code: String,
}

impl fmt::Debug for SecondFactorVerifyRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SecondFactorVerifyRequest")
            .field("challenge_id", &self.challenge_id)
            .field("code", &REDACTED)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct SecondFactorSetupPayload {
    pub secret: String,
    pub otpauth_uri: String,
}

#[derive(Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct EnrollSecondFactorRequest {
    pub idempotency_key: String,
    pub code: String,
}

impl fmt::Debug for EnrollSecondFactorRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("EnrollSecondFactorRequest")
            .field("idempotency_key", &self.idempotency_key)
            .field("code", &REDACTED)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct SecondFactorEnrolledPayload {
    pub user_id: String,
}

#[derive(Debug, Clone, Deserialize, TS)]
#[serde(untagged)]
pub enum SessionRequest {
    Credentials(CredentialsRequest),
    Demo(SignInRequest),
}

#[derive(Debug, Clone, Copy, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ModeKind {
    Demo,
    Database,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct DemoUserPayload {
    pub user_id: String,
    pub user_name: String,
    pub role_name: String,
    pub purpose: String,
}

impl From<&DemoRoleUser> for DemoUserPayload {
    fn from(row: &DemoRoleUser) -> Self {
        DemoUserPayload {
            user_id: row.user_id.to_string(),
            user_name: row.user_name.to_string(),
            role_name: ROLE_TEMPLATES
                .iter()
                .find(|template| template.key == row.template)
                .map_or(row.template, |template| template.name)
                .to_string(),
            purpose: row.purpose.to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ModePayload {
    pub mode: ModeKind,
    pub demo_users: Vec<DemoUserPayload>,
}

impl From<Mode> for ModePayload {
    fn from(mode: Mode) -> Self {
        match mode {
            Mode::Demo => ModePayload {
                mode: ModeKind::Demo,
                demo_users: DEMO_ROLE_USERS.iter().map(DemoUserPayload::from).collect(),
            },
            Mode::Database => ModePayload {
                mode: ModeKind::Database,
                demo_users: Vec::new(),
            },
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct SessionPayload {
    pub user_id: String,
    pub user_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_name: Option<String>,
    pub server_now: String,
    pub held_anywhere: Vec<String>,
    pub idle_lock_minutes: i64,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ErrorPayload {
    pub error: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ReservationConflictPayload {
    pub role: ReservationRolePayload,
    pub appointment_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub patient_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub starts_local: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ends_local: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub office_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct SlotConflictPayload {
    pub error: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub role: Option<ReservationRolePayload>,
    pub override_allowed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    pub conflicts: Vec<ReservationConflictPayload>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub other_office_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub other_office_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub travel_minutes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub travel_required: Option<bool>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ReplacementStillBookedPayload {
    pub error: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    pub date: String,
    pub starts_local: String,
    pub ends_local: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct OfficePayload {
    pub id: String,
    pub name: String,
    pub timezone: String,
}

impl From<OfficeSummary> for OfficePayload {
    fn from(office: OfficeSummary) -> Self {
        OfficePayload {
            id: office.id,
            name: office.name,
            timezone: office.timezone,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct PermissionsPayload {
    pub held: Vec<String>,
    pub holders: BTreeMap<String, Vec<String>>,
    pub break_glass_grants: Vec<String>,
    pub break_glass_reasons: Vec<String>,
    pub break_glass_patients: Vec<String>,
    pub can_break_glass: bool,
    pub pending_break_glass_reviews: i64,
    pub overdue_break_glass_reviews: i64,
}

pub fn permissions_payload(
    permissions: OfficePermissions,
    mut break_glass_patients: Vec<String>,
    can_break_glass: bool,
    review_counts: ReviewCounts,
) -> PermissionsPayload {
    let mut held: Vec<String> = permissions
        .held
        .iter()
        .map(|permission| permission.as_str().to_string())
        .collect();
    held.sort();
    break_glass_patients.sort();
    break_glass_patients.dedup();
    PermissionsPayload {
        held,
        holders: permissions.holders,
        break_glass_grants: breakglass::WINDOW_PERMISSIONS
            .iter()
            .map(|permission| permission.as_str().to_string())
            .collect(),
        break_glass_reasons: ReasonCode::ALL
            .iter()
            .map(|code| code.as_str().to_string())
            .collect(),
        break_glass_patients,
        can_break_glass,
        pending_break_glass_reviews: review_counts.pending,
        overdue_break_glass_reviews: review_counts.overdue,
    }
}

#[derive(Debug, Clone, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct OpenBreakglassRequest {
    pub idempotency_key: String,
    pub reason_code: String,
    #[serde(default)]
    pub reason_text: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct BreakglassWindowPayload {
    pub id: String,
    pub patient_id: String,
    pub expires_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ReviewBreakglassRequest {
    pub idempotency_key: String,
    pub outcome: String,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct UndoBreakglassReviewRequest {
    pub idempotency_key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct UserChangeRequest {
    pub idempotency_key: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum UserStatePayload {
    Active,
    Deactivated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum UserActionPayload {
    Deactivate,
    Undo,
    Reactivate,
    ClearSecondFactor,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct UserPayload {
    pub id: String,
    pub name: String,
    pub login: Option<String>,
    pub state: UserStatePayload,
    pub allowed_actions: Vec<UserActionPayload>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct BreakglassReviewedPayload {
    pub id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum BreakglassReviewActionPayload {
    Review,
    Flag,
    Undo,
}

impl From<ReviewEvent> for BreakglassReviewActionPayload {
    fn from(event: ReviewEvent) -> Self {
        match event {
            ReviewEvent::Review(ReviewOutcome::Reviewed) => BreakglassReviewActionPayload::Review,
            ReviewEvent::Review(ReviewOutcome::Flagged) => BreakglassReviewActionPayload::Flag,
            ReviewEvent::Undo => BreakglassReviewActionPayload::Undo,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct BreakglassReviewPayload {
    pub id: String,
    pub user_id: String,
    pub user_name: String,
    pub patient_id: String,
    pub patient_name: String,
    pub reason_code: String,
    pub note: String,
    pub started_at: String,
    pub overdue: bool,
    pub allowed_actions: Vec<BreakglassReviewActionPayload>,
}

impl From<PendingReview> for BreakglassReviewPayload {
    fn from(pending: PendingReview) -> Self {
        let reviewer = ReviewCtx {
            actor_is_subject: false,
            actor_is_reviewer: false,
            on_review_day: false,
        };
        BreakglassReviewPayload {
            id: pending.found.id,
            user_id: pending.found.user_id,
            user_name: pending.user_name,
            patient_id: pending.found.patient_id,
            patient_name: pending.patient_name,
            reason_code: pending.found.reason_code.as_str().to_string(),
            note: pending.found.note,
            started_at: instant_text(pending.found.started_at),
            overdue: pending.overdue,
            allowed_actions: breakglass::allowed_actions(ReviewState::Unreviewed, &reviewer)
                .into_iter()
                .map(Into::into)
                .collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct NextVisitPayload {
    pub appointment_id: String,
    pub office_id: String,
    pub date: String,
    pub starts_local: String,
}

impl From<NextVisit> for NextVisitPayload {
    fn from(visit: NextVisit) -> Self {
        NextVisitPayload {
            appointment_id: visit.appointment_id,
            office_id: visit.office_id,
            date: date_text(visit.date),
            starts_local: local_datetime_text(visit.starts_local),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct DueRecallPayload {
    pub chart_id: String,
    pub patient_id: String,
    pub patient_name: String,
    pub last_trigger_date: String,
    pub due_date: String,
    pub months_overdue: u32,
    pub interval_months: u32,
    pub recall_kind: RecallKindPayload,
    pub counted_from: String,
    pub next_visit: Option<NextVisitPayload>,
    pub next_visit_withheld: bool,
    pub bookable: bool,
    pub last_contact: Option<LastContactPayload>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct LastContactPayload {
    pub contacted_on: String,
    pub outcome: ContactOutcomePayload,
}

impl From<LastContact> for LastContactPayload {
    fn from(contact: LastContact) -> Self {
        LastContactPayload {
            contacted_on: date_text(contact.contacted_on),
            outcome: contact.outcome.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ContactOutcomePayload {
    WillCall,
    LeftMessage,
    NoAnswer,
    Declined,
    Booked,
}

impl From<ContactOutcome> for ContactOutcomePayload {
    fn from(outcome: ContactOutcome) -> Self {
        match outcome {
            ContactOutcome::WillCall => ContactOutcomePayload::WillCall,
            ContactOutcome::LeftMessage => ContactOutcomePayload::LeftMessage,
            ContactOutcome::NoAnswer => ContactOutcomePayload::NoAnswer,
            ContactOutcome::Declined => ContactOutcomePayload::Declined,
            ContactOutcome::Booked => ContactOutcomePayload::Booked,
        }
    }
}

impl From<ContactOutcomePayload> for ContactOutcome {
    fn from(outcome: ContactOutcomePayload) -> Self {
        match outcome {
            ContactOutcomePayload::WillCall => ContactOutcome::WillCall,
            ContactOutcomePayload::LeftMessage => ContactOutcome::LeftMessage,
            ContactOutcomePayload::NoAnswer => ContactOutcome::NoAnswer,
            ContactOutcomePayload::Declined => ContactOutcome::Declined,
            ContactOutcomePayload::Booked => ContactOutcome::Booked,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ContactPurposePayload {
    Recall,
    Treatment,
    Reactivation,
}

impl From<ContactPurposePayload> for ContactPurpose {
    fn from(purpose: ContactPurposePayload) -> Self {
        match purpose {
            ContactPurposePayload::Recall => ContactPurpose::Recall,
            ContactPurposePayload::Treatment => ContactPurpose::Treatment,
            ContactPurposePayload::Reactivation => ContactPurpose::Reactivation,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum OutreachReasonPayload {
    Moved,
    Deceased,
    DoNotContact,
    DeclinedRecall,
}

impl From<OutreachReason> for OutreachReasonPayload {
    fn from(reason: OutreachReason) -> Self {
        match reason {
            OutreachReason::Moved => OutreachReasonPayload::Moved,
            OutreachReason::Deceased => OutreachReasonPayload::Deceased,
            OutreachReason::DoNotContact => OutreachReasonPayload::DoNotContact,
            OutreachReason::DeclinedRecall => OutreachReasonPayload::DeclinedRecall,
        }
    }
}

impl From<OutreachReasonPayload> for OutreachReason {
    fn from(reason: OutreachReasonPayload) -> Self {
        match reason {
            OutreachReasonPayload::Moved => OutreachReason::Moved,
            OutreachReasonPayload::Deceased => OutreachReason::Deceased,
            OutreachReasonPayload::DoNotContact => OutreachReason::DoNotContact,
            OutreachReasonPayload::DeclinedRecall => OutreachReason::DeclinedRecall,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct OutreachStopPayload {
    pub reason: OutreachReasonPayload,
    pub stopped_on: String,
}

impl From<OutreachStop> for OutreachStopPayload {
    fn from(stop: OutreachStop) -> Self {
        OutreachStopPayload {
            reason: stop.reason.into(),
            stopped_on: date_text(stop.stopped_on),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SetOutreachStopRequest {
    pub idempotency_key: String,
    pub reason: Option<OutreachReasonPayload>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct OutreachStopSetPayload {
    pub patient_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct RecordRecallContactRequest {
    pub idempotency_key: String,
    pub outcome: ContactOutcomePayload,
    #[serde(default)]
    #[ts(optional)]
    pub purpose: Option<ContactPurposePayload>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct RecallContactRecordedPayload {
    pub contact_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum CommunicationChannelPayload {
    Text,
    Phone,
    Email,
    Mail,
}

impl From<CommunicationChannel> for CommunicationChannelPayload {
    fn from(channel: CommunicationChannel) -> Self {
        match channel {
            CommunicationChannel::Text => CommunicationChannelPayload::Text,
            CommunicationChannel::Phone => CommunicationChannelPayload::Phone,
            CommunicationChannel::Email => CommunicationChannelPayload::Email,
            CommunicationChannel::Mail => CommunicationChannelPayload::Mail,
        }
    }
}

impl From<CommunicationChannelPayload> for CommunicationChannel {
    fn from(channel: CommunicationChannelPayload) -> Self {
        match channel {
            CommunicationChannelPayload::Text => CommunicationChannel::Text,
            CommunicationChannelPayload::Phone => CommunicationChannel::Phone,
            CommunicationChannelPayload::Email => CommunicationChannel::Email,
            CommunicationChannelPayload::Mail => CommunicationChannel::Mail,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct CommunicationPreferencePayload {
    pub preferred_channel: CommunicationChannelPayload,
    pub allow_voicemail: bool,
    pub captured_on: String,
}

impl From<CommunicationPreference> for CommunicationPreferencePayload {
    fn from(pref: CommunicationPreference) -> Self {
        CommunicationPreferencePayload {
            preferred_channel: pref.preferred_channel.into(),
            allow_voicemail: pref.allow_voicemail,
            captured_on: date_text(pref.captured_on),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct MarketingConsentPayload {
    pub opted_out: bool,
    pub occurred_at: String,
}

impl From<MarketingConsent> for MarketingConsentPayload {
    fn from(consent: MarketingConsent) -> Self {
        MarketingConsentPayload {
            opted_out: consent.opted_out,
            occurred_at: instant_text(consent.occurred_at),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SetCommunicationPreferenceRequest {
    pub idempotency_key: String,
    pub preferred_channel: CommunicationChannelPayload,
    pub allow_voicemail: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SetMarketingConsentRequest {
    pub idempotency_key: String,
    pub opted_out: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SendMarketingMessageRequest {
    pub idempotency_key: String,
    pub channel: CommunicationChannelPayload,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct MarketingMessageSentPayload {
    pub message_id: String,
    pub channel: CommunicationChannelPayload,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct CampaignRecipientPayload {
    pub patient_id: String,
    pub patient_name: String,
    pub due_date: String,
    pub channel: Option<CommunicationChannelPayload>,
    pub allow_voicemail: bool,
    pub delivery_rule: Option<String>,
}

impl From<CampaignRecipient> for CampaignRecipientPayload {
    fn from(recipient: CampaignRecipient) -> Self {
        CampaignRecipientPayload {
            patient_id: recipient.patient_id,
            patient_name: recipient.patient_name,
            due_date: date_text(recipient.due_date),
            channel: recipient.channel.map(Into::into),
            allow_voicemail: recipient.allow_voicemail,
            delivery_rule: recipient.delivery_rule,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ReminderTargetPayload {
    pub appointment_id: String,
    pub patient_id: String,
    pub channel: Option<CommunicationChannelPayload>,
    pub allow_voicemail: bool,
    pub captured_on: Option<String>,
    pub delivery_rule: Option<String>,
    pub marketing_opted_out: bool,
}

impl From<ReminderTarget> for ReminderTargetPayload {
    fn from(target: ReminderTarget) -> Self {
        ReminderTargetPayload {
            appointment_id: target.appointment_id,
            patient_id: target.patient_id,
            channel: target.channel.map(Into::into),
            allow_voicemail: target.allow_voicemail,
            captured_on: target.captured_on.map(date_text),
            delivery_rule: target.delivery_rule,
            marketing_opted_out: target.marketing_opted_out,
        }
    }
}

impl From<DueRecall> for DueRecallPayload {
    fn from(row: DueRecall) -> Self {
        DueRecallPayload {
            chart_id: row.chart_id,
            patient_id: row.patient_id,
            patient_name: row.patient_name,
            last_trigger_date: date_text(row.last_trigger_date),
            due_date: date_text(row.due_date),
            months_overdue: row.months_overdue,
            interval_months: row.interval_months,
            recall_kind: row.recall_kind.into(),
            counted_from: date_text(row.counted_from),
            next_visit: row.next_visit.map(NextVisitPayload::from),
            next_visit_withheld: row.next_visit_withheld,
            bookable: row.bookable,
            last_contact: row.last_contact.map(LastContactPayload::from),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum RecallKindPayload {
    Prophy,
    PerioMaintenance,
}

impl From<RecallKind> for RecallKindPayload {
    fn from(kind: RecallKind) -> Self {
        match kind {
            RecallKind::Prophy => RecallKindPayload::Prophy,
            RecallKind::PerioMaintenance => RecallKindPayload::PerioMaintenance,
        }
    }
}

impl From<RecallKindPayload> for RecallKind {
    fn from(kind: RecallKindPayload) -> Self {
        match kind {
            RecallKindPayload::Prophy => RecallKind::Prophy,
            RecallKindPayload::PerioMaintenance => RecallKind::PerioMaintenance,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct PeopleMatchPayload {
    pub person_id: String,
    pub patient_id: String,
    pub chart_id: Option<String>,
    pub display_name: String,
    pub chart_number: Option<String>,
    pub birth_date: Option<String>,
    pub next_visit: Option<NextVisitPayload>,
    pub next_visit_withheld: bool,
}

impl From<PeopleHit> for PeopleMatchPayload {
    fn from(person: PeopleHit) -> Self {
        PeopleMatchPayload {
            person_id: person.person_id,
            patient_id: person.patient_id,
            chart_id: person.chart_id,
            display_name: person.display_name,
            chart_number: person.chart_number,
            birth_date: person.birth_date.map(date_text),
            next_visit: person.next_visit.map(NextVisitPayload::from),
            next_visit_withheld: person.next_visit_withheld,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct PatientPayload {
    pub patient_id: String,
    pub display_name: String,
    pub birth_date: Option<String>,
    pub chart_number: Option<String>,
    pub home_office_id: String,
    pub chart_id: Option<String>,
    pub merged_into_patient_id: Option<String>,
    pub merged_into_display_name: Option<String>,
}

impl From<PatientView> for PatientPayload {
    fn from(patient: PatientView) -> Self {
        PatientPayload {
            patient_id: patient.patient_id,
            display_name: patient.display_name,
            birth_date: patient.birth_date,
            chart_number: patient.chart_number,
            home_office_id: patient.home_office_id,
            chart_id: patient.chart_id,
            merged_into_patient_id: patient.merged_into_patient_id,
            merged_into_display_name: patient.merged_into_display_name,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ResourceKind {
    Provider,
    Operatory,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ResourcePayload {
    pub kind: ResourceKind,
    pub id: String,
}

impl From<Resource> for ResourcePayload {
    fn from(resource: Resource) -> Self {
        match resource {
            Resource::Provider(id) => ResourcePayload {
                kind: ResourceKind::Provider,
                id,
            },
            Resource::Operatory(id) => ResourcePayload {
                kind: ResourceKind::Operatory,
                id,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ReservationRolePayload {
    Operatory,
    Dentist,
    Hygienist,
    Patient,
}

impl From<ReservationRole> for ReservationRolePayload {
    fn from(role: ReservationRole) -> Self {
        match role {
            ReservationRole::Operatory => ReservationRolePayload::Operatory,
            ReservationRole::Dentist => ReservationRolePayload::Dentist,
            ReservationRole::Hygienist => ReservationRolePayload::Hygienist,
            ReservationRole::Patient => ReservationRolePayload::Patient,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct OpenHoursPayload {
    pub opens_local: String,
    pub closes_local: String,
}

impl From<OpenHours> for OpenHoursPayload {
    fn from(hours: OpenHours) -> Self {
        OpenHoursPayload {
            opens_local: local_datetime_text(hours.opens_local),
            closes_local: local_datetime_text(hours.closes_local),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum OperatoryKindPayload {
    Chair,
    NoteLane,
}

impl From<OperatoryKind> for OperatoryKindPayload {
    fn from(kind: OperatoryKind) -> Self {
        match kind {
            OperatoryKind::Chair => OperatoryKindPayload::Chair,
            OperatoryKind::NoteLane => OperatoryKindPayload::NoteLane,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct OperatoryColumnPayload {
    pub id: String,
    pub name: String,
    pub kind: OperatoryKindPayload,
    pub available_minutes: i64,
    pub open_minutes: i64,
}

impl From<OperatoryColumn> for OperatoryColumnPayload {
    fn from(column: OperatoryColumn) -> Self {
        OperatoryColumnPayload {
            id: column.id,
            name: column.name,
            kind: column.kind.into(),
            available_minutes: column.available_minutes,
            open_minutes: column.open_minutes,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct AppointmentTypePayload {
    pub id: String,
    pub name: String,
    pub color: String,
    pub is_emergency: bool,
}

impl From<AppointmentTypeSummary> for AppointmentTypePayload {
    fn from(appointment_type: AppointmentTypeSummary) -> Self {
        AppointmentTypePayload {
            id: appointment_type.id,
            name: appointment_type.name,
            color: appointment_type.color,
            is_emergency: appointment_type.is_emergency,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct BookingAppointmentTypePayload {
    pub id: String,
    pub name: String,
    pub color: String,
    pub provider_role: Option<String>,
    pub default_minutes: Option<i64>,
    pub exam_minutes: Option<i64>,
    pub is_emergency: bool,
    pub operatory_ids: Vec<String>,
}

impl From<ListedAppointmentType> for BookingAppointmentTypePayload {
    fn from(appointment_type: ListedAppointmentType) -> Self {
        BookingAppointmentTypePayload {
            id: appointment_type.id,
            name: appointment_type.name,
            color: appointment_type.color,
            provider_role: appointment_type.provider_role,
            default_minutes: appointment_type.default_minutes,
            exam_minutes: appointment_type.exam_minutes,
            is_emergency: appointment_type.is_emergency,
            operatory_ids: appointment_type.operatory_ids,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct BookingProviderPayload {
    pub id: String,
    pub name: String,
    pub out_of_network_plan: Option<String>,
}

impl From<NamedProvider> for BookingProviderPayload {
    fn from(provider: NamedProvider) -> Self {
        BookingProviderPayload {
            id: provider.id,
            name: provider.name,
            out_of_network_plan: provider.out_of_network_plan,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct BookingProvidersPayload {
    pub providers: Vec<BookingProviderPayload>,
    pub dentists: Vec<BookingProviderPayload>,
    pub default_provider_id: Option<String>,
    pub default_dentist_id: Option<String>,
}

impl From<BookingProviders> for BookingProvidersPayload {
    fn from(listed: BookingProviders) -> Self {
        BookingProvidersPayload {
            providers: listed.providers.into_iter().map(Into::into).collect(),
            dentists: listed.dentists.into_iter().map(Into::into).collect(),
            default_provider_id: listed.default_provider_id,
            default_dentist_id: listed.default_dentist_id,
        }
    }
}

#[derive(Debug, Clone, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct BookAppointmentRequest {
    pub idempotency_key: String,
    pub patient_id: String,
    pub office_id: String,
    pub appointment_type_id: String,
    pub starts_local: String,
    pub minutes: i64,
    pub operatory_id: String,
    pub provider_id: String,
    #[serde(default)]
    pub exam_dentist_id: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub double_booking_override: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub plan_item_ids: Option<Vec<String>>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub predetermination_override_reason: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub reliability_override: Option<ReliabilityOverrideRequest>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct PredeterminationRequiredPayload {
    pub error: String,
    pub message: String,
    pub planned_total_cents: i64,
    pub threshold_cents: i64,
    pub overridable: bool,
}

#[derive(Debug, Clone, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct RescheduleAppointmentRequest {
    pub idempotency_key: String,
    pub starts_local: String,
    pub minutes: i64,
    pub operatory_id: String,
    pub provider_id: String,
    #[serde(default)]
    pub exam_dentist_id: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub double_booking_override: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub reason: Option<CancelReasonPayload>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub initiator: Option<ChangeInitiatorPayload>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub reliability_override: Option<ReliabilityOverrideRequest>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ZoneWarningPayload {
    pub resource_kind: String,
    pub resource_id: String,
}

impl From<ZoneWarning> for ZoneWarningPayload {
    fn from(warning: ZoneWarning) -> Self {
        let (resource_kind, resource_id) = match warning {
            ZoneWarning::TypeMismatch { resource } => match resource {
                Resource::Provider(id) => ("provider", id),
                Resource::Operatory(id) => ("operatory", id),
            },
        };
        ZoneWarningPayload {
            resource_kind: resource_kind.to_string(),
            resource_id,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ReliabilityWarningPayload {
    pub effective_misses: i64,
    pub window_months: u32,
    pub no_show_count: i64,
    pub late_cancel_count: i64,
    pub message: String,
}

impl From<ReliabilityWarning> for ReliabilityWarningPayload {
    fn from(warning: ReliabilityWarning) -> Self {
        ReliabilityWarningPayload {
            effective_misses: warning.effective_misses,
            window_months: warning.window_months,
            no_show_count: warning.no_show_count,
            late_cancel_count: warning.late_cancel_count,
            message: warning.message,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct MoveCheckPayload {
    pub free: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct BookedAppointmentPayload {
    pub appointment_id: String,
    pub event_id: String,
    pub warnings: Vec<ZoneWarningPayload>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reliability_warning: Option<ReliabilityWarningPayload>,
}

impl From<BookedAppointment> for BookedAppointmentPayload {
    fn from(booked: BookedAppointment) -> Self {
        BookedAppointmentPayload {
            appointment_id: booked.appointment_id,
            event_id: booked.event_id,
            warnings: booked.warnings.into_iter().map(Into::into).collect(),
            reliability_warning: booked.reliability_warning.map(Into::into),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct BookingSlotPayload {
    pub starts_local: String,
    pub provider_id: String,
    pub operatory_id: String,
    pub exam_dentist_id: Option<String>,
    pub in_matching_zone: bool,
}

impl From<BookingSlot> for BookingSlotPayload {
    fn from(slot: BookingSlot) -> Self {
        BookingSlotPayload {
            starts_local: slot.starts_local,
            provider_id: slot.provider_id,
            operatory_id: slot.operatory_id,
            exam_dentist_id: slot.exam_dentist_id,
            in_matching_zone: slot.in_matching_zone,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct BookingOpeningsPayload {
    pub slots: Vec<BookingSlotPayload>,
    pub truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub through: Option<String>,
}

impl From<BookingOpenings> for BookingOpeningsPayload {
    fn from(openings: BookingOpenings) -> Self {
        BookingOpeningsPayload {
            slots: openings.slots.into_iter().map(Into::into).collect(),
            truncated: openings.truncated,
            from: None,
            through: None,
        }
    }
}

impl From<RecallOpenings> for BookingOpeningsPayload {
    fn from(recall: RecallOpenings) -> Self {
        BookingOpeningsPayload {
            from: Some(date_text(recall.from)),
            through: Some(date_text(recall.through)),
            ..BookingOpeningsPayload::from(recall.openings)
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ProviderSegmentPayload {
    pub role: ReservationRolePayload,
    pub provider_id: String,
    pub provider_name: String,
    pub starts_local: String,
    pub ends_local: String,
}

impl From<ProviderSegment> for ProviderSegmentPayload {
    fn from(segment: ProviderSegment) -> Self {
        ProviderSegmentPayload {
            role: segment.role.into(),
            provider_id: segment.provider_id,
            provider_name: segment.provider_name,
            starts_local: local_datetime_text(segment.starts_local),
            ends_local: local_datetime_text(segment.ends_local),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ChartVisitPayload {
    pub appointment_id: String,
    pub office_id: String,
    pub chart_id: String,
    pub provider_segments: Vec<ProviderSegmentPayload>,
}

impl From<ChartVisit> for ChartVisitPayload {
    fn from(visit: ChartVisit) -> Self {
        ChartVisitPayload {
            appointment_id: visit.appointment_id,
            office_id: visit.office_id,
            chart_id: visit.chart_id,
            provider_segments: visit
                .provider_segments
                .into_iter()
                .map(Into::into)
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum VisitFlowPayload {
    Arrived,
    Seated,
    CheckedOut,
}

impl From<VisitFlow> for VisitFlowPayload {
    fn from(flow: VisitFlow) -> Self {
        match flow {
            VisitFlow::Arrived => VisitFlowPayload::Arrived,
            VisitFlow::Seated => VisitFlowPayload::Seated,
            VisitFlow::CheckedOut => VisitFlowPayload::CheckedOut,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum VisitActionPayload {
    Book,
    Confirm,
    LeftMessage,
    Unconfirm,
    Arrive,
    Seat,
    CheckOut,
    NoShow,
    Cancel,
    Reschedule,
    Complete,
    Rebook,
    UndoBooking,
}

impl From<VisitAction> for VisitActionPayload {
    fn from(action: VisitAction) -> Self {
        match action {
            VisitAction::Book => VisitActionPayload::Book,
            VisitAction::Confirm => VisitActionPayload::Confirm,
            VisitAction::LeftMessage => VisitActionPayload::LeftMessage,
            VisitAction::Unconfirm => VisitActionPayload::Unconfirm,
            VisitAction::Arrive => VisitActionPayload::Arrive,
            VisitAction::Seat => VisitActionPayload::Seat,
            VisitAction::CheckOut => VisitActionPayload::CheckOut,
            VisitAction::NoShow => VisitActionPayload::NoShow,
            VisitAction::Cancel => VisitActionPayload::Cancel,
            VisitAction::Reschedule => VisitActionPayload::Reschedule,
            VisitAction::Complete => VisitActionPayload::Complete,
            VisitAction::Rebook => VisitActionPayload::Rebook,
            VisitAction::UndoBooking => VisitActionPayload::UndoBooking,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ShortNoticeItemPayload {
    pub plan_item_id: Option<String>,
    pub procedure_id: Option<String>,
}

impl From<ShortNoticeItem> for ShortNoticeItemPayload {
    fn from(item: ShortNoticeItem) -> Self {
        ShortNoticeItemPayload {
            plan_item_id: item.plan_item_id,
            procedure_id: item.procedure_id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ShortNoticePayload {
    pub appointment_id: String,
    pub chart_id: String,
    pub office_id: String,
    pub starts_local: String,
    pub items: Vec<ShortNoticeItemPayload>,
}

impl From<ShortNotice> for ShortNoticePayload {
    fn from(notice: ShortNotice) -> Self {
        ShortNoticePayload {
            appointment_id: notice.appointment_id,
            chart_id: notice.chart_id,
            office_id: notice.office_id,
            starts_local: notice.starts_local,
            items: notice.items.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct CancelledVisitPayload {
    pub appointment_id: String,
    pub chart_id: String,
    pub patient_id: String,
    pub patient_name: String,
    pub office_id: String,
    pub starts_local: String,
    pub ends_local: String,
    pub status: String,
    pub cancel_reason: Option<String>,
    pub appointment_type_id: Option<String>,
    pub allowed_actions: Vec<VisitActionPayload>,
}

impl From<CancelledVisit> for CancelledVisitPayload {
    fn from(visit: CancelledVisit) -> Self {
        CancelledVisitPayload {
            appointment_id: visit.appointment_id,
            chart_id: visit.chart_id,
            patient_id: visit.patient_id,
            patient_name: visit.patient_name,
            office_id: visit.office_id,
            starts_local: visit.starts_local,
            ends_local: visit.ends_local,
            status: visit.status.as_str().to_string(),
            cancel_reason: visit
                .cancel_reason
                .map(|reason| reason.as_str().to_string()),
            appointment_type_id: visit.appointment_type_id,
            allowed_actions: visit.allowed_actions.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ChangeInitiatorPayload {
    Patient,
    Office,
}

impl From<ChangeInitiatorPayload> for ChangeInitiator {
    fn from(initiator: ChangeInitiatorPayload) -> Self {
        match initiator {
            ChangeInitiatorPayload::Patient => ChangeInitiator::Patient,
            ChangeInitiatorPayload::Office => ChangeInitiator::Office,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct PrimeTimeWindowPayload {
    pub weekday: u8,
    pub start_time: String,
    pub end_time: String,
}

impl From<PrimeTimeWindow> for PrimeTimeWindowPayload {
    fn from(window: PrimeTimeWindow) -> Self {
        Self {
            weekday: window.weekday,
            start_time: window.start_time,
            end_time: window.end_time,
        }
    }
}

impl From<&PrimeTimeWindowPayload> for PrimeTimeWindow {
    fn from(window: &PrimeTimeWindowPayload) -> Self {
        Self {
            weekday: window.weekday,
            start_time: window.start_time.clone(),
            end_time: window.end_time.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ReliabilityPolicyPayload {
    pub window_months: u32,
    pub no_show_weight: i64,
    pub late_cancel_weight: i64,
    pub recovery_kept_visits: i64,
    pub warn_threshold: i64,
    pub restrict_threshold: i64,
    pub prime_release_hours: Option<i64>,
    pub prime_time_windows: Vec<PrimeTimeWindowPayload>,
    pub deposit_cents: i64,
    pub deposit_threshold: i64,
    pub exempt_medicaid_from_deposit: bool,
    pub deposit_exempt_plan_ids: Vec<String>,
    pub deposit_self_pay_only: bool,
    pub enforcement_enabled: bool,
}

impl PartialEq for PrimeTimeWindowPayload {
    fn eq(&self, other: &Self) -> bool {
        self.weekday == other.weekday
            && self.start_time == other.start_time
            && self.end_time == other.end_time
    }
}

impl Eq for PrimeTimeWindowPayload {}

impl From<ReliabilityPolicy> for ReliabilityPolicyPayload {
    fn from(policy: ReliabilityPolicy) -> Self {
        Self {
            window_months: policy.window_months,
            no_show_weight: policy.no_show_weight,
            late_cancel_weight: policy.late_cancel_weight,
            recovery_kept_visits: policy.recovery_kept_visits,
            warn_threshold: policy.warn_threshold,
            restrict_threshold: policy.restrict_threshold,
            prime_release_hours: policy.prime_release_hours,
            prime_time_windows: policy
                .prime_time_windows
                .into_iter()
                .map(Into::into)
                .collect(),
            deposit_cents: policy.deposit_cents,
            deposit_threshold: policy.deposit_threshold,
            exempt_medicaid_from_deposit: policy.exempt_medicaid_from_deposit,
            deposit_exempt_plan_ids: policy.deposit_exempt_plan_ids,
            deposit_self_pay_only: policy.deposit_self_pay_only,
            enforcement_enabled: policy.enforcement_enabled,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SetReliabilityPolicyRequest {
    #[serde(default)]
    #[ts(optional)]
    pub idempotency_key: Option<String>,
    pub window_months: u32,
    pub no_show_weight: i64,
    pub late_cancel_weight: i64,
    pub recovery_kept_visits: i64,
    pub warn_threshold: i64,
    pub restrict_threshold: i64,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub prime_release_hours: Option<i64>,
    #[serde(default)]
    pub prime_time_windows: Vec<PrimeTimeWindowPayload>,
    pub deposit_cents: i64,
    pub deposit_threshold: i64,
    pub exempt_medicaid_from_deposit: bool,
    #[serde(default)]
    pub deposit_exempt_plan_ids: Vec<String>,
    pub deposit_self_pay_only: bool,
    pub enforcement_enabled: bool,
}

impl SetReliabilityPolicyRequest {
    pub fn into_policy(&self) -> ReliabilityPolicy {
        ReliabilityPolicy {
            window_months: self.window_months,
            no_show_weight: self.no_show_weight,
            late_cancel_weight: self.late_cancel_weight,
            recovery_kept_visits: self.recovery_kept_visits,
            warn_threshold: self.warn_threshold,
            restrict_threshold: self.restrict_threshold,
            prime_release_hours: self.prime_release_hours,
            prime_time_windows: self.prime_time_windows.iter().map(Into::into).collect(),
            deposit_cents: self.deposit_cents,
            deposit_threshold: self.deposit_threshold,
            exempt_medicaid_from_deposit: self.exempt_medicaid_from_deposit,
            deposit_exempt_plan_ids: self.deposit_exempt_plan_ids.clone(),
            deposit_self_pay_only: self.deposit_self_pay_only,
            enforcement_enabled: self.enforcement_enabled,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ReliabilityOverrideKindPayload {
    Accommodation,
    ClinicalUrgency,
    StaffException,
}

impl From<ReliabilityOverrideKindPayload> for ReliabilityOverrideKind {
    fn from(kind: ReliabilityOverrideKindPayload) -> Self {
        match kind {
            ReliabilityOverrideKindPayload::Accommodation => Self::Accommodation,
            ReliabilityOverrideKindPayload::ClinicalUrgency => Self::ClinicalUrgency,
            ReliabilityOverrideKindPayload::StaffException => Self::StaffException,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ReliabilityOverrideRequest {
    pub kind: ReliabilityOverrideKindPayload,
    pub reason: String,
}

impl ReliabilityOverrideRequest {
    pub fn as_domain(&self) -> ReliabilityOverride<'_> {
        ReliabilityOverride {
            kind: self.kind.into(),
            reason: &self.reason,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ReliabilityRestrictedPayload {
    pub error: String,
    pub message: String,
    pub effective_misses: i64,
    pub restrict_threshold: i64,
    pub window_months: u32,
    pub release_hours: Option<i64>,
    pub overridable: bool,
}

#[derive(Debug, Clone, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ReliabilityExcuseRequest {
    pub idempotency_key: String,
    pub excused: bool,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ReliabilityExcusePayload {
    pub excuse_id: String,
    pub excused: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ReliabilityIncidentKindPayload {
    NoShow,
    LateCancel,
    OnTimeCancel,
    OfficeCancelled,
}

impl From<ReliabilityIncidentKind> for ReliabilityIncidentKindPayload {
    fn from(kind: ReliabilityIncidentKind) -> Self {
        match kind {
            ReliabilityIncidentKind::NoShow => Self::NoShow,
            ReliabilityIncidentKind::LateCancel => Self::LateCancel,
            ReliabilityIncidentKind::OnTimeCancel => Self::OnTimeCancel,
            ReliabilityIncidentKind::OfficeCancelled => Self::OfficeCancelled,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ReliabilityIncidentPayload {
    pub event_id: String,
    pub appointment_id: String,
    pub office_id: String,
    pub local_date: String,
    pub kind: ReliabilityIncidentKindPayload,
    pub reason: Option<String>,
    pub initiator: Option<String>,
    pub excused: bool,
    pub excuse_reason: Option<String>,
    pub rebooked: bool,
}

impl From<ReliabilityIncident> for ReliabilityIncidentPayload {
    fn from(item: ReliabilityIncident) -> Self {
        Self {
            event_id: item.event_id,
            appointment_id: item.appointment_id,
            office_id: item.office_id,
            local_date: item.local_date,
            kind: item.kind.into(),
            reason: item.reason,
            initiator: item.initiator,
            excused: item.excused,
            excuse_reason: item.excuse_reason,
            rebooked: item.rebooked,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct PatientReliabilityPayload {
    pub patient_id: String,
    pub window_months: u32,
    pub late_cancel_hours: i64,
    pub no_show_count: i64,
    pub late_cancel_count: i64,
    pub on_time_cancel_count: i64,
    pub office_cancel_count: i64,
    pub excused_count: i64,
    pub family_collapsed_count: i64,
    pub counted_incidents: i64,
    pub household_raw_miss_events: i64,
    pub household_counted_incidents: i64,
    pub consecutive_kept_visits: i64,
    pub effective_misses: i64,
    pub household_effective_misses: i64,
    pub imported_excluded_count: i64,
    pub incidents: Vec<ReliabilityIncidentPayload>,
}

impl From<PatientReliability> for PatientReliabilityPayload {
    fn from(rel: PatientReliability) -> Self {
        Self {
            patient_id: rel.patient_id,
            window_months: rel.window_months,
            late_cancel_hours: rel.late_cancel_hours,
            no_show_count: rel.no_show_count,
            late_cancel_count: rel.late_cancel_count,
            on_time_cancel_count: rel.on_time_cancel_count,
            office_cancel_count: rel.office_cancel_count,
            excused_count: rel.excused_count,
            family_collapsed_count: rel.family_collapsed_count,
            counted_incidents: rel.counted_incidents,
            household_raw_miss_events: rel.household_raw_miss_events,
            household_counted_incidents: rel.household_counted_incidents,
            consecutive_kept_visits: rel.consecutive_kept_visits,
            effective_misses: rel.effective_misses,
            household_effective_misses: rel.household_effective_misses,
            imported_excluded_count: rel.imported_excluded_count,
            incidents: rel.incidents.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum CancelReasonPayload {
    ScheduleConflict,
    Illness,
    Cost,
    OfficeCancelled,
    Other,
}

impl From<CancelReasonPayload> for CancelReason {
    fn from(reason: CancelReasonPayload) -> Self {
        match reason {
            CancelReasonPayload::ScheduleConflict => CancelReason::ScheduleConflict,
            CancelReasonPayload::Illness => CancelReason::Illness,
            CancelReasonPayload::Cost => CancelReason::Cost,
            CancelReasonPayload::OfficeCancelled => CancelReason::OfficeCancelled,
            CancelReasonPayload::Other => CancelReason::Other,
        }
    }
}

#[derive(Debug, Clone, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct CancelAppointmentRequest {
    #[serde(default)]
    #[ts(optional = nullable)]
    pub reason: Option<CancelReasonPayload>,
}

#[derive(Debug, Clone, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct RebookAppointmentRequest {
    pub idempotency_key: String,
    pub starts_local: String,
    pub minutes: i64,
    pub operatory_id: String,
    pub provider_id: String,
    #[serde(default)]
    pub exam_dentist_id: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub double_booking_override: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub reliability_override: Option<ReliabilityOverrideRequest>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct AppointmentUndoPayload {
    pub event_id: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct FlowEventPayload {
    pub event_id: String,
}

#[derive(Debug, Clone, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct UndoAppointmentEventRequest {
    pub event_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct BasisPayload {
    pub kind: BasisKindPayload,
    pub note: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum BasisKindPayload {
    Estimate,
    Dhmo,
    FrequencyLimit,
    FromEob,
    Unknown,
}

impl From<Basis> for BasisPayload {
    fn from(basis: Basis) -> Self {
        BasisPayload {
            kind: match basis {
                Basis::Estimate
                | Basis::EstimateInBenefitYear { .. }
                | Basis::OutOfNetworkEstimate
                | Basis::OutOfNetworkEstimateInBenefitYear { .. } => BasisKindPayload::Estimate,
                Basis::Dhmo => BasisKindPayload::Dhmo,
                Basis::FrequencyLimit(_) => BasisKindPayload::FrequencyLimit,
                Basis::FromEob { .. } => BasisKindPayload::FromEob,
                Basis::Unknown(_) => BasisKindPayload::Unknown,
            },
            note: basis.note(),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct AppointmentItemPayload {
    pub appointment_item_id: String,
    pub plan_item_id: Option<String>,
    pub procedure_id: Option<String>,
    pub code: String,
    pub label: String,
    pub target: Option<String>,
    pub fee_cents: Option<i64>,
    pub patient_cents: Option<i64>,
    pub estimate_basis: Option<BasisPayload>,
}

impl From<VisitItem> for AppointmentItemPayload {
    fn from(item: VisitItem) -> Self {
        AppointmentItemPayload {
            appointment_item_id: item.appointment_item_id,
            plan_item_id: item.plan_item_id,
            procedure_id: item.procedure_id,
            code: item.code,
            label: item.label,
            target: item.target,
            fee_cents: item.fee_cents,
            patient_cents: item.patient_cents,
            estimate_basis: item.estimate_basis.map(Into::into),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum VisitLabActionPayload {
    TryIn,
    RecordContact,
}

impl From<VisitLabAction> for VisitLabActionPayload {
    fn from(action: VisitLabAction) -> Self {
        match action {
            VisitLabAction::TryIn => VisitLabActionPayload::TryIn,
            VisitLabAction::RecordContact => VisitLabActionPayload::RecordContact,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct AppointmentLabPayload {
    pub lab_case_id: String,
    pub items_text: String,
    pub lab_name: String,
    pub lab_phone: Option<String>,
    pub stage: String,
    pub overdue: bool,
    pub due_on: Option<String>,
    pub is_try_in: bool,
    pub call_name: Option<String>,
    pub call_phone: Option<String>,
    pub allowed_actions: Vec<VisitLabActionPayload>,
}

impl From<VisitLab> for AppointmentLabPayload {
    fn from(lab: VisitLab) -> Self {
        AppointmentLabPayload {
            lab_case_id: lab.lab_case_id,
            items_text: lab.items_text,
            lab_name: lab.lab_name,
            lab_phone: lab.lab_phone,
            stage: lab.stage,
            overdue: lab.overdue,
            due_on: lab.due_on.map(date_text),
            is_try_in: lab.is_try_in,
            call_name: lab.call_name,
            call_phone: lab.call_phone,
            allowed_actions: lab.allowed_actions.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ConvertLabCaseTryInRequest {
    pub idempotency_key: String,
    pub appointment_id: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct LabCaseTryInPayload {
    pub lab_case_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum LabCaseContactOutcomePayload {
    Told,
    LeftMessage,
    NoAnswer,
}

impl From<LabCaseContactOutcomePayload> for LabCaseContactOutcome {
    fn from(outcome: LabCaseContactOutcomePayload) -> Self {
        match outcome {
            LabCaseContactOutcomePayload::Told => LabCaseContactOutcome::Told,
            LabCaseContactOutcomePayload::LeftMessage => LabCaseContactOutcome::LeftMessage,
            LabCaseContactOutcomePayload::NoAnswer => LabCaseContactOutcome::NoAnswer,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct RecordLabCaseContactRequest {
    pub idempotency_key: String,
    pub appointment_id: String,
    pub outcome: LabCaseContactOutcomePayload,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct LabCaseContactRecordedPayload {
    pub contact_id: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct UpcomingCoveragePayload {
    pub plan_name: String,
    pub effective_from: String,
}

impl From<UpcomingCoverage> for UpcomingCoveragePayload {
    fn from(upcoming: UpcomingCoverage) -> Self {
        UpcomingCoveragePayload {
            plan_name: upcoming.plan_name,
            effective_from: date_text(upcoming.effective_from),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ReliabilitySummaryPayload {
    pub effective_misses: i64,
    pub window_months: u32,
    pub no_show_count: i64,
    pub late_cancel_count: i64,
    pub consecutive_kept_visits: i64,
}

impl From<ReliabilitySummary> for ReliabilitySummaryPayload {
    fn from(summary: ReliabilitySummary) -> Self {
        ReliabilitySummaryPayload {
            effective_misses: summary.effective_misses,
            window_months: summary.window_months,
            no_show_count: summary.no_show_count,
            late_cancel_count: summary.late_cancel_count,
            consecutive_kept_visits: summary.consecutive_kept_visits,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct AppointmentPayload {
    pub appointment_id: String,
    pub chart_id: String,
    pub patient_id: String,
    pub patient_name: String,
    pub chart_number: Option<String>,
    pub birth_date: Option<String>,
    pub plan_name: Option<String>,
    pub upcoming_coverage: Option<UpcomingCoveragePayload>,
    pub out_of_network_plan: Option<String>,
    pub verify_coverage: bool,
    pub missing_forms_count: Option<u8>,
    pub balance_cents: Option<i64>,
    pub lab: Option<AppointmentLabPayload>,
    pub alerts: Vec<String>,
    pub appointment_type: Option<AppointmentTypePayload>,
    pub starts_local: String,
    pub ends_local: String,
    pub status: String,
    pub confirmation: String,
    pub asap: bool,
    pub time_review: bool,
    pub procedure_codes: Vec<String>,
    pub items: Vec<AppointmentItemPayload>,
    pub medical_alert: bool,
    pub operatory_id: Option<String>,
    pub provider_segments: Vec<ProviderSegmentPayload>,
    pub flow: Option<VisitFlowPayload>,
    pub arrived_at: Option<String>,
    pub allowed_actions: Vec<VisitActionPayload>,
    pub undo: Option<AppointmentUndoPayload>,
    pub deposit: Option<AppointmentDepositPayload>,
    pub reliability: Option<ReliabilitySummaryPayload>,
}

impl From<DayAppointment> for AppointmentPayload {
    fn from(appointment: DayAppointment) -> Self {
        AppointmentPayload {
            appointment_id: appointment.appointment_id,
            chart_id: appointment.chart_id,
            patient_id: appointment.patient_id,
            patient_name: appointment.patient_name,
            chart_number: appointment.chart_number,
            birth_date: appointment.birth_date.map(date_text),
            plan_name: appointment.plan_name,
            upcoming_coverage: appointment.upcoming_coverage.map(Into::into),
            out_of_network_plan: appointment.out_of_network_plan,
            verify_coverage: appointment.verify_coverage,
            missing_forms_count: appointment.missing_forms_count,
            balance_cents: appointment.balance_cents,
            lab: appointment.lab.map(Into::into),
            alerts: appointment.alerts,
            appointment_type: appointment.appointment_type.map(Into::into),
            starts_local: local_datetime_text(appointment.starts_local),
            ends_local: local_datetime_text(appointment.ends_local),
            status: appointment.status,
            confirmation: appointment.confirmation,
            asap: appointment.asap,
            time_review: appointment.time_review,
            procedure_codes: appointment.procedure_codes,
            items: appointment.items.into_iter().map(Into::into).collect(),
            medical_alert: appointment.medical_alert,
            operatory_id: appointment.operatory_id,
            provider_segments: appointment
                .provider_segments
                .into_iter()
                .map(Into::into)
                .collect(),
            flow: appointment.flow.map(Into::into),
            arrived_at: appointment.arrived_at.map(instant_text),
            allowed_actions: appointment
                .allowed_actions
                .into_iter()
                .map(Into::into)
                .collect(),
            undo: appointment
                .undo_event_id
                .map(|event_id| AppointmentUndoPayload { event_id }),
            deposit: appointment.deposit.map(Into::into),
            reliability: appointment.reliability.map(Into::into),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct BlockoutPayload {
    pub resource: ResourcePayload,
    pub resource_name: String,
    pub starts_local: String,
    pub ends_local: String,
}

impl From<Blockout> for BlockoutPayload {
    fn from(blockout: Blockout) -> Self {
        BlockoutPayload {
            resource: blockout.resource.into(),
            resource_name: blockout.resource_name,
            starts_local: local_datetime_text(blockout.starts_local),
            ends_local: local_datetime_text(blockout.ends_local),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct AvailabilityBandPayload {
    pub resource: ResourcePayload,
    pub resource_name: String,
    pub starts_local: String,
    pub ends_local: String,
}

impl From<AvailabilityBand> for AvailabilityBandPayload {
    fn from(band: AvailabilityBand) -> Self {
        AvailabilityBandPayload {
            resource: band.resource.into(),
            resource_name: band.resource_name,
            starts_local: local_datetime_text(band.starts_local),
            ends_local: local_datetime_text(band.ends_local),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ZoneBandPayload {
    pub resource: ResourcePayload,
    pub resource_name: String,
    pub appointment_type_id: String,
    pub appointment_type_name: String,
    pub starts_local: String,
    pub ends_local: String,
}

impl From<ZoneBand> for ZoneBandPayload {
    fn from(band: ZoneBand) -> Self {
        ZoneBandPayload {
            resource: band.resource.into(),
            resource_name: band.resource_name,
            appointment_type_id: band.appointment_type_id,
            appointment_type_name: band.appointment_type_name,
            starts_local: local_datetime_text(band.starts_local),
            ends_local: local_datetime_text(band.ends_local),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct UtilizationPayload {
    pub available_minutes: i64,
    pub booked_minutes: i64,
    pub open_minutes: i64,
    pub ratio: f64,
}

impl From<DayUtilization> for UtilizationPayload {
    fn from(utilization: DayUtilization) -> Self {
        UtilizationPayload {
            available_minutes: utilization.available_minutes,
            booked_minutes: utilization.booked_minutes,
            open_minutes: utilization.open_minutes,
            ratio: utilization.ratio,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
pub struct ProductionPayload {
    pub scheduled_cents: i64,
    pub goal_cents: i64,
}

impl From<DayProduction> for ProductionPayload {
    fn from(production: DayProduction) -> Self {
        ProductionPayload {
            scheduled_cents: production.scheduled_cents,
            goal_cents: production.goal_cents,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct DayBookPayload {
    pub office_id: String,
    pub office_name: String,
    pub timezone: String,
    pub date: String,
    pub open_hours: Option<OpenHoursPayload>,
    pub operatories: Vec<OperatoryColumnPayload>,
    pub appointments: Vec<AppointmentPayload>,
    pub blockouts: Vec<BlockoutPayload>,
    pub availability: Vec<AvailabilityBandPayload>,
    pub zones: Vec<ZoneBandPayload>,
    pub utilization: UtilizationPayload,
    pub production: Option<ProductionPayload>,
    pub cancelled_production_cents: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum GapCandidateSourcePayload {
    Asap,
    Unscheduled,
}

impl From<GapCandidateSource> for GapCandidateSourcePayload {
    fn from(source: GapCandidateSource) -> Self {
        match source {
            GapCandidateSource::Asap => GapCandidateSourcePayload::Asap,
            GapCandidateSource::Unscheduled => GapCandidateSourcePayload::Unscheduled,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct GapCandidatePayload {
    pub patient_id: String,
    pub patient_name: Option<String>,
    pub appointment_id: String,
    pub source: GapCandidateSourcePayload,
    pub appointment_type_id: String,
    pub appointment_type_name: String,
    pub duration_minutes: i64,
    pub matches_zone: bool,
    pub can_fill: bool,
    pub provider_id: Option<String>,
    pub exam_dentist_id: Option<String>,
    pub original_starts_local: String,
}

impl From<GapCandidate> for GapCandidatePayload {
    fn from(candidate: GapCandidate) -> Self {
        GapCandidatePayload {
            patient_id: candidate.patient_id,
            patient_name: candidate.patient_name,
            appointment_id: candidate.appointment_id,
            source: candidate.source.into(),
            appointment_type_id: candidate.appointment_type_id,
            appointment_type_name: candidate.appointment_type_name,
            duration_minutes: candidate.duration_minutes,
            matches_zone: candidate.matches_zone,
            can_fill: candidate.can_fill,
            provider_id: candidate.provider_id,
            exam_dentist_id: candidate.exam_dentist_id,
            original_starts_local: candidate.original_starts_local,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct MonthDayOpeningsPayload {
    pub date: String,
    pub closed: bool,
    pub open_slots: u32,
    pub dots: u8,
}

impl From<MonthDayOpenings> for MonthDayOpeningsPayload {
    fn from(day: MonthDayOpenings) -> Self {
        MonthDayOpeningsPayload {
            date: date_text(day.date),
            closed: day.closed,
            open_slots: day.open_slots,
            dots: day.dots,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct MonthOpeningsPayload {
    pub office_id: String,
    pub month: String,
    pub days: Vec<MonthDayOpeningsPayload>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct OpeningPayload {
    pub resource: ResourcePayload,
    pub starts_local: String,
    pub ends_local: String,
    pub in_matching_zone: bool,
}

impl From<DayBook> for DayBookPayload {
    fn from(book: DayBook) -> Self {
        let mut appointments: Vec<AppointmentPayload> =
            book.appointments.into_iter().map(Into::into).collect();
        appointments.sort_by(|left, right| {
            (&left.starts_local, &left.operatory_id, &left.patient_name).cmp(&(
                &right.starts_local,
                &right.operatory_id,
                &right.patient_name,
            ))
        });
        DayBookPayload {
            office_id: book.office_id,
            office_name: book.office_name,
            timezone: book.timezone,
            date: date_text(book.date),
            open_hours: book.open_hours.map(Into::into),
            operatories: book.operatories.into_iter().map(Into::into).collect(),
            appointments,
            blockouts: book.blockouts.into_iter().map(Into::into).collect(),
            availability: book.availability.into_iter().map(Into::into).collect(),
            zones: book.zones.into_iter().map(Into::into).collect(),
            utilization: book.utilization.into(),
            production: book.production.map(Into::into),
            cancelled_production_cents: book.cancelled_production_cents,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MissingReasonPayload {
    Extracted,
    Congenital,
    Exfoliated,
    Periodontal,
    Caries,
    Trauma,
    Unknown,
    Other,
}

impl From<MissingReason> for MissingReasonPayload {
    fn from(reason: MissingReason) -> Self {
        match reason {
            MissingReason::Extracted => MissingReasonPayload::Extracted,
            MissingReason::Congenital => MissingReasonPayload::Congenital,
            MissingReason::Exfoliated => MissingReasonPayload::Exfoliated,
            MissingReason::Periodontal => MissingReasonPayload::Periodontal,
            MissingReason::Caries => MissingReasonPayload::Caries,
            MissingReason::Trauma => MissingReasonPayload::Trauma,
            MissingReason::Unknown => MissingReasonPayload::Unknown,
            MissingReason::Other => MissingReasonPayload::Other,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MaterialPayload {
    Amalgam,
    Composite,
    Gold,
    PorcelainCeramic,
    PorcelainFusedToMetal,
    GlassIonomer,
    Temporary,
    Unknown,
}

impl From<Material> for MaterialPayload {
    fn from(material: Material) -> Self {
        match material {
            Material::Amalgam => MaterialPayload::Amalgam,
            Material::Composite => MaterialPayload::Composite,
            Material::Gold => MaterialPayload::Gold,
            Material::PorcelainCeramic => MaterialPayload::PorcelainCeramic,
            Material::PorcelainFusedToMetal => MaterialPayload::PorcelainFusedToMetal,
            Material::GlassIonomer => MaterialPayload::GlassIonomer,
            Material::Temporary => MaterialPayload::Temporary,
            Material::Unknown => MaterialPayload::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum AlloyGradePayload {
    HighNoble,
    Noble,
    Base,
}

impl From<AlloyGrade> for AlloyGradePayload {
    fn from(grade: AlloyGrade) -> Self {
        match grade {
            AlloyGrade::HighNoble => AlloyGradePayload::HighNoble,
            AlloyGrade::Noble => AlloyGradePayload::Noble,
            AlloyGrade::Base => AlloyGradePayload::Base,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum FindingTypePayload {
    ExistingRestoration,
    ExistingSealant,
    ExistingCrown,
    ExistingVeneer,
    ExistingRootCanal,
    ExistingPostCore,
    ExistingImplant,
    ExistingBridgeRetainer,
    ExistingPontic,
    ExistingOther,
    ExistingDentureFull,
    ExistingDenturePartial,
    Caries,
    DefectiveRestoration,
    Fracture,
    Impacted,
    Unerupted,
    PeriapicalLesion,
    ConditionOther,
    Missing,
    Present,
}

impl From<FindingType> for FindingTypePayload {
    fn from(finding_type: FindingType) -> Self {
        match finding_type {
            FindingType::ExistingRestoration => FindingTypePayload::ExistingRestoration,
            FindingType::ExistingSealant => FindingTypePayload::ExistingSealant,
            FindingType::ExistingCrown => FindingTypePayload::ExistingCrown,
            FindingType::ExistingVeneer => FindingTypePayload::ExistingVeneer,
            FindingType::ExistingRootCanal => FindingTypePayload::ExistingRootCanal,
            FindingType::ExistingPostCore => FindingTypePayload::ExistingPostCore,
            FindingType::ExistingImplant => FindingTypePayload::ExistingImplant,
            FindingType::ExistingBridgeRetainer => FindingTypePayload::ExistingBridgeRetainer,
            FindingType::ExistingPontic => FindingTypePayload::ExistingPontic,
            FindingType::ExistingOther => FindingTypePayload::ExistingOther,
            FindingType::ExistingDentureFull => FindingTypePayload::ExistingDentureFull,
            FindingType::ExistingDenturePartial => FindingTypePayload::ExistingDenturePartial,
            FindingType::Caries => FindingTypePayload::Caries,
            FindingType::DefectiveRestoration => FindingTypePayload::DefectiveRestoration,
            FindingType::Fracture => FindingTypePayload::Fracture,
            FindingType::Impacted => FindingTypePayload::Impacted,
            FindingType::Unerupted => FindingTypePayload::Unerupted,
            FindingType::PeriapicalLesion => FindingTypePayload::PeriapicalLesion,
            FindingType::ConditionOther => FindingTypePayload::ConditionOther,
            FindingType::Missing => FindingTypePayload::Missing,
            FindingType::Present => FindingTypePayload::Present,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EntryIdPayload {
    Finding { id: String },
    Procedure { id: String },
    PlanItem { id: String },
}

impl From<EntryId> for EntryIdPayload {
    fn from(source: EntryId) -> Self {
        match source {
            EntryId::Finding(id) => EntryIdPayload::Finding { id },
            EntryId::Procedure(id) => EntryIdPayload::Procedure { id },
            EntryId::PlanItem(id) => EntryIdPayload::PlanItem { id },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum LegendPayload {
    Existing,
    Completed,
    Condition,
    Planned,
}

impl From<Legend> for LegendPayload {
    fn from(legend: Legend) -> Self {
        match legend {
            Legend::Existing => LegendPayload::Existing,
            Legend::Completed => LegendPayload::Completed,
            Legend::Condition => LegendPayload::Condition,
            Legend::Planned => LegendPayload::Planned,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum LayerKindPayload {
    Restoration,
    Sealant,
    Crown,
    Veneer,
    RootCanal,
    PostCore,
    BridgeRetainer,
    Pontic,
    Implant,
    Extraction,
    Caries,
    DefectiveRestoration,
    Fracture,
    PeriapicalLesion,
    ExistingOther,
    ConditionOther,
    DentureFull,
    DenturePartial,
    RegionWork,
}

impl From<LayerKind> for LayerKindPayload {
    fn from(kind: LayerKind) -> Self {
        match kind {
            LayerKind::Restoration => LayerKindPayload::Restoration,
            LayerKind::Sealant => LayerKindPayload::Sealant,
            LayerKind::Crown => LayerKindPayload::Crown,
            LayerKind::Veneer => LayerKindPayload::Veneer,
            LayerKind::RootCanal => LayerKindPayload::RootCanal,
            LayerKind::PostCore => LayerKindPayload::PostCore,
            LayerKind::BridgeRetainer => LayerKindPayload::BridgeRetainer,
            LayerKind::Pontic => LayerKindPayload::Pontic,
            LayerKind::Implant => LayerKindPayload::Implant,
            LayerKind::Extraction => LayerKindPayload::Extraction,
            LayerKind::Caries => LayerKindPayload::Caries,
            LayerKind::DefectiveRestoration => LayerKindPayload::DefectiveRestoration,
            LayerKind::Fracture => LayerKindPayload::Fracture,
            LayerKind::PeriapicalLesion => LayerKindPayload::PeriapicalLesion,
            LayerKind::ExistingOther => LayerKindPayload::ExistingOther,
            LayerKind::ConditionOther => LayerKindPayload::ConditionOther,
            LayerKind::DentureFull => LayerKindPayload::DentureFull,
            LayerKind::DenturePartial => LayerKindPayload::DenturePartial,
            LayerKind::RegionWork => LayerKindPayload::RegionWork,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LayerSubjectPayload {
    ProcedureCode { code: String, description: String },
    FindingType { finding_type: FindingTypePayload },
}

impl From<LayerSubject> for LayerSubjectPayload {
    fn from(subject: LayerSubject) -> Self {
        match subject {
            LayerSubject::ProcedureCode { code, description } => {
                LayerSubjectPayload::ProcedureCode { code, description }
            }
            LayerSubject::FindingType(finding_type) => LayerSubjectPayload::FindingType {
                finding_type: finding_type.into(),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct LayerPayload {
    pub kind: LayerKindPayload,
    pub legend: LegendPayload,
    pub material: Option<MaterialPayload>,
    pub alloy: Option<AlloyGradePayload>,
    pub label: Option<String>,
    pub source: EntryIdPayload,
    pub visit: Option<i64>,
    pub subject: Option<LayerSubjectPayload>,
    pub referred: bool,
}

impl From<Layer> for LayerPayload {
    fn from(layer: Layer) -> Self {
        LayerPayload {
            kind: layer.kind.into(),
            legend: layer.legend.into(),
            material: layer.material.map(Into::into),
            alloy: layer.alloy.map(Into::into),
            label: layer.label,
            source: layer.source.into(),
            visit: layer.visit,
            subject: layer.subject.map(Into::into),
            referred: layer.referred,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PresencePayload {
    Erupted,
    Unerupted {
        impacted: bool,
    },
    Missing {
        reason: Option<MissingReasonPayload>,
    },
    Implant,
    Pontic,
}

impl From<Presence> for PresencePayload {
    fn from(presence: Presence) -> Self {
        match presence {
            Presence::Erupted => PresencePayload::Erupted,
            Presence::Unerupted { impacted } => PresencePayload::Unerupted { impacted },
            Presence::Missing { reason } => PresencePayload::Missing {
                reason: reason.map(Into::into),
            },
            Presence::Implant => PresencePayload::Implant,
            Presence::Pontic => PresencePayload::Pontic,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct SurfacesPayload {
    pub mesial: Vec<LayerPayload>,
    pub occlusal_incisal: Vec<LayerPayload>,
    pub distal: Vec<LayerPayload>,
    pub buccal_facial: Vec<LayerPayload>,
    pub lingual: Vec<LayerPayload>,
}

fn layer_list(layers: Vec<Layer>) -> Vec<LayerPayload> {
    layers.into_iter().map(LayerPayload::from).collect()
}

fn surfaces_payload(surfaces: [Vec<Layer>; 5]) -> SurfacesPayload {
    let [mesial, occlusal_incisal, distal, buccal_facial, lingual] = surfaces;
    SurfacesPayload {
        mesial: layer_list(mesial),
        occlusal_incisal: layer_list(occlusal_incisal),
        distal: layer_list(distal),
        buccal_facial: layer_list(buccal_facial),
        lingual: layer_list(lingual),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ToothStatePayload {
    pub tooth: String,
    pub parent: Option<String>,
    pub presence: PresencePayload,
    pub presence_set_by: Option<EntryIdPayload>,
    pub layers: Vec<LayerPayload>,
    pub surfaces: SurfacesPayload,
}

impl From<ToothState> for ToothStatePayload {
    fn from(tooth: ToothState) -> Self {
        ToothStatePayload {
            tooth: tooth.tooth,
            parent: tooth.parent,
            presence: tooth.presence.into(),
            presence_set_by: tooth.presence_set_by.map(Into::into),
            layers: layer_list(tooth.layers),
            surfaces: surfaces_payload(tooth.surfaces),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ChartTargetPayload {
    pub numbering_system: Option<String>,
    pub tooth: Option<String>,
    pub surfaces: Option<String>,
    pub region_kind: Option<String>,
    pub region: Option<String>,
    pub last_event_id: String,
}

impl From<TargetProjection> for ChartTargetPayload {
    fn from(target: TargetProjection) -> Self {
        ChartTargetPayload {
            numbering_system: target.numbering_system,
            tooth: target.tooth,
            surfaces: target.surfaces,
            region_kind: target.region_kind,
            region: target.region,
            last_event_id: target.last_event_id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct UnplacedPayload {
    pub source: EntryIdPayload,
    pub target: ChartTargetPayload,
}

impl From<Unplaced> for UnplacedPayload {
    fn from(unplaced: Unplaced) -> Self {
        UnplacedPayload {
            source: unplaced.source.into(),
            target: unplaced.target.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct RegionStatePayload {
    pub region_kind: String,
    pub region: Option<String>,
    pub layers: Vec<LayerPayload>,
}

impl From<RegionState> for RegionStatePayload {
    fn from(region: RegionState) -> Self {
        RegionStatePayload {
            region_kind: region.region_kind,
            region: region.region,
            layers: layer_list(region.layers),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct HistoryDatePayload {
    pub kind: String,
    pub service_date: String,
    pub code: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ChartStatePayload {
    pub as_of: String,
    pub teeth: Vec<ToothStatePayload>,
    pub upper_arch: Vec<LayerPayload>,
    pub lower_arch: Vec<LayerPayload>,
    pub regions: Vec<RegionStatePayload>,
    pub unplaced: Vec<UnplacedPayload>,
    pub show_primary_teeth: bool,
    pub birth_date: Option<String>,
    pub history_dates: Vec<HistoryDatePayload>,
}

impl From<ChartState> for ChartStatePayload {
    fn from(state: ChartState) -> Self {
        ChartStatePayload {
            as_of: date_text(state.as_of),
            teeth: state.teeth.into_iter().map(Into::into).collect(),
            upper_arch: layer_list(state.upper_arch),
            lower_arch: layer_list(state.lower_arch),
            regions: state.regions.into_iter().map(Into::into).collect(),
            unplaced: state.unplaced.into_iter().map(Into::into).collect(),
            show_primary_teeth: state.show_primary_teeth,
            birth_date: state.birth_date.map(date_text),
            history_dates: state
                .history_dates
                .into_iter()
                .map(|history| HistoryDatePayload {
                    kind: history.kind.as_str().to_string(),
                    service_date: date_text(history.service_date),
                    code: history.code,
                    description: history.description,
                })
                .collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ChartHeaderPayload {
    pub patient_id: String,
    pub patient_name: String,
    pub birth_date: Option<String>,
    pub chart_number: Option<String>,
    pub medical_alerts: Vec<String>,
}

impl From<ChartHeader> for ChartHeaderPayload {
    fn from(header: ChartHeader) -> Self {
        ChartHeaderPayload {
            patient_id: header.patient_id,
            patient_name: header.patient_name,
            birth_date: header.birth_date,
            chart_number: header.chart_number,
            medical_alerts: header.medical_alerts,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum NoteActionPayload {
    Sign,
    Correct,
}

impl From<NoteAction> for NoteActionPayload {
    fn from(action: NoteAction) -> Self {
        match action {
            NoteAction::Sign => NoteActionPayload::Sign,
            NoteAction::Correct => NoteActionPayload::Correct,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct NoteSignedPayload {
    pub signer_name: String,
    pub signed_at: String,
}

impl From<NoteSigned> for NoteSignedPayload {
    fn from(signed: NoteSigned) -> Self {
        NoteSignedPayload {
            signer_name: signed.signer_name,
            signed_at: signed.signed_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct NoteRevisionPayload {
    pub event_id: String,
    pub body: String,
    pub recorded_at: String,
    pub author_name: String,
    pub reason: Option<String>,
    pub corrects_signed_event_id: Option<String>,
    pub signed: Option<NoteSignedPayload>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ChartNotePayload {
    pub id: String,
    pub body: String,
    pub revision_event_id: String,
    pub revision_hash: String,
    pub recorded_at: String,
    pub author_name: String,
    pub provider_name: Option<String>,
    pub appointment_id: Option<String>,
    pub teeth: Vec<String>,
    pub procedure_ids: Vec<String>,
    pub signed: Option<NoteSignedPayload>,
    pub allowed_actions: Vec<NoteActionPayload>,
    pub revisions: Vec<NoteRevisionPayload>,
}

impl From<ChartNote> for ChartNotePayload {
    fn from(note: ChartNote) -> Self {
        ChartNotePayload {
            id: note.id,
            body: note.body,
            revision_event_id: note.revision_event_id,
            revision_hash: note.revision_hash,
            recorded_at: note.recorded_at,
            author_name: note.author_name,
            provider_name: note.provider_name,
            appointment_id: note.appointment_id,
            teeth: note.teeth,
            procedure_ids: note.procedure_ids,
            signed: note.signed.map(NoteSignedPayload::from),
            allowed_actions: note.allowed_actions.into_iter().map(Into::into).collect(),
            revisions: note
                .revisions
                .into_iter()
                .map(|revision| NoteRevisionPayload {
                    event_id: revision.event_id,
                    body: revision.body,
                    recorded_at: revision.recorded_at,
                    author_name: revision.author_name,
                    reason: revision.reason,
                    corrects_signed_event_id: revision.corrects_signed_event_id,
                    signed: revision.signed.map(NoteSignedPayload::from),
                })
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum AllergyStatusPayload {
    UnknownHistory,
    NoKnownAllergies,
    HasAllergies,
}

impl From<AllergyStatus> for AllergyStatusPayload {
    fn from(status: AllergyStatus) -> Self {
        match status {
            AllergyStatus::UnknownHistory => AllergyStatusPayload::UnknownHistory,
            AllergyStatus::NoKnownAllergies { .. } => AllergyStatusPayload::NoKnownAllergies,
            AllergyStatus::HasAllergies { .. } => AllergyStatusPayload::HasAllergies,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum HistoryEntryActionPayload {
    Revise,
    EnterInError,
    Inactivate,
}

impl From<EntryAction> for HistoryEntryActionPayload {
    fn from(action: EntryAction) -> Self {
        match action {
            EntryAction::Revise => HistoryEntryActionPayload::Revise,
            EntryAction::EnterInError => HistoryEntryActionPayload::EnterInError,
            EntryAction::Inactivate => HistoryEntryActionPayload::Inactivate,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct SupersededVersionPayload {
    pub name: String,
    pub detail: Option<String>,
    pub source: Option<String>,
    pub superseded_at: String,
    pub reason: String,
}

impl From<SupersededVersion> for SupersededVersionPayload {
    fn from(version: SupersededVersion) -> Self {
        SupersededVersionPayload {
            name: version.name,
            detail: version.detail,
            source: version.source,
            superseded_at: version.superseded_at,
            reason: version.reason,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct HistoryEntryPayload {
    pub id: String,
    pub name: String,
    pub detail: Option<String>,
    pub source: Option<String>,
    pub status: String,
    pub provenance: String,
    pub recorded_at: String,
    pub recorded_on: String,
    pub recorded_by: String,
    pub allowed_actions: Vec<HistoryEntryActionPayload>,
    pub superseded: Vec<SupersededVersionPayload>,
}

impl From<HistoryRecord> for HistoryEntryPayload {
    fn from(record: HistoryRecord) -> Self {
        HistoryEntryPayload {
            id: record.listed.entry.id,
            name: record.listed.entry.name,
            detail: record.listed.entry.detail,
            source: record.listed.entry.source,
            status: record.listed.entry.status,
            provenance: provenance_token(&record.listed.provenance).to_string(),
            recorded_at: record.listed.recorded_at,
            recorded_on: date_text(record.listed.recorded_on),
            recorded_by: record.listed.recorded_by,
            allowed_actions: record.allowed_actions.into_iter().map(Into::into).collect(),
            superseded: record.superseded.into_iter().map(Into::into).collect(),
        }
    }
}

fn provenance_token(provenance: &Provenance) -> &'static str {
    match provenance {
        Provenance::Recorded => "recorded",
        Provenance::Unreviewed(_) => "unreviewed",
        Provenance::CopiedFromImport(_) => "copied_from_import",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct LastReviewPayload {
    pub user_name: String,
    pub recorded_at: String,
    pub lists: Vec<String>,
    pub patient_confirmed: bool,
    pub at_visit: bool,
}

impl From<LastReview> for LastReviewPayload {
    fn from(review: LastReview) -> Self {
        LastReviewPayload {
            user_name: review.user_name,
            recorded_at: review.recorded_at,
            lists: review.lists,
            patient_confirmed: review.patient_confirmed,
            at_visit: review.at_visit,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct MedicalHistoryAcknowledgmentPayload {
    pub id: String,
    pub chart_id: String,
    pub patient_id: String,
    pub signer_name: String,
    pub signer_person_id: Option<String>,
    pub signed_on: String,
    pub acknowledged_at: String,
    pub recorded_by_user_id: String,
    pub recorded_by_name: String,
    pub at_visit: bool,
    pub note: Option<String>,
}

impl From<MedicalHistoryAcknowledgment> for MedicalHistoryAcknowledgmentPayload {
    fn from(ack: MedicalHistoryAcknowledgment) -> Self {
        MedicalHistoryAcknowledgmentPayload {
            id: ack.id,
            chart_id: ack.chart_id,
            patient_id: ack.patient_id,
            signer_name: ack.signer_name,
            signer_person_id: ack.signer_person_id,
            signed_on: date_text(ack.signed_on),
            acknowledged_at: ack.acknowledged_at,
            recorded_by_user_id: ack.recorded_by_user_id,
            recorded_by_name: ack.recorded_by_name,
            at_visit: ack.at_visit,
            note: ack.note,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct MedicalHistoryPayload {
    pub allergy_status: AllergyStatusPayload,
    pub last_review: Option<LastReviewPayload>,
    pub allergies: Vec<HistoryEntryPayload>,
    pub medications: Vec<HistoryEntryPayload>,
    pub risk_flags: Vec<HistoryEntryPayload>,
    pub vitals: Vec<HistoryEntryPayload>,
    pub premed_taken_today: Option<PremedTakenPayload>,
    pub acknowledgments: Vec<MedicalHistoryAcknowledgmentPayload>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct PremedTakenPayload {
    pub user_name: String,
    pub recorded_at: String,
}

impl From<PremedTaken> for PremedTakenPayload {
    fn from(taken: PremedTaken) -> Self {
        PremedTakenPayload {
            user_name: taken.user_name,
            recorded_at: taken.recorded_at,
        }
    }
}

impl From<MedicalHistory> for MedicalHistoryPayload {
    fn from(medical_history: MedicalHistory) -> Self {
        MedicalHistoryPayload {
            allergy_status: medical_history.allergy_status.into(),
            last_review: medical_history.last_review.map(Into::into),
            allergies: medical_history
                .allergies
                .into_iter()
                .map(Into::into)
                .collect(),
            medications: medical_history
                .medications
                .into_iter()
                .map(Into::into)
                .collect(),
            risk_flags: medical_history
                .risk_flags
                .into_iter()
                .map(Into::into)
                .collect(),
            vitals: medical_history.vitals.into_iter().map(Into::into).collect(),
            premed_taken_today: medical_history.premed_taken_today.map(Into::into),
            acknowledgments: medical_history
                .acknowledgments
                .into_iter()
                .map(Into::into)
                .collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct PlanVersionPayload {
    pub version_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
pub enum PerioSitePayload {
    #[serde(rename = "DB")]
    DistoBuccal,
    #[serde(rename = "B")]
    Buccal,
    #[serde(rename = "MB")]
    MesioBuccal,
    #[serde(rename = "DL")]
    DistoLingual,
    #[serde(rename = "L")]
    Lingual,
    #[serde(rename = "ML")]
    MesioLingual,
}

impl From<PerioSite> for PerioSitePayload {
    fn from(site: PerioSite) -> Self {
        match site {
            PerioSite::DistoBuccal => PerioSitePayload::DistoBuccal,
            PerioSite::Buccal => PerioSitePayload::Buccal,
            PerioSite::MesioBuccal => PerioSitePayload::MesioBuccal,
            PerioSite::DistoLingual => PerioSitePayload::DistoLingual,
            PerioSite::Lingual => PerioSitePayload::Lingual,
            PerioSite::MesioLingual => PerioSitePayload::MesioLingual,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct PerioSiteReadingPayload {
    pub tooth: u8,
    pub site: PerioSitePayload,
    pub depth_mm: Option<u8>,
    pub under_threshold: bool,
    pub bleeding: bool,
    pub suppuration: bool,
    pub recession_mm: Option<i8>,
    pub cal_mm: Option<i16>,
    pub cal_inconsistent: bool,
    pub furcation: Option<u8>,
    pub mgj_mm: Option<u8>,
    pub mucogingival_defect: bool,
    pub plaque: bool,
    pub calculus: bool,
    pub depth_provenance: ValueOriginPayload,
    pub recession_provenance: ValueOriginPayload,
    pub bleeding_provenance: ValueOriginPayload,
    pub author_event_id: Option<String>,
    pub undoable_by_reader: bool,
    pub undo_command_id: Option<String>,
    pub undo_refusal: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct PerioSurfaceObservationPayload {
    pub facial_max_recession_mm: Option<i8>,
    pub lingual_max_recession_mm: Option<i8>,
    pub scope: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct PerioToothReadingPayload {
    pub tooth: u8,
    pub mobility: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub surface_observations: Option<PerioSurfaceObservationPayload>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ValueOriginPayload {
    Measured,
    Carried,
}

impl From<ValueOrigin> for ValueOriginPayload {
    fn from(origin: ValueOrigin) -> Self {
        match origin {
            ValueOrigin::Measured => ValueOriginPayload::Measured,
            ValueOrigin::Carried => ValueOriginPayload::Carried,
        }
    }
}

const CARRIED_VALUES_ARE_NOT_ENTRIES: &str =
    "Carried values are not entries. Record a reading to replace them.";

impl PerioSiteReadingPayload {
    fn new(reading: DisplayedSite, undo: &PerioUndo) -> Self {
        let command_id = reading
            .author_event_id
            .as_ref()
            .and_then(|author| undo.command_of_author_event.get(author));
        let refusal = match command_id {
            Some(id) => undo.refusals.get(id).map(String::as_str),
            None => Some(CARRIED_VALUES_ARE_NOT_ENTRIES),
        };
        let undo_command_id = command_id.filter(|_| refusal.is_none()).cloned();
        PerioSiteReadingPayload {
            tooth: reading.tooth,
            site: reading.site.into(),
            depth_mm: reading.depth_mm,
            under_threshold: reading.under_threshold,
            bleeding: reading.bleeding,
            suppuration: reading.suppuration,
            recession_mm: reading.recession_mm,
            cal_mm: reading.cal_mm,
            cal_inconsistent: reading.cal_inconsistent,
            furcation: reading.furcation,
            mgj_mm: reading.mgj_mm,
            mucogingival_defect: reading.mucogingival_defect,
            plaque: reading.plaque,
            calculus: reading.calculus,
            depth_provenance: reading.depth_provenance.into(),
            recession_provenance: reading.recession_provenance.into(),
            bleeding_provenance: reading.bleeding_provenance.into(),
            author_event_id: reading.author_event_id,
            undoable_by_reader: undo_command_id.is_some(),
            undo_command_id,
            undo_refusal: refusal.map(str::to_string),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct PerioExamPayload {
    pub id: String,
    pub chart_id: String,
    pub exam_on: String,
    pub recorded_at: String,
    pub status: String,
    pub finished_at: Option<String>,
    pub carried_from: Option<CarriedFromPayload>,
    pub sites_assessed: u32,
    pub sites_eligible: u32,
    pub bleeding_sites: u32,
    pub bleeding_pct_tenths: Option<u32>,
    pub plaque_sites: u32,
    pub plaque_pct_tenths: Option<u32>,
    pub calculus_sites: u32,
    pub calculus_pct_tenths: Option<u32>,
    pub coverage: PerioCoveragePayload,
    pub sites_carried: u32,
    pub recorded_by: Vec<String>,
    pub last_event_id: String,
    pub revision: i64,
    pub stage: Option<u8>,
    pub grade: Option<String>,
    pub bone_loss_pct: Option<u8>,
    pub sites: Vec<PerioSiteReadingPayload>,
    pub teeth: Vec<PerioToothReadingPayload>,
    pub absent_teeth: Vec<u8>,
    pub allowed_actions: Vec<PerioExamActionPayload>,
    pub enter_in_error_refusal: Option<String>,
    pub finish_refusal: Option<String>,
    pub srp_recommendations: Vec<SrpQuadrantRecommendationPayload>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct SrpDecisionRecordPayload {
    pub decision: SrpDecisionKind,
    pub plan_item_id: Option<String>,
    pub override_reason: Option<String>,
    pub decided_by_name: String,
    pub decided_at: String,
}

impl From<SrpDecisionRecord> for SrpDecisionRecordPayload {
    fn from(record: SrpDecisionRecord) -> Self {
        SrpDecisionRecordPayload {
            decision: record.decision,
            plan_item_id: record.plan_item_id,
            override_reason: record.override_reason,
            decided_by_name: record.decided_by_name,
            decided_at: record.decided_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct SrpQuadrantRecommendationPayload {
    pub quadrant: PerioQuadrant,
    pub code: String,
    pub qualifying_teeth: Vec<u8>,
    pub qualifying_tooth_count: u32,
    pub decision: Option<SrpDecisionRecordPayload>,
}

impl From<SrpQuadrantRecommendation> for SrpQuadrantRecommendationPayload {
    fn from(recommendation: SrpQuadrantRecommendation) -> Self {
        SrpQuadrantRecommendationPayload {
            quadrant: recommendation.quadrant,
            code: recommendation.code,
            qualifying_teeth: recommendation.qualifying_teeth,
            qualifying_tooth_count: recommendation.qualifying_tooth_count,
            decision: recommendation.decision.map(Into::into),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct DecideSrpRecommendationRequest {
    pub idempotency_key: String,
    pub quadrant: PerioQuadrant,
    pub decision: SrpDecisionKind,
    #[serde(default)]
    pub override_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct SrpDecisionOutcomePayload {
    pub decision_id: String,
    pub plan_item_id: Option<String>,
}

impl From<SrpDecisionOutcome> for SrpDecisionOutcomePayload {
    fn from(outcome: SrpDecisionOutcome) -> Self {
        SrpDecisionOutcomePayload {
            decision_id: outcome.decision_id,
            plan_item_id: outcome.plan_item_id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct PerioMaintenanceStatusPayload {
    pub active_perio: bool,
    pub recommended_code: Option<String>,
    pub latest_srp_on: Option<String>,
    pub maintenance_payable_on: Option<String>,
    pub wait_weeks: i64,
    pub recall_default_months: i64,
}

impl From<PerioMaintenanceStatus> for PerioMaintenanceStatusPayload {
    fn from(status: PerioMaintenanceStatus) -> Self {
        PerioMaintenanceStatusPayload {
            active_perio: status.active_perio,
            recommended_code: status.recommended_code,
            latest_srp_on: status.latest_srp_on.map(date_text),
            maintenance_payable_on: status.maintenance_payable_on.map(date_text),
            wait_weeks: status.wait_weeks,
            recall_default_months: status.recall_default_months,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct CarriedFromPayload {
    pub exam_id: String,
    pub exam_on: String,
}

impl From<CarriedFrom> for CarriedFromPayload {
    fn from(carried: CarriedFrom) -> Self {
        CarriedFromPayload {
            exam_id: carried.exam_id,
            exam_on: carried.exam_on,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PerioExamActionPayload {
    Recorded,
    ReadingsAdded,
    Revised,
    ReadingsUndone,
    EnteredInError,
    RecordingUndone,
    Staged,
    Finished,
    CarriedForward,
    BoneLossRecorded,
    SurfaceRecessionRecorded,
}

impl From<ExamEvent> for PerioExamActionPayload {
    fn from(event: ExamEvent) -> Self {
        match event {
            ExamEvent::Record => PerioExamActionPayload::Recorded,
            ExamEvent::AddReadings => PerioExamActionPayload::ReadingsAdded,
            ExamEvent::Revise => PerioExamActionPayload::Revised,
            ExamEvent::UndoReadings => PerioExamActionPayload::ReadingsUndone,
            ExamEvent::EnterInError => PerioExamActionPayload::EnteredInError,
            ExamEvent::UndoRecording => PerioExamActionPayload::RecordingUndone,
            ExamEvent::Stage => PerioExamActionPayload::Staged,
            ExamEvent::Finish => PerioExamActionPayload::Finished,
            ExamEvent::CarryForward => PerioExamActionPayload::CarriedForward,
            ExamEvent::RecordBoneLoss => PerioExamActionPayload::BoneLossRecorded,
            ExamEvent::RecordSurfaceRecession => PerioExamActionPayload::SurfaceRecessionRecorded,
        }
    }
}

pub struct PerioUndo {
    pub command_of_author_event: BTreeMap<String, String>,
    pub refusals: BTreeMap<String, String>,
}

const EXAM_ALREADY_IN_ERROR: &str = "That exam has already been marked as entered in error.";
const EXAM_ALREADY_FINISHED: &str = "This exam is already finished.";
const FINALIZED_DELETE_FORBIDDEN: &str =
    "Practice policy forbids deleting or entering a finalized periodontal exam in error.";

impl PerioExamPayload {
    pub fn new(
        exam: PerioExamProjection,
        allowed_actions: Vec<ExamEvent>,
        (sites_assessed, sites_eligible): (u32, u32),
        report: ExamReport,
        carried_from: Option<CarriedFrom>,
        undo: &PerioUndo,
        srp_recommendations: Vec<SrpQuadrantRecommendation>,
    ) -> Self {
        let enters_in_error = allowed_actions.contains(&ExamEvent::EnterInError);
        let enter_in_error_refusal = (!enters_in_error).then(|| {
            if exam.status == ExamState::FINISHED {
                FINALIZED_DELETE_FORBIDDEN
            } else {
                EXAM_ALREADY_IN_ERROR
            }
            .to_string()
        });
        let finish_refusal = (!allowed_actions.contains(&ExamEvent::Finish)).then(|| {
            if exam.status == ExamState::FINISHED {
                EXAM_ALREADY_FINISHED
            } else {
                EXAM_ALREADY_IN_ERROR
            }
            .to_string()
        });
        let sites = exam
            .displayed_sites()
            .into_iter()
            .map(|reading| PerioSiteReadingPayload::new(reading, undo))
            .collect();
        PerioExamPayload {
            id: exam.id,
            chart_id: exam.chart_id,
            exam_on: exam.exam_on,
            recorded_at: exam.recorded_at,
            status: exam.status,
            finished_at: exam.finished_at,
            carried_from: carried_from.map(Into::into),
            sites_assessed,
            sites_eligible,
            bleeding_sites: report.bleeding_sites,
            bleeding_pct_tenths: report.bleeding_pct_tenths,
            plaque_sites: report.plaque_sites,
            plaque_pct_tenths: report.plaque_pct_tenths,
            calculus_sites: report.calculus_sites,
            calculus_pct_tenths: report.calculus_pct_tenths,
            coverage: report.coverage.into(),
            sites_carried: report.sites_carried,
            recorded_by: report.recorded_by,
            last_event_id: exam.last_event_id,
            revision: exam.revision,
            stage: exam.stage,
            grade: exam.grade.map(|grade| grade.as_str().to_string()),
            bone_loss_pct: exam.bone_loss_pct,
            sites,
            teeth: exam
                .teeth
                .into_iter()
                .map(|reading| {
                    let surface_observations = (reading.facial_max_recession_mm.is_some()
                        || reading.lingual_max_recession_mm.is_some())
                    .then(|| PerioSurfaceObservationPayload {
                        facial_max_recession_mm: reading.facial_max_recession_mm,
                        lingual_max_recession_mm: reading.lingual_max_recession_mm,
                        scope: SURFACE_OBSERVATION_SCOPE.to_string(),
                    });
                    PerioToothReadingPayload {
                        tooth: reading.tooth,
                        mobility: reading.mobility,
                        surface_observations,
                    }
                })
                .collect(),
            absent_teeth: exam.absent_teeth,
            allowed_actions: allowed_actions.into_iter().map(Into::into).collect(),
            enter_in_error_refusal,
            finish_refusal,
            srp_recommendations: srp_recommendations.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct RecordPerioSurfaceRecessionRequest {
    pub idempotency_key: String,
    #[serde(default)]
    pub exam_id: Option<String>,
    #[serde(default)]
    pub exam_on: Option<String>,
    pub tooth: u8,
    pub surface: PerioSurface,
    pub max_recession_mm: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct RecordPerioSurfaceRecessionResponse {
    pub exam_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PerioExportDepthStatePayload {
    Measured,
    Unavailable,
    UnderThreshold,
    Carried,
}

impl From<PerioExportDepthState> for PerioExportDepthStatePayload {
    fn from(state: PerioExportDepthState) -> Self {
        match state {
            PerioExportDepthState::Measured => PerioExportDepthStatePayload::Measured,
            PerioExportDepthState::Unavailable => PerioExportDepthStatePayload::Unavailable,
            PerioExportDepthState::UnderThreshold => PerioExportDepthStatePayload::UnderThreshold,
            PerioExportDepthState::Carried => PerioExportDepthStatePayload::Carried,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PerioExportRecessionStatePayload {
    Measured,
    Unavailable,
    Carried,
}

impl From<PerioExportRecessionState> for PerioExportRecessionStatePayload {
    fn from(state: PerioExportRecessionState) -> Self {
        match state {
            PerioExportRecessionState::Measured => PerioExportRecessionStatePayload::Measured,
            PerioExportRecessionState::Unavailable => PerioExportRecessionStatePayload::Unavailable,
            PerioExportRecessionState::Carried => PerioExportRecessionStatePayload::Carried,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PerioExportCalStatePayload {
    Measured,
    Unavailable,
    Inconsistent,
}

impl From<PerioExportCalState> for PerioExportCalStatePayload {
    fn from(state: PerioExportCalState) -> Self {
        match state {
            PerioExportCalState::Measured => PerioExportCalStatePayload::Measured,
            PerioExportCalState::Unavailable => PerioExportCalStatePayload::Unavailable,
            PerioExportCalState::Inconsistent => PerioExportCalStatePayload::Inconsistent,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct PerioExportSitePayload {
    pub tooth: u8,
    pub site: PerioSitePayload,
    pub depth_mm: Option<u8>,
    pub depth_state: PerioExportDepthStatePayload,
    pub recession_mm: Option<i8>,
    pub recession_state: PerioExportRecessionStatePayload,
    pub cal_mm: Option<i16>,
    pub cal_state: PerioExportCalStatePayload,
    pub bleeding: bool,
    pub suppuration: bool,
    pub mgj_mm: Option<u8>,
    pub mucogingival_defect: bool,
    pub plaque: bool,
    pub calculus: bool,
}

impl From<PerioExportSite> for PerioExportSitePayload {
    fn from(site: PerioExportSite) -> Self {
        PerioExportSitePayload {
            tooth: site.tooth,
            site: site.site.into(),
            depth_mm: site.depth_mm,
            depth_state: site.depth_state.into(),
            recession_mm: site.recession_mm,
            recession_state: site.recession_state.into(),
            cal_mm: site.cal_mm,
            cal_state: site.cal_state.into(),
            bleeding: site.bleeding,
            suppuration: site.suppuration,
            mgj_mm: site.mgj_mm,
            mucogingival_defect: site.mucogingival_defect,
            plaque: site.plaque,
            calculus: site.calculus,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct PerioExportSurfaceObservationPayload {
    pub tooth: u8,
    pub facial_max_recession_mm: Option<i8>,
    pub lingual_max_recession_mm: Option<i8>,
    pub scope: String,
}

impl From<PerioExportSurfaceObservation> for PerioExportSurfaceObservationPayload {
    fn from(observation: PerioExportSurfaceObservation) -> Self {
        PerioExportSurfaceObservationPayload {
            tooth: observation.tooth,
            facial_max_recession_mm: observation.facial_max_recession_mm,
            lingual_max_recession_mm: observation.lingual_max_recession_mm,
            scope: observation.scope,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct PerioExamExportPayload {
    pub exam_id: String,
    pub exam_on: String,
    pub patient_id: String,
    pub margin_convention: String,
    pub cal_formula: String,
    pub sites: Vec<PerioExportSitePayload>,
    pub surface_observations: Vec<PerioExportSurfaceObservationPayload>,
}

impl From<PerioExamExport> for PerioExamExportPayload {
    fn from(export: PerioExamExport) -> Self {
        PerioExamExportPayload {
            exam_id: export.exam_id,
            exam_on: export.exam_on,
            patient_id: export.patient_id,
            margin_convention: export.margin_convention,
            cal_formula: export.cal_formula,
            sites: export.sites.into_iter().map(Into::into).collect(),
            surface_observations: export
                .surface_observations
                .into_iter()
                .map(Into::into)
                .collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct PerioSiteConflictPayload {
    pub error: String,
    pub message: String,
    pub tooth: u8,
    pub site: PerioSitePayload,
    pub committed_depth_mm: Option<u8>,
    pub attempted_depth_mm: Option<u8>,
    pub current_revision: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct PerioSnapshotSitePayload {
    pub tooth: u8,
    pub site: PerioSitePayload,
    pub depth_mm: Option<u8>,
    pub under_threshold: bool,
    pub bleeding: bool,
    pub suppuration: bool,
    pub recession_mm: Option<i8>,
    pub cal_mm: Option<i16>,
    pub furcation: Option<u8>,
    pub mgj_mm: Option<u8>,
    pub mucogingival_defect: bool,
    pub plaque: bool,
    pub calculus: bool,
}

impl From<PerioSiteReading> for PerioSnapshotSitePayload {
    fn from(reading: PerioSiteReading) -> Self {
        let cal_mm = reading.cal_mm();
        PerioSnapshotSitePayload {
            tooth: reading.tooth,
            site: reading.site.into(),
            depth_mm: reading.depth_mm,
            under_threshold: reading.under_threshold,
            bleeding: reading.bleeding,
            suppuration: reading.suppuration,
            recession_mm: reading.recession_mm,
            cal_mm,
            furcation: reading.furcation,
            mgj_mm: reading.mgj_mm,
            mucogingival_defect: reading.mucogingival_defect,
            plaque: reading.plaque,
            calculus: reading.calculus,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct PerioSnapshotToothPayload {
    pub tooth: u8,
    pub mobility: Option<u8>,
    pub facial_max_recession_mm: Option<i8>,
    pub lingual_max_recession_mm: Option<i8>,
}

impl From<PerioToothReading> for PerioSnapshotToothPayload {
    fn from(reading: PerioToothReading) -> Self {
        PerioSnapshotToothPayload {
            tooth: reading.tooth,
            mobility: reading.mobility,
            facial_max_recession_mm: reading.facial_max_recession_mm,
            lingual_max_recession_mm: reading.lingual_max_recession_mm,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct PerioExamSnapshotPayload {
    pub status: String,
    pub recorded_at: String,
    pub finished_at: Option<String>,
    pub stage: Option<u8>,
    pub grade: Option<String>,
    pub bone_loss_pct: Option<u8>,
    pub sites: Vec<PerioSnapshotSitePayload>,
    pub teeth: Vec<PerioSnapshotToothPayload>,
}

impl From<PerioExamSnapshot> for PerioExamSnapshotPayload {
    fn from(snapshot: PerioExamSnapshot) -> Self {
        PerioExamSnapshotPayload {
            status: snapshot.status,
            recorded_at: snapshot.recorded_at,
            finished_at: snapshot.finished_at,
            stage: snapshot.stage,
            grade: snapshot.grade.map(|grade| grade.as_str().to_string()),
            bone_loss_pct: snapshot.bone_loss_pct,
            sites: snapshot.sites.into_iter().map(Into::into).collect(),
            teeth: snapshot.teeth.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct PerioRevisionChangePayload {
    pub tooth: u8,
    pub site: Option<PerioSitePayload>,
    pub field: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

impl From<PerioRevisionChange> for PerioRevisionChangePayload {
    fn from(change: PerioRevisionChange) -> Self {
        PerioRevisionChangePayload {
            tooth: change.tooth,
            site: change.site.map(Into::into),
            field: change.field,
            before: change.before,
            after: change.after,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct PerioRevisionRecordPayload {
    pub event_id: String,
    pub recorded_at: String,
    pub actor_user_id: String,
    pub actor_name: String,
    pub reason: String,
    pub changes: Vec<PerioRevisionChangePayload>,
}

impl From<PerioRevisionRecord> for PerioRevisionRecordPayload {
    fn from(record: PerioRevisionRecord) -> Self {
        PerioRevisionRecordPayload {
            event_id: record.event_id,
            recorded_at: record.recorded_at,
            actor_user_id: record.actor_user_id,
            actor_name: record.actor_name,
            reason: record.reason,
            changes: record.changes.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct PerioExamVersionsPayload {
    pub exam_id: String,
    pub chart_id: String,
    pub exam_on: String,
    pub revision: i64,
    pub original_finalized: Option<PerioExamSnapshotPayload>,
    pub current: PerioExamSnapshotPayload,
    pub revisions: Vec<PerioRevisionRecordPayload>,
}

impl From<PerioExamVersions> for PerioExamVersionsPayload {
    fn from(versions: PerioExamVersions) -> Self {
        PerioExamVersionsPayload {
            exam_id: versions.exam_id,
            chart_id: versions.chart_id,
            exam_on: versions.exam_on,
            revision: versions.revision,
            original_finalized: versions.original_finalized.map(Into::into),
            current: versions.current.into(),
            revisions: versions.revisions.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct WorstAttachmentPayload {
    pub cal_mm: i16,
    pub tooth: u8,
    pub site: PerioSitePayload,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct LostToothPayload {
    pub tooth: u8,
    pub reason: Option<MissingReasonPayload>,
    pub finding_id: Option<String>,
    pub procedure_id: Option<String>,
}

impl From<LostTooth> for LostToothPayload {
    fn from(lost: LostTooth) -> Self {
        LostToothPayload {
            tooth: lost.tooth,
            reason: lost.reason.map(Into::into),
            finding_id: lost.finding_id,
            procedure_id: lost.procedure_id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ToothLossPayload {
    pub periodontal: Vec<LostToothPayload>,
    pub cause_not_recorded: Vec<LostToothPayload>,
    pub not_counted: Vec<LostToothPayload>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct StagingEvidencePayload {
    pub exam_id: String,
    pub exam_on: String,
    pub worst_attachment: Option<WorstAttachmentPayload>,
    pub bone_loss_pct: Option<u8>,
    pub tooth_loss: ToothLossPayload,
    pub tobacco: Option<String>,
    pub diabetes: Option<String>,
    pub stage: Option<u8>,
    pub grade: Option<String>,
}

impl From<StagingEvidence> for StagingEvidencePayload {
    fn from(evidence: StagingEvidence) -> Self {
        let lost = |teeth: Vec<LostTooth>| teeth.into_iter().map(Into::into).collect();
        StagingEvidencePayload {
            exam_id: evidence.exam_id,
            exam_on: evidence.exam_on,
            worst_attachment: evidence
                .worst_attachment
                .map(|worst| WorstAttachmentPayload {
                    cal_mm: worst.cal_mm,
                    tooth: worst.tooth,
                    site: worst.site.into(),
                }),
            bone_loss_pct: evidence.bone_loss_pct,
            tooth_loss: ToothLossPayload {
                periodontal: lost(evidence.tooth_loss.periodontal),
                cause_not_recorded: lost(evidence.tooth_loss.cause_not_recorded),
                not_counted: lost(evidence.tooth_loss.not_counted),
            },
            tobacco: evidence.tobacco,
            diabetes: evidence.diabetes,
            stage: evidence.stage,
            grade: evidence.grade.map(|grade| grade.as_str().to_string()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PerioDepthStatePayload {
    Measured,
    Under,
    Carried,
    NotRecorded,
    ToothAbsent,
    ToothDiffers,
}

impl From<DepthState> for PerioDepthStatePayload {
    fn from(state: DepthState) -> Self {
        match state {
            DepthState::Measured => PerioDepthStatePayload::Measured,
            DepthState::Under => PerioDepthStatePayload::Under,
            DepthState::Carried => PerioDepthStatePayload::Carried,
            DepthState::NotRecorded => PerioDepthStatePayload::NotRecorded,
            DepthState::ToothAbsent => PerioDepthStatePayload::ToothAbsent,
            DepthState::ToothDiffers => PerioDepthStatePayload::ToothDiffers,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct PerioComparedExamPayload {
    pub exam_id: String,
    pub exam_on: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct PerioComparisonCountsPayload {
    pub sites_eligible: u32,
    pub compared: u32,
    pub deeper: u32,
    pub shallower: u32,
    pub unchanged: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct PerioComparedSitePayload {
    pub tooth: u8,
    pub site: PerioSitePayload,
    pub depth_mm: Option<u8>,
    pub depth_state: PerioDepthStatePayload,
    pub previous_depth_mm: Option<u8>,
    pub previous_depth_state: PerioDepthStatePayload,
    pub change_mm: Option<i16>,
    pub cal_mm: Option<i16>,
    pub previous_cal_mm: Option<i16>,
    pub cal_change_mm: Option<i16>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct PerioComparedToothPayload {
    pub tooth: u8,
    pub compared: u32,
    pub mean_change_tenths: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct PerioComparisonPayload {
    pub exam_id: String,
    pub exam_on: String,
    pub previous: Option<PerioComparedExamPayload>,
    pub counts: PerioComparisonCountsPayload,
    pub sites: Vec<PerioComparedSitePayload>,
    pub teeth: Vec<PerioComparedToothPayload>,
}

impl From<ComparedExam> for PerioComparedExamPayload {
    fn from(exam: ComparedExam) -> Self {
        PerioComparedExamPayload {
            exam_id: exam.exam_id,
            exam_on: exam.exam_on,
        }
    }
}

impl From<ComparisonCounts> for PerioComparisonCountsPayload {
    fn from(counts: ComparisonCounts) -> Self {
        PerioComparisonCountsPayload {
            sites_eligible: counts.sites_eligible,
            compared: counts.compared,
            deeper: counts.deeper,
            shallower: counts.shallower,
            unchanged: counts.unchanged,
        }
    }
}

impl From<ComparedSite> for PerioComparedSitePayload {
    fn from(site: ComparedSite) -> Self {
        PerioComparedSitePayload {
            tooth: site.tooth,
            site: site.site.into(),
            depth_mm: site.depth_mm,
            depth_state: site.depth_state.into(),
            previous_depth_mm: site.previous_depth_mm,
            previous_depth_state: site.previous_depth_state.into(),
            change_mm: site.change_mm,
            cal_mm: site.cal_mm,
            previous_cal_mm: site.previous_cal_mm,
            cal_change_mm: site.cal_change_mm,
        }
    }
}

impl From<ComparedTooth> for PerioComparedToothPayload {
    fn from(tooth: ComparedTooth) -> Self {
        PerioComparedToothPayload {
            tooth: tooth.tooth,
            compared: tooth.compared,
            mean_change_tenths: tooth.mean_change_tenths,
        }
    }
}

impl From<PerioComparison> for PerioComparisonPayload {
    fn from(comparison: PerioComparison) -> Self {
        PerioComparisonPayload {
            exam_id: comparison.exam_id,
            exam_on: comparison.exam_on,
            previous: comparison.previous.map(Into::into),
            counts: comparison.counts.into(),
            sites: comparison.sites.into_iter().map(Into::into).collect(),
            teeth: comparison.teeth.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct PerioExamSummaryPayload {
    pub id: String,
    pub exam_on: String,
    pub status: String,
    pub site_count: u32,
    pub sites_eligible: u32,
    pub sites_assessed: u32,
    pub coverage: PerioCoveragePayload,
    pub takes_readings: bool,
    pub carry_source: bool,
}

impl From<PerioExamSummary> for PerioExamSummaryPayload {
    fn from(summary: PerioExamSummary) -> Self {
        PerioExamSummaryPayload {
            id: summary.id,
            exam_on: summary.exam_on,
            status: summary.status,
            site_count: summary.site_count,
            sites_eligible: summary.sites_eligible,
            sites_assessed: summary.sites_assessed,
            coverage: summary.coverage.into(),
            takes_readings: summary.takes_readings,
            carry_source: summary.carry_source,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ChartEntryStreamPayload {
    Procedure,
    Finding,
}

impl From<ChartEntryStream> for ChartEntryStreamPayload {
    fn from(stream: ChartEntryStream) -> Self {
        match stream {
            ChartEntryStream::Procedure => ChartEntryStreamPayload::Procedure,
            ChartEntryStream::Finding => ChartEntryStreamPayload::Finding,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ChartEntryActionPayload {
    Completed,
    Recorded,
    Revised,
    Resolved,
    CauseRevised,
    EnteredInError,
}

impl From<ProcedureEvent> for ChartEntryActionPayload {
    fn from(event: ProcedureEvent) -> Self {
        match event {
            ProcedureEvent::Complete => ChartEntryActionPayload::Completed,
            ProcedureEvent::Revise => ChartEntryActionPayload::Revised,
            ProcedureEvent::ReviseCause => ChartEntryActionPayload::CauseRevised,
            ProcedureEvent::EnterInError => ChartEntryActionPayload::EnteredInError,
        }
    }
}

impl From<FindingEvent> for ChartEntryActionPayload {
    fn from(event: FindingEvent) -> Self {
        match event {
            FindingEvent::Record => ChartEntryActionPayload::Recorded,
            FindingEvent::Revise => ChartEntryActionPayload::Revised,
            FindingEvent::Resolve => ChartEntryActionPayload::Resolved,
            FindingEvent::EnterInError => ChartEntryActionPayload::EnteredInError,
        }
    }
}

fn procedure_entry_actions(
    status: &str,
    is_extraction: bool,
) -> (Vec<ChartEntryActionPayload>, Option<String>) {
    let state = ProcedureState::parse(status);
    let actions = procedure_lifecycle::allowed_actions(state, &ProcedureContext)
        .into_iter()
        .filter(|event| *event != ProcedureEvent::ReviseCause || is_extraction)
        .map(ChartEntryActionPayload::from)
        .collect();
    let refusal =
        procedure_lifecycle::transition(state, ProcedureEvent::EnterInError, &ProcedureContext)
            .err()
            .map(|refusal| refusal.to_string());
    (actions, refusal)
}

fn finding_entry_actions(status: &str) -> (Vec<ChartEntryActionPayload>, Option<String>) {
    let state = FindingState::parse(status);
    let actions = finding_lifecycle::allowed_actions(state, &FindingContext)
        .into_iter()
        .map(ChartEntryActionPayload::from)
        .collect();
    let refusal = finding_lifecycle::transition(state, FindingEvent::EnterInError, &FindingContext)
        .err()
        .map(|refusal| refusal.to_string());
    (actions, refusal)
}

fn chart_entry_actions(
    stream: ChartEntryStream,
    status: &str,
    is_extraction: bool,
) -> (Vec<ChartEntryActionPayload>, Option<String>) {
    match stream {
        ChartEntryStream::Procedure => procedure_entry_actions(status, is_extraction),
        ChartEntryStream::Finding => finding_entry_actions(status),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ChartEntryPayload {
    pub id: String,
    pub stream: ChartEntryStreamPayload,
    pub command_id: String,
    pub tooth: Option<String>,
    pub surfaces: Option<String>,
    pub region_kind: Option<String>,
    pub region: Option<String>,
    pub kind: String,
    pub material: Option<MaterialPayload>,
    pub label: String,
    pub status: String,
    pub date: String,
    pub provider: Option<String>,
    pub position: i64,
    pub undoable_by_reader: bool,
    pub undo_command_id: Option<String>,
    pub allowed_actions: Vec<ChartEntryActionPayload>,
    pub enter_in_error_refusal: Option<String>,
}

impl From<ChartEntryRef> for ChartEntryPayload {
    fn from(entry: ChartEntryRef) -> Self {
        let (allowed_actions, enter_in_error_refusal) =
            chart_entry_actions(entry.stream, &entry.status, entry.is_extraction);
        ChartEntryPayload {
            id: entry.id,
            stream: entry.stream.into(),
            command_id: entry.command_id,
            tooth: entry.tooth,
            surfaces: entry.surfaces,
            region_kind: entry.region_kind,
            region: entry.region,
            kind: entry.kind,
            material: entry.material.map(MaterialPayload::from),
            label: entry.label,
            status: entry.status,
            date: date_text(entry.date),
            provider: entry.provider,
            position: entry.position,
            undoable_by_reader: entry.undoable_by_reader,
            undo_command_id: entry.undo_command_id,
            allowed_actions,
            enter_in_error_refusal,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct DocumentPayload {
    pub id: String,
    pub kind: String,
    pub media_type: String,
    pub status: String,
    pub teeth: Vec<String>,
    pub procedure_id: Option<String>,
    pub provider_name: Option<String>,
    pub acquired_on: Option<String>,
    pub registered_at: String,
}

impl From<ListedDocument> for DocumentPayload {
    fn from(document: ListedDocument) -> Self {
        DocumentPayload {
            id: document.id,
            kind: document.kind,
            media_type: document.media_type,
            status: document.status,
            teeth: document.teeth,
            procedure_id: document.procedure_id,
            provider_name: document.provider_name,
            acquired_on: document.acquired_on.map(date_text),
            registered_at: instant_text(document.registered_at),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ChartStopPayload {
    pub date: String,
    pub pinned: bool,
}

impl From<ChartStop> for ChartStopPayload {
    fn from(stop: ChartStop) -> Self {
        ChartStopPayload {
            date: date_text(stop.date),
            pinned: stop.pinned,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ProcedureCodePayload {
    pub id: String,
    pub code: String,
    pub label: String,
    pub treatment_area: Option<String>,
    pub surface_count: Option<i64>,
    pub chart_effect: Option<String>,
    pub first_effective_from: Option<String>,
}

impl From<ProcedureCodeRow> for ProcedureCodePayload {
    fn from(row: ProcedureCodeRow) -> Self {
        ProcedureCodePayload {
            id: row.id,
            code: row.code,
            label: row.label,
            treatment_area: row.treatment_area,
            surface_count: row.surface_count,
            chart_effect: row.chart_effect,
            first_effective_from: row.first_effective_from,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ProcedureCodeCatalogPayload {
    pub code_edition: String,
    pub codes: Vec<ProcedureCodePayload>,
}

impl From<ProcedureCodeCatalog> for ProcedureCodeCatalogPayload {
    fn from(catalog: ProcedureCodeCatalog) -> Self {
        ProcedureCodeCatalogPayload {
            code_edition: catalog.code_edition,
            codes: catalog
                .codes
                .into_iter()
                .map(ProcedureCodePayload::from)
                .collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct OpenPlannedItemPayload {
    pub plan_item_id: String,
    pub procedure_code_id: String,
    pub label: String,
    pub phase: i64,
    pub material: Option<MaterialPayload>,
    pub alloy: Option<AlloyGradePayload>,
    pub target: AnatomicalTargetPayload,
}

impl From<OpenPlannedItem> for OpenPlannedItemPayload {
    fn from(item: OpenPlannedItem) -> Self {
        OpenPlannedItemPayload {
            plan_item_id: item.plan_item_id,
            procedure_code_id: item.procedure_code_id,
            label: item.label,
            phase: item.phase,
            material: item.material.map(MaterialPayload::from),
            alloy: item.alloy.map(AlloyGradePayload::from),
            target: AnatomicalTargetPayload {
                numbering_system: item.numbering_system,
                tooth: item.tooth,
                surfaces: item.surfaces,
                region_kind: item.region_kind,
                region: item.region,
            },
        }
    }
}

#[derive(Debug, Clone, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ChartCommandRequest {
    pub idempotency_key: String,
    #[serde(default)]
    pub commands: Vec<CoreCommandPayload>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ChartCommandResult {
    pub command_id: String,
    pub command_ids: Vec<String>,
    pub undoable: bool,
    pub warnings: Vec<ChartCommandWarning>,
    pub perio_sites: Vec<PerioWrittenPayload>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub perio_exam_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub perio_exam_revision: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct PerioWrittenPayload {
    pub tooth: u8,
    pub site: PerioSitePayload,
    pub depth_mm: Option<u8>,
    pub under_threshold: bool,
    pub bleeding: Option<bool>,
    pub suppuration: Option<bool>,
    pub recession_mm: Option<i8>,
}

impl From<WrittenSite> for PerioWrittenPayload {
    fn from(written: WrittenSite) -> Self {
        PerioWrittenPayload {
            tooth: written.tooth,
            site: written.site.into(),
            depth_mm: written.depth_mm,
            under_threshold: written.under_threshold,
            bleeding: written.bleeding,
            suppuration: written.suppuration,
            recession_mm: written.recession_mm,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ChartCommandWarning {
    CodeAnatomy {
        item_index: Option<i64>,
        warning: CodeAnatomyWarningPayload,
    },
    RetiredCode {
        item_index: i64,
        retired_in: i32,
        replacement_code_ids: Vec<String>,
    },
    Clinical {
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CodeAnatomyWarningPayload {
    TargetNotForTreatmentArea { treatment_area: String },
    ToothTargetMissing,
    SurfacesMissing,
    SurfacesNotExpected,
    SurfaceCountMismatch { expected: i64, actual: i64 },
}

impl From<CodeAnatomyWarning> for CodeAnatomyWarningPayload {
    fn from(warning: CodeAnatomyWarning) -> Self {
        match warning {
            CodeAnatomyWarning::TargetNotForTreatmentArea { treatment_area } => {
                CodeAnatomyWarningPayload::TargetNotForTreatmentArea {
                    treatment_area: treatment_area_name(treatment_area).to_string(),
                }
            }
            CodeAnatomyWarning::ToothTargetMissing => CodeAnatomyWarningPayload::ToothTargetMissing,
            CodeAnatomyWarning::SurfacesMissing => CodeAnatomyWarningPayload::SurfacesMissing,
            CodeAnatomyWarning::SurfacesNotExpected => {
                CodeAnatomyWarningPayload::SurfacesNotExpected
            }
            CodeAnatomyWarning::SurfaceCountMismatch { expected, actual } => {
                CodeAnatomyWarningPayload::SurfaceCountMismatch { expected, actual }
            }
        }
    }
}

fn treatment_area_name(area: TreatmentArea) -> &'static str {
    match area {
        TreatmentArea::None => "none",
        TreatmentArea::Mouth => "mouth",
        TreatmentArea::Arch => "arch",
        TreatmentArea::Quadrant => "quadrant",
        TreatmentArea::Sextant => "sextant",
        TreatmentArea::Tooth => "tooth",
        TreatmentArea::ToothRange => "tooth_range",
        TreatmentArea::Surface => "surface",
    }
}

impl ChartCommandWarning {
    fn from_anatomy(warning: CodeAnatomyWarning, item_index: Option<i64>) -> Self {
        ChartCommandWarning::CodeAnatomy {
            item_index,
            warning: warning.into(),
        }
    }

    fn from_plan_item(warning: &PlanItemWarning) -> Self {
        match &warning.warning {
            PlanWarning::CodeAnatomy(anatomy) => {
                Self::from_anatomy(*anatomy, Some(warning.item_index as i64))
            }
            PlanWarning::RetiredCode {
                retired_in,
                replacement_code_ids,
            } => ChartCommandWarning::RetiredCode {
                item_index: warning.item_index as i64,
                retired_in: *retired_in,
                replacement_code_ids: replacement_code_ids.clone(),
            },
        }
    }
}

pub(crate) fn procedure_warnings(completion: &ProcedureCompletion) -> Vec<ChartCommandWarning> {
    let mut warnings = anatomy_warnings(&completion.warnings);
    warnings.extend(
        completion
            .clinical_warnings
            .iter()
            .cloned()
            .map(|message| ChartCommandWarning::Clinical { message }),
    );
    warnings
}

pub(crate) fn anatomy_warnings(warnings: &[CodeAnatomyWarning]) -> Vec<ChartCommandWarning> {
    warnings
        .iter()
        .copied()
        .map(|warning| ChartCommandWarning::from_anatomy(warning, None))
        .collect()
}

pub(crate) fn plan_warnings(saved: &SavedPlanVersion) -> Vec<ChartCommandWarning> {
    saved
        .warnings
        .iter()
        .map(ChartCommandWarning::from_plan_item)
        .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct RegisterPersonPayload {
    pub first_name: String,
    pub last_name: String,
    pub birth_date: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub mobile_phone: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub email: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct RegisterPatientRequest {
    pub idempotency_key: String,
    pub home_office_id: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub person: Option<RegisterPersonPayload>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub person_id: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub responsible_person_id: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub duplicate_override: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub referral_source_id: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub referral_note: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub referring_provider_id: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub incoming_referral_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct RegisteredPatientPayload {
    pub patient_id: String,
    pub person_id: String,
    pub chart_id: String,
}

impl From<Registered> for RegisteredPatientPayload {
    fn from(registered: Registered) -> Self {
        RegisteredPatientPayload {
            patient_id: registered.patient_id,
            person_id: registered.person_id,
            chart_id: registered.chart_id,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct CreatePersonRequest {
    pub idempotency_key: String,
    pub first_name: String,
    pub last_name: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub birth_date: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub mobile_phone: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub email: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct CreatedPersonPayload {
    pub person_id: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SubscriberRelationshipPayload {
    #[serde(rename = "self")]
    #[ts(rename = "self")]
    SelfSubscriber,
    Spouse,
    Child,
    Other,
}

impl From<SubscriberRelationshipPayload> for SubscriberRelationship {
    fn from(relationship: SubscriberRelationshipPayload) -> Self {
        match relationship {
            SubscriberRelationshipPayload::SelfSubscriber => SubscriberRelationship::SelfSubscriber,
            SubscriberRelationshipPayload::Spouse => SubscriberRelationship::Spouse,
            SubscriberRelationshipPayload::Child => SubscriberRelationship::Child,
            SubscriberRelationshipPayload::Other => SubscriberRelationship::Other,
        }
    }
}

impl From<SubscriberRelationship> for SubscriberRelationshipPayload {
    fn from(relationship: SubscriberRelationship) -> Self {
        match relationship {
            SubscriberRelationship::SelfSubscriber => SubscriberRelationshipPayload::SelfSubscriber,
            SubscriberRelationship::Spouse => SubscriberRelationshipPayload::Spouse,
            SubscriberRelationship::Child => SubscriberRelationshipPayload::Child,
            SubscriberRelationship::Other => SubscriberRelationshipPayload::Other,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum CoverageOrdinalPayload {
    Primary,
    Secondary,
}

impl From<CoverageOrdinalPayload> for CoverageOrdinal {
    fn from(ordinal: CoverageOrdinalPayload) -> Self {
        match ordinal {
            CoverageOrdinalPayload::Primary => CoverageOrdinal::Primary,
            CoverageOrdinalPayload::Secondary => CoverageOrdinal::Secondary,
        }
    }
}

impl From<CoverageOrdinal> for CoverageOrdinalPayload {
    fn from(ordinal: CoverageOrdinal) -> Self {
        match ordinal {
            CoverageOrdinal::Primary => CoverageOrdinalPayload::Primary,
            CoverageOrdinal::Secondary => CoverageOrdinalPayload::Secondary,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct AddCoverageRequest {
    pub idempotency_key: String,
    pub insurance_plan_id: String,
    pub subscriber_person_id: String,
    pub subscriber_relationship: SubscriberRelationshipPayload,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub member_id: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub group_number: Option<String>,
    pub ordinal: CoverageOrdinalPayload,
    pub effective_from: String,
    #[serde(default)]
    pub demote_existing_primary: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoverageOrderSuggestionQuery {
    pub insurance_plan_id: String,
    pub subscriber_person_id: String,
    pub subscriber_relationship: SubscriberRelationshipPayload,
    pub effective_from: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum CoverageOrderReasonPayload {
    MedicaidLast,
    OwnPlanFirst,
    BirthdayRule,
    LongerCoverage,
}

impl From<CoverageOrderReason> for CoverageOrderReasonPayload {
    fn from(reason: CoverageOrderReason) -> Self {
        match reason {
            CoverageOrderReason::MedicaidLast => CoverageOrderReasonPayload::MedicaidLast,
            CoverageOrderReason::OwnPlanFirst => CoverageOrderReasonPayload::OwnPlanFirst,
            CoverageOrderReason::BirthdayRule => CoverageOrderReasonPayload::BirthdayRule,
            CoverageOrderReason::LongerCoverage => CoverageOrderReasonPayload::LongerCoverage,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct CoverageOrderSuggestionPayload {
    pub suggested_ordinal: Option<CoverageOrdinalPayload>,
    pub reason: Option<CoverageOrderReasonPayload>,
    pub swap_existing_primary_plan_name: Option<String>,
}

impl From<CoverageOrderSuggestion> for CoverageOrderSuggestionPayload {
    fn from(suggestion: CoverageOrderSuggestion) -> Self {
        CoverageOrderSuggestionPayload {
            suggested_ordinal: suggestion.suggested_ordinal.map(Into::into),
            reason: suggestion.reason.map(Into::into),
            swap_existing_primary_plan_name: suggestion.swap_existing_primary_plan_name,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SexPayload {
    Female,
    Male,
    Other,
}

impl From<SexPayload> for Sex {
    fn from(sex: SexPayload) -> Self {
        match sex {
            SexPayload::Female => Sex::Female,
            SexPayload::Male => Sex::Male,
            SexPayload::Other => Sex::Other,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SetPersonDetailsRequest {
    pub idempotency_key: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub preferred_name: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub sex: Option<SexPayload>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub language: Option<String>,
    pub interpreter_needed: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct PersonDetailsSetPayload {
    pub person_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SetProviderOfRecordRequest {
    pub idempotency_key: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub provider_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ProviderOfRecordSetPayload {
    pub patient_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SetTreatmentFollowUpOwnerRequest {
    pub idempotency_key: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub user_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct TreatmentFollowUpOwnerSetPayload {
    pub patient_id: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct StaffPayload {
    pub id: String,
    pub name: String,
}

impl From<User> for StaffPayload {
    fn from(user: User) -> Self {
        StaffPayload {
            id: user.id,
            name: user.name,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SetRecallPlanRequest {
    pub idempotency_key: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub interval_months: Option<u32>,
    pub kind: RecallKindPayload,
    pub restart: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct RecallPlanSetPayload {
    pub patient_id: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct RecallPlanPayload {
    pub interval_months: Option<u32>,
    pub kind: RecallKindPayload,
    pub from: Option<String>,
}

impl From<PatientRecallPlan> for RecallPlanPayload {
    fn from(plan: PatientRecallPlan) -> Self {
        RecallPlanPayload {
            interval_months: plan.interval_months,
            kind: plan.kind.into(),
            from: plan.from.map(date_text),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ProviderOfRecordPayload {
    pub id: String,
    pub name: String,
}

impl From<ProviderOfRecord> for ProviderOfRecordPayload {
    fn from(provider: ProviderOfRecord) -> Self {
        ProviderOfRecordPayload {
            id: provider.id,
            name: provider.name,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct OfficeProviderPayload {
    pub id: String,
    pub name: String,
    pub provider_role: Option<String>,
}

impl From<ListedProvider> for OfficeProviderPayload {
    fn from(provider: ListedProvider) -> Self {
        OfficeProviderPayload {
            id: provider.id,
            name: provider.name,
            provider_role: provider.role,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct CoverageAddedPayload {
    pub coverage_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct PredeterminationItemResponseRequest {
    pub plan_item_id: String,
    pub approved_cents: i64,
    pub patient_portion_cents: i64,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub coinsurance_pct: Option<i64>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub reduction_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct RecordPredeterminationRequest {
    pub idempotency_key: String,
    pub coverage_id: String,
    pub plan_item_ids: Vec<String>,
    pub number: String,
    pub approved_cents: i64,
    pub expires_on: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub request_id: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub patient_portion_cents: Option<i64>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub items: Option<Vec<PredeterminationItemResponseRequest>>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct PredeterminationRecordedPayload {
    pub predetermination_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct RequestPredeterminationRequest {
    pub idempotency_key: String,
    pub coverage_id: String,
    pub plan_item_ids: Vec<String>,
    pub document_ids: Vec<String>,
    pub narrative: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct PredeterminationRequestRecordedPayload {
    pub request_id: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct DuplicateCandidatePayload {
    pub person_id: String,
    pub patient_id: Option<String>,
    pub display_name: String,
    pub birth_date: Option<String>,
    pub mobile_phone: Option<String>,
    pub chart_number: Option<String>,
}

impl From<DuplicateCandidate> for DuplicateCandidatePayload {
    fn from(candidate: DuplicateCandidate) -> Self {
        DuplicateCandidatePayload {
            person_id: candidate.person_id,
            patient_id: candidate.patient_id,
            display_name: candidate.display_name,
            birth_date: candidate.birth_date.map(date_text),
            mobile_phone: candidate.mobile_phone,
            chart_number: candidate.chart_number,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct DuplicatePatientPayload {
    pub error: String,
    pub message: String,
    pub candidates: Vec<DuplicateCandidatePayload>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct PersonHitPayload {
    pub person_id: String,
    pub display_name: String,
    pub birth_date: Option<String>,
    pub patient_id: Option<String>,
}

impl From<PersonHit> for PersonHitPayload {
    fn from(hit: PersonHit) -> Self {
        PersonHitPayload {
            person_id: hit.person_id,
            display_name: hit.display_name,
            birth_date: hit.birth_date.map(date_text),
            patient_id: hit.patient_id,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PlanKindPayload {
    Ppo,
    Dhmo,
}

impl From<PlanKind> for PlanKindPayload {
    fn from(kind: PlanKind) -> Self {
        match kind {
            PlanKind::Ppo => PlanKindPayload::Ppo,
            PlanKind::Dhmo => PlanKindPayload::Dhmo,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct InsurancePlanPayload {
    pub insurance_plan_id: String,
    pub name: String,
    pub carrier_id: String,
    pub carrier_name: String,
    pub is_medicaid: bool,
    pub plan_kind: PlanKindPayload,
    pub monthly_capitation_cents: Option<i64>,
}

impl From<PlanListing> for InsurancePlanPayload {
    fn from(plan: PlanListing) -> Self {
        InsurancePlanPayload {
            insurance_plan_id: plan.insurance_plan_id,
            name: plan.name,
            carrier_id: plan.carrier_id,
            carrier_name: plan.carrier_name,
            is_medicaid: plan.is_medicaid,
            plan_kind: plan.plan_kind.into(),
            monthly_capitation_cents: plan.monthly_capitation_cents,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct CreateDhmoPlanRequest {
    pub idempotency_key: String,
    pub carrier_name: String,
    pub name: String,
    pub monthly_capitation_cents: i64,
    pub fee_schedule_id: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ResponsiblePartyPayload {
    pub person_id: String,
    pub display_name: String,
    pub mobile_phone: Option<String>,
    pub is_self: bool,
    pub is_guardian: bool,
}

impl From<ResponsibleView> for ResponsiblePartyPayload {
    fn from(party: ResponsibleView) -> Self {
        ResponsiblePartyPayload {
            person_id: party.person_id,
            display_name: party.display_name,
            mobile_phone: party.mobile_phone,
            is_self: party.is_self,
            is_guardian: party.is_guardian,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum VerificationOutcomePayload {
    BenefitsConfirmed,
    BenefitsNotConfirmed,
    Terminated,
}

impl From<VerificationOutcomePayload> for VerificationOutcome {
    fn from(outcome: VerificationOutcomePayload) -> Self {
        match outcome {
            VerificationOutcomePayload::BenefitsConfirmed => VerificationOutcome::BenefitsConfirmed,
            VerificationOutcomePayload::BenefitsNotConfirmed => {
                VerificationOutcome::BenefitsNotConfirmed
            }
            VerificationOutcomePayload::Terminated => VerificationOutcome::Terminated,
        }
    }
}

impl From<VerificationOutcome> for VerificationOutcomePayload {
    fn from(outcome: VerificationOutcome) -> Self {
        match outcome {
            VerificationOutcome::BenefitsConfirmed => VerificationOutcomePayload::BenefitsConfirmed,
            VerificationOutcome::BenefitsNotConfirmed => {
                VerificationOutcomePayload::BenefitsNotConfirmed
            }
            VerificationOutcome::Terminated => VerificationOutcomePayload::Terminated,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum VerificationSourcePayload {
    Phone,
    Portal,
}

impl From<VerificationSourcePayload> for VerificationSource {
    fn from(source: VerificationSourcePayload) -> Self {
        match source {
            VerificationSourcePayload::Phone => VerificationSource::Phone,
            VerificationSourcePayload::Portal => VerificationSource::Portal,
        }
    }
}

impl From<VerificationSource> for VerificationSourcePayload {
    fn from(source: VerificationSource) -> Self {
        match source {
            VerificationSource::Phone => VerificationSourcePayload::Phone,
            VerificationSource::Portal => VerificationSourcePayload::Portal,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct RecordVerificationRequest {
    pub idempotency_key: String,
    pub outcome: VerificationOutcomePayload,
    pub verified_on: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub terminated_on: Option<String>,
    pub source: VerificationSourcePayload,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub reference: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub annual_max_remaining_cents: Option<i64>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub deductible_remaining_cents: Option<i64>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct VerificationRecordedPayload {
    pub verification_id: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct VerificationPayload {
    pub verification_id: String,
    pub outcome: VerificationOutcomePayload,
    pub verified_on: String,
    pub terminated_on: Option<String>,
    pub source: VerificationSourcePayload,
    pub reference: Option<String>,
    pub annual_max_remaining_cents: Option<i64>,
    pub deductible_remaining_cents: Option<i64>,
    pub recorded_at: String,
}

impl From<VerificationView> for VerificationPayload {
    fn from(verification: VerificationView) -> Self {
        VerificationPayload {
            verification_id: verification.verification_id,
            outcome: verification.outcome.into(),
            verified_on: date_text(verification.verified_on),
            terminated_on: verification.terminated_on.map(date_text),
            source: verification.source.into(),
            reference: verification.reference,
            annual_max_remaining_cents: verification.annual_max_remaining_cents,
            deductible_remaining_cents: verification.deductible_remaining_cents,
            recorded_at: verification.recorded_at,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum CoverageCardSidePayload {
    Front,
    Back,
    Both,
}

impl From<CoverageCardSidePayload> for CoverageCardSide {
    fn from(side: CoverageCardSidePayload) -> Self {
        match side {
            CoverageCardSidePayload::Front => CoverageCardSide::Front,
            CoverageCardSidePayload::Back => CoverageCardSide::Back,
            CoverageCardSidePayload::Both => CoverageCardSide::Both,
        }
    }
}

impl From<CoverageCardSide> for CoverageCardSidePayload {
    fn from(side: CoverageCardSide) -> Self {
        match side {
            CoverageCardSide::Front => CoverageCardSidePayload::Front,
            CoverageCardSide::Back => CoverageCardSidePayload::Back,
            CoverageCardSide::Both => CoverageCardSidePayload::Both,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ScanInsuranceCardRequest {
    pub idempotency_key: String,
    pub relative_path: String,
    pub side: CoverageCardSidePayload,
    pub insurance_plan_id: String,
    pub subscriber_person_id: String,
    pub subscriber_relationship: SubscriberRelationshipPayload,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub member_id: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub group_number: Option<String>,
    pub ordinal: CoverageOrdinalPayload,
    pub effective_from: String,
    #[serde(default)]
    pub demote_existing_primary: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ScannedCoverageCardPayload {
    pub coverage_id: String,
    pub coverage_document_id: String,
    pub document_id: String,
}

impl From<ScannedCoverageCard> for ScannedCoverageCardPayload {
    fn from(scanned: ScannedCoverageCard) -> Self {
        ScannedCoverageCardPayload {
            coverage_id: scanned.coverage_id,
            coverage_document_id: scanned.coverage_document_id,
            document_id: scanned.document_id,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct CoverageDocumentPayload {
    pub coverage_document_id: String,
    pub document_id: String,
    pub side: CoverageCardSidePayload,
    pub file_name: String,
    pub media_type: String,
    pub scanned_at: String,
}

impl From<CoverageDocumentView> for CoverageDocumentPayload {
    fn from(document: CoverageDocumentView) -> Self {
        CoverageDocumentPayload {
            coverage_document_id: document.coverage_document_id,
            document_id: document.document_id,
            side: document.side.into(),
            file_name: document.file_name,
            media_type: document.media_type,
            scanned_at: document.scanned_at,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct CoveragePayload {
    pub coverage_id: String,
    pub insurance_plan_id: String,
    pub plan_name: String,
    pub carrier_name: String,
    pub plan_kind: PlanKindPayload,
    pub monthly_capitation_cents: Option<i64>,
    pub subscriber_person_id: String,
    pub subscriber_name: String,
    pub subscriber_relationship: SubscriberRelationshipPayload,
    pub member_id: Option<String>,
    pub group_number: Option<String>,
    pub ordinal: CoverageOrdinalPayload,
    pub effective_from: String,
    pub effective_to: Option<String>,
    pub verifications: Vec<VerificationPayload>,
    pub card_documents: Vec<CoverageDocumentPayload>,
}

impl From<CoverageView> for CoveragePayload {
    fn from(coverage: CoverageView) -> Self {
        CoveragePayload {
            coverage_id: coverage.coverage_id,
            insurance_plan_id: coverage.insurance_plan_id,
            plan_name: coverage.plan_name,
            carrier_name: coverage.carrier_name,
            plan_kind: coverage.plan_kind.into(),
            monthly_capitation_cents: coverage.monthly_capitation_cents,
            subscriber_person_id: coverage.subscriber_person_id,
            subscriber_name: coverage.subscriber_name,
            subscriber_relationship: coverage.subscriber_relationship.into(),
            member_id: coverage.member_id,
            group_number: coverage.group_number,
            ordinal: coverage.ordinal.into(),
            effective_from: date_text(coverage.effective_from),
            effective_to: coverage.effective_to.map(date_text),
            verifications: coverage
                .verifications
                .into_iter()
                .map(VerificationPayload::from)
                .collect(),
            card_documents: coverage
                .card_documents
                .into_iter()
                .map(CoverageDocumentPayload::from)
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct RegistrationPayload {
    pub patient_id: String,
    pub person_id: String,
    pub display_name: String,
    pub birth_date: Option<String>,
    pub mobile_phone: Option<String>,
    pub email: Option<String>,
    pub chart_number: Option<String>,
    pub home_office_id: String,
    pub preferred_name: Option<String>,
    pub sex: Option<String>,
    pub language: Option<String>,
    pub interpreter_needed: bool,
    pub provider_of_record: Option<ProviderOfRecordPayload>,
    pub responsible_party: Option<ResponsiblePartyPayload>,
    pub coverage: Vec<CoveragePayload>,
    pub recall_plan: RecallPlanPayload,
    pub referral: Option<PatientReferralPayload>,
    pub incoming_referrals: Vec<IncomingReferralPayload>,
    pub outreach_stop: Option<OutreachStopPayload>,
    pub communication_preference: Option<CommunicationPreferencePayload>,
    pub marketing_consent: Option<MarketingConsentPayload>,
    pub allowed_actions: Vec<String>,
    pub merged_into: Option<PatientMergeRedirectPayload>,
}

impl From<RegistrationView> for RegistrationPayload {
    fn from(view: RegistrationView) -> Self {
        RegistrationPayload {
            patient_id: view.patient_id,
            person_id: view.person_id,
            display_name: view.display_name,
            birth_date: view.birth_date.map(date_text),
            mobile_phone: view.mobile_phone,
            email: view.email,
            chart_number: view.chart_number,
            home_office_id: view.home_office_id,
            preferred_name: view.preferred_name,
            sex: view.sex,
            language: view.language,
            interpreter_needed: view.interpreter_needed,
            provider_of_record: view.provider_of_record.map(Into::into),
            responsible_party: view.responsible_party.map(Into::into),
            coverage: view.coverage.into_iter().map(Into::into).collect(),
            recall_plan: view.recall_plan.into(),
            referral: view.referral.map(Into::into),
            incoming_referrals: view
                .incoming_referrals
                .into_iter()
                .map(Into::into)
                .collect(),
            outreach_stop: view.outreach_stop.map(Into::into),
            communication_preference: view.communication_preference.map(Into::into),
            marketing_consent: view.marketing_consent.map(Into::into),
            allowed_actions: view
                .allowed_actions
                .into_iter()
                .map(|action| action.as_str().to_string())
                .collect(),
            merged_into: view.merged_into.map(Into::into),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct PatientReferralPayload {
    pub source_id: String,
    pub source: String,
    pub note: Option<String>,
}

impl From<PatientReferral> for PatientReferralPayload {
    fn from(referral: PatientReferral) -> Self {
        PatientReferralPayload {
            source_id: referral.source_id,
            source: referral.source,
            note: referral.note,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ReferralSourcePayload {
    pub id: String,
    pub name: String,
    pub retired: bool,
}

impl From<ReferralSource> for ReferralSourcePayload {
    fn from(source: ReferralSource) -> Self {
        ReferralSourcePayload {
            id: source.id,
            name: source.name,
            retired: source.retired,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SetReferralSourceRequest {
    pub idempotency_key: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub id: Option<String>,
    pub name: String,
    pub retired: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ReferralSourceSetPayload {
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SetPatientReferralRequest {
    pub idempotency_key: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub referral_source_id: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct PatientReferralSetPayload {
    pub patient_id: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum DepositKindPayload {
    Bank,
    Card,
}

impl From<DepositKindPayload> for DepositKind {
    fn from(kind: DepositKindPayload) -> Self {
        match kind {
            DepositKindPayload::Bank => DepositKind::Bank,
            DepositKindPayload::Card => DepositKind::Card,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct DepositRequest {
    pub idempotency_key: String,
    pub office_id: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub kind: Option<DepositKindPayload>,
    pub amount_cents: i64,
    #[ts(optional = nullable)]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct DepositedPayload {
    pub entry_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ClosePeriodRequest {
    pub idempotency_key: String,
    pub through: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub override_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ReopenPeriodRequest {
    pub idempotency_key: String,
    pub through: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct PeriodClosedPayload {
    pub closed_through: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq, TS)]
pub struct CloseBlockerPayload {
    pub kind: String,
    pub office_id: String,
    pub deposit_kind: Option<String>,
    pub count: i64,
    pub cents: i64,
}

impl CloseBlockerPayload {
    pub fn grouped(items: &[Item]) -> Vec<Self> {
        let mut groups: Vec<Self> = Vec::new();
        for item in items {
            let kind = item.kind.as_str();
            let deposit_kind = item.deposit_kind.map(DepositKind::as_str);
            let existing = groups.iter_mut().find(|group| {
                group.kind == kind
                    && group.office_id == item.office_id
                    && group.deposit_kind.as_deref() == deposit_kind
            });
            match existing {
                Some(group) => {
                    group.count += 1;
                    group.cents += item.cents;
                }
                None => groups.push(Self {
                    kind: kind.to_string(),
                    office_id: item.office_id.clone(),
                    deposit_kind: deposit_kind.map(str::to_string),
                    count: 1,
                    cents: item.cents,
                }),
            }
        }
        groups
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct CloseBlockedPayload {
    pub error: String,
    pub message: String,
    pub override_allowed: bool,
    pub blockers: Vec<CloseBlockerPayload>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ProductionLinePayload {
    pub provider_id: Option<String>,
    pub provider: String,
    pub count: i64,
    pub cents: i64,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct AdjustmentLinePayload {
    pub account_role: String,
    pub count: i64,
    pub cents: i64,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct TenderLinePayload {
    pub tender: String,
    pub count: i64,
    pub cents: i64,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct DepositLinePayload {
    pub entry_id: String,
    pub cents: i64,
    pub undeposited_cents: i64,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct CorrectionLinePayload {
    pub entry_id: String,
    pub reverses_id: String,
    pub kind: CorrectionKindPayload,
    pub cents: i64,
}

#[derive(Debug, Clone, Copy, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum CorrectionKindPayload {
    Charge,
    Payment,
    CreditReturn,
    Deposit,
    Other,
}

impl From<CorrectionKind> for CorrectionKindPayload {
    fn from(kind: CorrectionKind) -> Self {
        match kind {
            CorrectionKind::Charge => CorrectionKindPayload::Charge,
            CorrectionKind::Payment => CorrectionKindPayload::Payment,
            CorrectionKind::CreditReturn => CorrectionKindPayload::CreditReturn,
            CorrectionKind::Deposit => CorrectionKindPayload::Deposit,
            CorrectionKind::Other => CorrectionKindPayload::Other,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ProductionBlockPayload {
    pub total_cents: i64,
    pub lines: Vec<ProductionLinePayload>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct AdjustmentBlockPayload {
    pub total_cents: i64,
    pub lines: Vec<AdjustmentLinePayload>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct TenderBlockPayload {
    pub total_cents: i64,
    pub lines: Vec<TenderLinePayload>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct DepositBlockPayload {
    pub total_cents: i64,
    pub lines: Vec<DepositLinePayload>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct CorrectionBlockPayload {
    pub total_cents: i64,
    pub lines: Vec<CorrectionLinePayload>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct DaySheetPayload {
    pub office_id: String,
    pub day: String,
    pub closed: bool,
    pub closed_through: Option<String>,
    pub production: ProductionBlockPayload,
    pub adjustments: AdjustmentBlockPayload,
    pub collections: TenderBlockPayload,
    pub refunds: TenderBlockPayload,
    pub deposits: DepositBlockPayload,
    pub corrections: CorrectionBlockPayload,
    pub net_production_cents: i64,
    pub undeposited_cents: i64,
    pub bank_undeposited_cents: i64,
    pub card_undeposited_cents: i64,
}

impl From<DaySheet> for DaySheetPayload {
    fn from(sheet: DaySheet) -> Self {
        DaySheetPayload {
            office_id: sheet.office_id,
            day: date_text(sheet.day),
            closed: sheet.closed,
            closed_through: sheet.closed_through.map(date_text),
            production: ProductionBlockPayload {
                total_cents: sheet.production.total_cents,
                lines: sheet
                    .production
                    .lines
                    .into_iter()
                    .map(|line| ProductionLinePayload {
                        provider_id: line.provider_id,
                        provider: line.provider,
                        count: line.count,
                        cents: line.cents,
                    })
                    .collect(),
            },
            adjustments: AdjustmentBlockPayload {
                total_cents: sheet.adjustments.total_cents,
                lines: sheet
                    .adjustments
                    .lines
                    .into_iter()
                    .map(|line| AdjustmentLinePayload {
                        account_role: line.account_role,
                        count: line.count,
                        cents: line.cents,
                    })
                    .collect(),
            },
            collections: tender_block(sheet.collections),
            refunds: tender_block(sheet.refunds),
            deposits: DepositBlockPayload {
                total_cents: sheet.deposits.total_cents,
                lines: sheet
                    .deposits
                    .lines
                    .into_iter()
                    .map(|line| DepositLinePayload {
                        entry_id: line.entry_id,
                        cents: line.cents,
                        undeposited_cents: line.undeposited_cents,
                        reason: line.reason,
                    })
                    .collect(),
            },
            corrections: CorrectionBlockPayload {
                total_cents: sheet.corrections.total_cents,
                lines: sheet
                    .corrections
                    .lines
                    .into_iter()
                    .map(|line| CorrectionLinePayload {
                        entry_id: line.entry_id,
                        reverses_id: line.reverses_id,
                        kind: line.kind.into(),
                        cents: line.cents,
                    })
                    .collect(),
            },
            net_production_cents: sheet.net_production_cents,
            undeposited_cents: sheet.undeposited_cents,
            bank_undeposited_cents: sheet.undeposited_cents - sheet.card_undeposited_cents,
            card_undeposited_cents: sheet.card_undeposited_cents,
        }
    }
}

fn tender_block(block: Block<TenderLine>) -> TenderBlockPayload {
    TenderBlockPayload {
        total_cents: block.total_cents,
        lines: block
            .lines
            .into_iter()
            .map(|line| TenderLinePayload {
                tender: line.tender,
                count: line.count,
                cents: line.cents,
            })
            .collect(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum LimitKindPayload {
    Unknown,
    Unlimited,
    Amount,
}

fn limit_parts(limit: Limit) -> (LimitKindPayload, Option<i64>) {
    match limit {
        Limit::Unknown => (LimitKindPayload::Unknown, None),
        Limit::Unlimited => (LimitKindPayload::Unlimited, None),
        Limit::Amount(cents) => (LimitKindPayload::Amount, Some(cents)),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ResponsibleRelationshipPayload {
    #[serde(rename = "self")]
    SelfParty,
    Guardian,
    Other,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct SummaryResponsiblePayload {
    pub name: String,
    pub relationship: ResponsibleRelationshipPayload,
    pub is_guardian: bool,
}

impl From<ResponsibleView> for SummaryResponsiblePayload {
    fn from(party: ResponsibleView) -> Self {
        let relationship = if party.is_self {
            ResponsibleRelationshipPayload::SelfParty
        } else if party.is_guardian {
            ResponsibleRelationshipPayload::Guardian
        } else {
            ResponsibleRelationshipPayload::Other
        };
        SummaryResponsiblePayload {
            name: party.display_name,
            relationship,
            is_guardian: party.is_guardian,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct SummaryIdentityPayload {
    pub birth_date: Option<String>,
    pub preferred_name: Option<String>,
    pub sex: Option<String>,
    pub language: Option<String>,
    pub interpreter_needed: bool,
    pub provider_of_record: Option<ProviderOfRecordPayload>,
    pub responsible_party: Option<SummaryResponsiblePayload>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct SummaryVisitPayload {
    pub starts_local: String,
    pub ends_local: String,
    pub operatory: Option<String>,
    pub provider: Option<String>,
    pub appointment_type: Option<String>,
    pub procedure_codes: Vec<String>,
    pub flow: Option<VisitFlowPayload>,
}

impl From<ChartVisit> for SummaryVisitPayload {
    fn from(visit: ChartVisit) -> Self {
        SummaryVisitPayload {
            starts_local: local_datetime_text(visit.starts_local),
            ends_local: local_datetime_text(visit.ends_local),
            operatory: visit.operatory,
            provider: visit
                .provider_segments
                .into_iter()
                .next()
                .map(|segment| segment.provider_name),
            appointment_type: visit.appointment_type,
            procedure_codes: visit.procedure_codes,
            flow: visit.flow.map(Into::into),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct SummaryCoveragePayload {
    pub plan_name: String,
    pub carrier: String,
    pub ordinal: CoverageOrdinalPayload,
    pub plan_kind: PlanKindPayload,
    pub monthly_capitation_cents: Option<i64>,
    pub annual_max_kind: LimitKindPayload,
    pub annual_max_cents: Option<i64>,
    pub deductible_kind: LimitKindPayload,
    pub deductible_cents: Option<i64>,
}

impl From<SummaryCoverage> for SummaryCoveragePayload {
    fn from(coverage: SummaryCoverage) -> Self {
        let (annual_max_kind, annual_max_cents) = limit_parts(coverage.annual_max);
        let (deductible_kind, deductible_cents) = limit_parts(coverage.deductible);
        SummaryCoveragePayload {
            plan_name: coverage.plan_name,
            carrier: coverage.carrier,
            ordinal: coverage.ordinal.into(),
            plan_kind: coverage.plan_kind.into(),
            monthly_capitation_cents: coverage.monthly_capitation_cents,
            annual_max_kind,
            annual_max_cents,
            deductible_kind,
            deductible_cents,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct SummaryMoneyPayload {
    pub balance_cents: i64,
    pub patient_due_cents: i64,
    pub insurance_pending_cents: i64,
    pub write_off_pending_cents: i64,
    pub insurance_estimate_cents: i64,
    pub write_off_estimate_cents: i64,
}

impl From<PatientMoney> for SummaryMoneyPayload {
    fn from(money: PatientMoney) -> Self {
        SummaryMoneyPayload {
            balance_cents: money.balance_cents,
            patient_due_cents: money.patient_due_cents,
            insurance_pending_cents: money.insurance_pending_cents,
            write_off_pending_cents: money.write_off_pending_cents,
            insurance_estimate_cents: money.insurance_estimate_cents,
            write_off_estimate_cents: money.write_off_estimate_cents,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct SummaryRecallPayload {
    pub last_trigger_date: String,
    pub due_date: Option<String>,
}

impl From<ChartRecall> for SummaryRecallPayload {
    fn from(recall: ChartRecall) -> Self {
        SummaryRecallPayload {
            last_trigger_date: date_text(recall.last_trigger_date),
            due_date: recall.due_date.map(date_text),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct SummaryWorstSitePayload {
    pub tooth: u8,
    pub site: PerioSitePayload,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PerioCoveragePayload {
    Complete,
    Partial,
}

impl From<PerioCoverage> for PerioCoveragePayload {
    fn from(coverage: PerioCoverage) -> Self {
        match coverage {
            PerioCoverage::Complete => PerioCoveragePayload::Complete,
            PerioCoverage::Partial => PerioCoveragePayload::Partial,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct SummaryPerioExamPayload {
    pub id: String,
    pub exam_on: String,
    pub worst_depth_mm: Option<u8>,
    pub worst_site: Option<SummaryWorstSitePayload>,
    pub worst_cal_mm: Option<i16>,
    pub worst_cal_site: Option<SummaryWorstSitePayload>,
    pub bleeding_pct_tenths: Option<u32>,
    pub bleeding_sites: u32,
    pub plaque_pct_tenths: Option<u32>,
    pub plaque_sites: u32,
    pub calculus_pct_tenths: Option<u32>,
    pub calculus_sites: u32,
    pub sites_assessed: u32,
    pub sites_eligible: u32,
    pub coverage: PerioCoveragePayload,
    pub worst_mobility: Option<u8>,
    pub mobility_teeth: Vec<u8>,
    pub worst_furcation: Option<u8>,
    pub furcation_sites: Vec<SummaryWorstSitePayload>,
    pub stage: Option<u8>,
    pub grade: Option<String>,
}

impl From<SummaryPerioExam> for SummaryPerioExamPayload {
    fn from(exam: SummaryPerioExam) -> Self {
        SummaryPerioExamPayload {
            id: exam.id,
            exam_on: exam.exam_on,
            worst_depth_mm: exam.worst_depth_mm,
            worst_site: exam.worst_site.map(|worst| SummaryWorstSitePayload {
                tooth: worst.tooth,
                site: worst.site.into(),
            }),
            worst_cal_mm: exam.worst_cal_mm,
            worst_cal_site: exam.worst_cal_site.map(|worst| SummaryWorstSitePayload {
                tooth: worst.tooth,
                site: worst.site.into(),
            }),
            bleeding_pct_tenths: exam.bleeding_pct_tenths,
            bleeding_sites: exam.bleeding_sites,
            plaque_pct_tenths: exam.plaque_pct_tenths,
            plaque_sites: exam.plaque_sites,
            calculus_pct_tenths: exam.calculus_pct_tenths,
            calculus_sites: exam.calculus_sites,
            sites_assessed: exam.sites_assessed,
            sites_eligible: exam.sites_eligible,
            coverage: exam.coverage.into(),
            worst_mobility: exam.worst_mobility,
            mobility_teeth: exam.mobility_teeth,
            worst_furcation: exam.worst_furcation,
            furcation_sites: exam
                .furcation_sites
                .into_iter()
                .map(|worst| SummaryWorstSitePayload {
                    tooth: worst.tooth,
                    site: worst.site.into(),
                })
                .collect(),
            stage: exam.stage,
            grade: exam.grade.map(|grade| grade.as_str().to_string()),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct SummaryPlanItemPayload {
    pub plan_item_id: String,
    pub code: String,
    pub label: String,
    pub phase: i64,
    pub fee_cents: Option<i64>,
    pub status: String,
    pub decision: Option<SummaryDecisionPayload>,
    pub estimate: Option<SummaryEstimatePayload>,
    pub estimate_basis: Option<BasisPayload>,
    pub allowed_actions: Vec<String>,
    pub completed_on: Option<String>,
    pub specialist_completed_on: Option<String>,
    pub specialist_completed_by: Option<String>,
    pub target: Option<String>,
    pub alternative_to: Option<String>,
    pub longevity_note: Option<String>,
    pub counted: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct SummaryDecisionPayload {
    pub decision: String,
    pub reason: Option<String>,
    pub follow_up_on: Option<String>,
    pub decided_on: String,
}

impl From<SummaryDecision> for SummaryDecisionPayload {
    fn from(decision: SummaryDecision) -> Self {
        SummaryDecisionPayload {
            decision: decision.decision,
            reason: decision.reason,
            follow_up_on: decision.follow_up_on.map(date_text),
            decided_on: date_text(decision.decided_on),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct SummaryEstimatePayload {
    pub writeoff_cents: i64,
    pub insurer_cents: i64,
    pub patient_cents: i64,
}

impl From<PayerAmounts> for SummaryEstimatePayload {
    fn from(amounts: PayerAmounts) -> Self {
        SummaryEstimatePayload {
            writeoff_cents: amounts.writeoff_cents,
            insurer_cents: amounts.insurer_cents,
            patient_cents: amounts.patient_cents,
        }
    }
}

impl From<SummaryPlanItem> for SummaryPlanItemPayload {
    fn from(item: SummaryPlanItem) -> Self {
        SummaryPlanItemPayload {
            plan_item_id: item.plan_item_id,
            code: item.code,
            label: item.label,
            phase: item.phase,
            fee_cents: item.fee_cents,
            status: item.status,
            decision: item.decision.map(Into::into),
            estimate: item.estimate.map(Into::into),
            estimate_basis: item.estimate_basis.map(Into::into),
            allowed_actions: item
                .allowed_actions
                .into_iter()
                .map(|action| action.as_str().to_string())
                .collect(),
            completed_on: item.completed_on.map(date_text),
            specialist_completed_on: item.specialist_completed_on.map(date_text),
            specialist_completed_by: item.specialist_completed_by,
            target: item.target,
            alternative_to: item.alternative_to,
            longevity_note: item.longevity_note,
            counted: item.counted,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct SummaryPlanPhasePayload {
    pub phase: i64,
    pub fee_cents: i64,
    pub target_on: Option<String>,
    pub writeoff_cents: Option<i64>,
    pub insurer_cents: Option<i64>,
    pub patient_cents: Option<i64>,
}

impl From<SummaryPlanPhase> for SummaryPlanPhasePayload {
    fn from(phase: SummaryPlanPhase) -> Self {
        SummaryPlanPhasePayload {
            phase: phase.phase,
            fee_cents: phase.fee_cents,
            target_on: phase.target_on.map(date_text),
            writeoff_cents: phase.writeoff_cents,
            insurer_cents: phase.insurer_cents,
            patient_cents: phase.patient_cents,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct SummaryPlanPayload {
    pub version_id: String,
    pub items: Vec<SummaryPlanItemPayload>,
    pub fee_cents: i64,
    pub phases: Vec<SummaryPlanPhasePayload>,
    pub max_note: Option<String>,
    pub unaccepted_cents: i64,
}

impl From<SummaryPlan> for SummaryPlanPayload {
    fn from(plan: SummaryPlan) -> Self {
        SummaryPlanPayload {
            version_id: plan.version_id,
            items: plan.items.into_iter().map(Into::into).collect(),
            fee_cents: plan.fee_cents,
            phases: plan.phases.into_iter().map(Into::into).collect(),
            max_note: plan.max_note,
            unaccepted_cents: plan.unaccepted_cents,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum LabCaseActionPayload {
    Send,
    Acknowledge,
    Ship,
    Receive,
    Invoice,
    LinkVisit,
}

impl From<LabCaseAction> for LabCaseActionPayload {
    fn from(action: LabCaseAction) -> Self {
        match action {
            LabCaseAction::Send => LabCaseActionPayload::Send,
            LabCaseAction::Acknowledge => LabCaseActionPayload::Acknowledge,
            LabCaseAction::Ship => LabCaseActionPayload::Ship,
            LabCaseAction::Receive => LabCaseActionPayload::Receive,
            LabCaseAction::Invoice => LabCaseActionPayload::Invoice,
            LabCaseAction::LinkVisit => LabCaseActionPayload::LinkVisit,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct SummaryLabCaseItemPayload {
    pub plan_item_id: String,
    pub item_text: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct SummaryLabCasePayload {
    pub id: String,
    pub items: Vec<SummaryLabCaseItemPayload>,
    pub lab_id: String,
    pub lab_name: String,
    pub provider_name: String,
    pub material: String,
    pub shade: Option<String>,
    pub impression_on: String,
    pub impression_method: ImpressionMethodPayload,
    pub stage: String,
    pub due_on: String,
    pub sent_on: String,
    pub at_lab_on: Option<String>,
    pub shipped_on: Option<String>,
    pub received_on: Option<String>,
    pub cost_cents: Option<i64>,
    pub invoice_number: Option<String>,
    pub invoiced_on: Option<String>,
    pub fee_cents: Option<i64>,
    pub margin_cents: Option<i64>,
    pub visit_date: Option<String>,
    pub visit_date_withheld: bool,
    pub seat_visits: Vec<NextVisitPayload>,
    pub overdue: bool,
    pub allowed_actions: Vec<LabCaseActionPayload>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct SummaryPredeterminationItemPayload {
    pub plan_item_id: String,
    pub approved_cents: Option<i64>,
    pub patient_portion_cents: Option<i64>,
    pub coinsurance_pct: Option<i64>,
    pub reduction_reason: Option<String>,
    pub reduced: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct SummaryPredeterminationPayload {
    pub id: String,
    pub number: String,
    pub plan_name: String,
    pub approved_cents: i64,
    pub patient_portion_cents: Option<i64>,
    pub expires_on: String,
    pub expired: bool,
    pub plan_item_ids: Vec<String>,
    pub items: Vec<SummaryPredeterminationItemPayload>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct SummaryPredeterminationRequestPayload {
    pub id: String,
    pub carrier: String,
    pub plan_name: String,
    pub sent_on: String,
    pub submitted_cents: i64,
    pub days_outstanding: i64,
    pub plan_item_ids: Vec<String>,
    pub document_count: i64,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct SummaryConditionPayload {
    pub name: String,
    pub recorded_on: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct BookablePlanItemPayload {
    pub plan_item_id: String,
    pub code: String,
    pub label: String,
    pub phase: i64,
    pub target: Option<String>,
    pub appointment_type_id: Option<String>,
    pub sent_lab_due_on: Option<String>,
    pub expired_predetermination_on: Option<String>,
}

impl From<BookablePlanItem> for BookablePlanItemPayload {
    fn from(item: BookablePlanItem) -> Self {
        BookablePlanItemPayload {
            plan_item_id: item.plan_item_id,
            code: item.code,
            label: item.label,
            phase: item.phase,
            target: item.target,
            appointment_type_id: item.appointment_type_id,
            sent_lab_due_on: item.sent_lab_due_on.map(date_text),
            expired_predetermination_on: item.expired_predetermination_on.map(date_text),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct BookingHistoryPayload {
    pub last_visit_on: Option<String>,
    pub last_hygienist: Option<String>,
    pub last_radiograph_on: Option<String>,
}

impl From<BookingHistory> for BookingHistoryPayload {
    fn from(history: BookingHistory) -> Self {
        BookingHistoryPayload {
            last_visit_on: history.last_visit_on.map(date_text),
            last_hygienist: history.last_hygienist,
            last_radiograph_on: history.last_radiograph_on.map(date_text),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ChartSummaryPayload {
    pub identity: SummaryIdentityPayload,
    pub visit: Option<SummaryVisitPayload>,
    pub visit_withheld: bool,
    pub coverage: Vec<SummaryCoveragePayload>,
    pub money: Option<SummaryMoneyPayload>,
    pub recall: Option<SummaryRecallPayload>,
    pub next_visit: Option<NextVisitPayload>,
    pub next_visit_withheld: bool,
    pub perio_exams: Vec<SummaryPerioExamPayload>,
    pub plan: Option<SummaryPlanPayload>,
    pub lab_cases: Vec<SummaryLabCasePayload>,
    pub outgoing_referrals: Vec<OutgoingReferralPayload>,
    pub predeterminations: Vec<SummaryPredeterminationPayload>,
    pub predetermination_requests: Vec<SummaryPredeterminationRequestPayload>,
    pub conditions: Vec<SummaryConditionPayload>,
    pub missing_forms_count: Option<u8>,
    pub perio_maintenance_status: PerioMaintenanceStatusPayload,
}

impl From<ChartSummary> for ChartSummaryPayload {
    fn from(summary: ChartSummary) -> Self {
        ChartSummaryPayload {
            identity: SummaryIdentityPayload {
                birth_date: summary.identity.birth_date.map(date_text),
                preferred_name: summary.identity.preferred_name,
                sex: summary.identity.sex,
                language: summary.identity.language,
                interpreter_needed: summary.identity.interpreter_needed,
                provider_of_record: summary.identity.provider_of_record.map(Into::into),
                responsible_party: summary.identity.responsible_party.map(Into::into),
            },
            visit: summary.visit.map(Into::into),
            visit_withheld: summary.visit_withheld,
            coverage: summary.coverage.into_iter().map(Into::into).collect(),
            money: summary.money.map(Into::into),
            recall: summary.recall.map(Into::into),
            next_visit: summary.next_visit.map(Into::into),
            next_visit_withheld: summary.next_visit_withheld,
            perio_exams: summary.perio_exams.into_iter().map(Into::into).collect(),
            plan: summary.plan.map(Into::into),
            lab_cases: summary
                .lab_cases
                .into_iter()
                .map(|case| SummaryLabCasePayload {
                    id: case.id,
                    items: case
                        .items
                        .into_iter()
                        .map(|item| SummaryLabCaseItemPayload {
                            plan_item_id: item.plan_item_id,
                            item_text: item.item_text,
                        })
                        .collect(),
                    lab_id: case.lab_id,
                    lab_name: case.lab_name,
                    provider_name: case.provider_name,
                    material: case.material,
                    shade: case.shade,
                    impression_on: date_text(case.impression_on),
                    impression_method: case.impression_method.into(),
                    stage: case.stage,
                    due_on: date_text(case.due_on),
                    sent_on: date_text(case.sent_on),
                    at_lab_on: case.at_lab_on.map(date_text),
                    shipped_on: case.shipped_on.map(date_text),
                    received_on: case.received_on.map(date_text),
                    cost_cents: case.cost_cents,
                    invoice_number: case.invoice_number,
                    invoiced_on: case.invoiced_on.map(date_text),
                    fee_cents: case.fee_cents,
                    margin_cents: case.margin_cents,
                    visit_date: case.visit_date.map(date_text),
                    visit_date_withheld: case.visit_date_withheld,
                    seat_visits: case.seat_visits.into_iter().map(Into::into).collect(),
                    overdue: case.overdue,
                    allowed_actions: case.allowed_actions.into_iter().map(Into::into).collect(),
                })
                .collect(),
            outgoing_referrals: summary
                .outgoing_referrals
                .into_iter()
                .map(Into::into)
                .collect(),
            predeterminations: summary
                .predeterminations
                .into_iter()
                .map(|predetermination| SummaryPredeterminationPayload {
                    id: predetermination.id,
                    number: predetermination.number,
                    plan_name: predetermination.plan_name,
                    approved_cents: predetermination.approved_cents,
                    patient_portion_cents: predetermination.patient_portion_cents,
                    expires_on: date_text(predetermination.expires_on),
                    expired: predetermination.expired,
                    plan_item_ids: predetermination.plan_item_ids,
                    items: predetermination
                        .items
                        .into_iter()
                        .map(|item| SummaryPredeterminationItemPayload {
                            plan_item_id: item.plan_item_id,
                            approved_cents: item.approved_cents,
                            patient_portion_cents: item.patient_portion_cents,
                            coinsurance_pct: item.coinsurance_pct,
                            reduction_reason: item.reduction_reason,
                            reduced: item.reduced,
                        })
                        .collect(),
                })
                .collect(),
            predetermination_requests: summary
                .predetermination_requests
                .into_iter()
                .map(|request| SummaryPredeterminationRequestPayload {
                    id: request.id,
                    carrier: request.carrier,
                    plan_name: request.plan_name,
                    sent_on: date_text(request.sent_on),
                    submitted_cents: request.submitted_cents,
                    days_outstanding: request.days_outstanding,
                    plan_item_ids: request.plan_item_ids,
                    document_count: request.document_count,
                })
                .collect(),
            conditions: summary
                .conditions
                .into_iter()
                .map(|condition| SummaryConditionPayload {
                    name: condition.name,
                    recorded_on: date_text(condition.recorded_on),
                })
                .collect(),
            missing_forms_count: summary.missing_forms_count,
            perio_maintenance_status: summary.perio_maintenance_status.into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct EstimateLinePayload {
    pub plan_item_id: String,
    pub code: String,
    pub label: String,
    pub target: Option<String>,
    pub phase: i64,
    pub fee_cents: Option<i64>,
    pub allowed_cents: Option<i64>,
    pub writeoff_cents: Option<i64>,
    pub insurer_cents: Option<i64>,
    pub patient_cents: Option<i64>,
    pub basis: Option<BasisPayload>,
}

impl From<EstimateLine> for EstimateLinePayload {
    fn from(line: EstimateLine) -> Self {
        EstimateLinePayload {
            plan_item_id: line.plan_item_id,
            code: line.code,
            label: line.label,
            target: line.target,
            phase: line.phase,
            fee_cents: line.fee_cents,
            allowed_cents: line.allowed_cents,
            writeoff_cents: line.writeoff_cents,
            insurer_cents: line.insurer_cents,
            patient_cents: line.patient_cents,
            basis: line.basis.map(Into::into),
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct EstimateTotalsPayload {
    pub fee_cents: i64,
    pub writeoff_cents: Option<i64>,
    pub insurer_cents: Option<i64>,
    pub patient_cents: Option<i64>,
}

impl From<EstimateTotals> for EstimateTotalsPayload {
    fn from(totals: EstimateTotals) -> Self {
        EstimateTotalsPayload {
            fee_cents: totals.fee_cents,
            writeoff_cents: totals.writeoff_cents,
            insurer_cents: totals.insurer_cents,
            patient_cents: totals.patient_cents,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum AnnualMaxSourcePayload {
    Payer,
    EobCorrection,
    Practice,
}

impl From<AnnualMaxSource> for AnnualMaxSourcePayload {
    fn from(source: AnnualMaxSource) -> Self {
        match source {
            AnnualMaxSource::Payer => AnnualMaxSourcePayload::Payer,
            AnnualMaxSource::EobCorrection => AnnualMaxSourcePayload::EobCorrection,
            AnnualMaxSource::Practice => AnnualMaxSourcePayload::Practice,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum AccumulatorScopePayload {
    Patient,
    Family,
}

impl From<AccumulatorScopePayload> for AccumulatorScope {
    fn from(scope: AccumulatorScopePayload) -> Self {
        match scope {
            AccumulatorScopePayload::Patient => AccumulatorScope::Patient,
            AccumulatorScopePayload::Family => AccumulatorScope::Family,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct CorrectAccumulatorRequest {
    pub idempotency_key: String,
    pub scope: AccumulatorScopePayload,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub benefit_year_start: Option<String>,
    pub used_cents: i64,
    pub source: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct AccumulatorCorrectionPayload {
    pub adjustment_id: String,
    pub used_cents: i64,
    pub remaining_cents: i64,
    pub source: String,
}

impl From<AccumulatorCorrectionResult> for AccumulatorCorrectionPayload {
    fn from(result: AccumulatorCorrectionResult) -> Self {
        AccumulatorCorrectionPayload {
            adjustment_id: result.adjustment_id,
            used_cents: result.used_cents,
            remaining_cents: result.remaining_cents,
            source: result.source,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct EstimateCoveragePayload {
    pub coverage_id: String,
    pub ordinal: CoverageOrdinalPayload,
    pub carrier_name: String,
    pub plan_name: String,
    pub plan_kind: PlanKindPayload,
    pub monthly_capitation_cents: Option<i64>,
    pub member_id: Option<String>,
    pub in_network: bool,
    pub verified_on: Option<String>,
    pub verification_outcome: Option<VerificationOutcomePayload>,
    pub annual_max_source: Option<AnnualMaxSourcePayload>,
    pub annual_max_source_detail: Option<String>,
    pub annual_max_used_cents: Option<i64>,
    pub annual_max_remaining_cents: Option<i64>,
    pub family_annual_max_cents: Option<i64>,
    pub family_annual_max_used_cents: Option<i64>,
    pub family_annual_max_remaining_cents: Option<i64>,
}

impl From<EstimateCoverage> for EstimateCoveragePayload {
    fn from(coverage: EstimateCoverage) -> Self {
        EstimateCoveragePayload {
            coverage_id: coverage.coverage_id,
            ordinal: coverage.ordinal.into(),
            carrier_name: coverage.carrier_name,
            plan_name: coverage.plan_name,
            plan_kind: coverage.plan_kind.into(),
            monthly_capitation_cents: coverage.monthly_capitation_cents,
            member_id: coverage.member_id,
            in_network: coverage.in_network,
            verified_on: coverage.verified_on.map(date_text),
            verification_outcome: coverage.verification_outcome.map(Into::into),
            annual_max_source: coverage.annual_max_source.map(Into::into),
            annual_max_source_detail: coverage.annual_max_source_detail,
            annual_max_used_cents: coverage.annual_max_used_cents,
            annual_max_remaining_cents: coverage.annual_max_remaining_cents,
            family_annual_max_cents: coverage.family_annual_max_cents,
            family_annual_max_used_cents: coverage.family_annual_max_used_cents,
            family_annual_max_remaining_cents: coverage.family_annual_max_remaining_cents,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ChartEstimatePayload {
    pub chart_id: String,
    pub patient_id: String,
    pub calculated_at: String,
    pub coverages: Vec<EstimateCoveragePayload>,
    pub lines: Vec<EstimateLinePayload>,
    pub totals: EstimateTotalsPayload,
}

impl From<PatientEstimate> for ChartEstimatePayload {
    fn from(estimate: PatientEstimate) -> Self {
        ChartEstimatePayload {
            chart_id: estimate.chart_id,
            patient_id: estimate.patient_id,
            calculated_at: estimate.calculated_at,
            coverages: estimate.coverages.into_iter().map(Into::into).collect(),
            lines: estimate.lines.into_iter().map(Into::into).collect(),
            totals: estimate.totals.into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum HoursSubjectRequest {
    Office {},
    Provider { id: String },
    Operatory { id: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct HoursRangeRequest {
    pub starts: String,
    pub ends: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct HoursDayRequest {
    pub weekday: u8,
    pub ranges: Vec<HoursRangeRequest>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SetHoursRequest {
    pub idempotency_key: String,
    pub office_id: String,
    pub subject: HoursSubjectRequest,
    pub starts_on: String,
    pub weeks: Vec<Vec<HoursDayRequest>>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct UncoveredReservationPayload {
    pub role: ReservationRolePayload,
    pub resource_id: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct StrandedVisitPayload {
    pub appointment_id: String,
    pub starts_local: String,
    pub uncovered: Vec<UncoveredReservationPayload>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct HoursSetPayload {
    pub stranded: Vec<StrandedVisitPayload>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct CloseOfficeDayRequest {
    pub idempotency_key: String,
    pub on: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct OfficeClosedPayload {
    pub on: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct ShiftProviderDayRequest {
    pub idempotency_key: String,
    pub minutes: i64,
    #[serde(default)]
    pub until_local: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ShiftedDayPayload {
    pub shift_id: String,
    pub moved: Vec<String>,
}

impl From<ShiftedDay> for ShiftedDayPayload {
    fn from(shifted: ShiftedDay) -> Self {
        ShiftedDayPayload {
            shift_id: shifted.shift_id,
            moved: shifted.moved,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ClosureVisitPayload {
    pub appointment_id: String,
    pub patient_id: String,
    pub patient_name: String,
    pub starts_local: String,
    pub ends_local: String,
    pub appointment_type: Option<String>,
}

impl From<BookedVisit> for ClosureVisitPayload {
    fn from(visit: BookedVisit) -> Self {
        ClosureVisitPayload {
            appointment_id: visit.appointment_id,
            patient_id: visit.patient_id,
            patient_name: visit.patient_name,
            starts_local: local_datetime_text(visit.starts_local),
            ends_local: local_datetime_text(visit.ends_local),
            appointment_type: visit.appointment_type,
        }
    }
}

impl From<StrandedVisit> for StrandedVisitPayload {
    fn from(visit: StrandedVisit) -> Self {
        StrandedVisitPayload {
            appointment_id: visit.appointment_id,
            starts_local: local_datetime_text(visit.starts_local),
            uncovered: visit
                .uncovered
                .into_iter()
                .map(|reservation| UncoveredReservationPayload {
                    role: reservation.role.into(),
                    resource_id: reservation.resource_id,
                })
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ReportColumnKindPayload {
    Text,
    Date,
    Money,
    Count,
    Percent,
}

impl From<ColumnKind> for ReportColumnKindPayload {
    fn from(kind: ColumnKind) -> Self {
        match kind {
            ColumnKind::Text => ReportColumnKindPayload::Text,
            ColumnKind::Date => ReportColumnKindPayload::Date,
            ColumnKind::Money => ReportColumnKindPayload::Money,
            ColumnKind::Count => ReportColumnKindPayload::Count,
            ColumnKind::Percent => ReportColumnKindPayload::Percent,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ReportColumnPayload {
    pub key: String,
    pub label: String,
    pub kind: ReportColumnKindPayload,
    pub basis: Option<String>,
    pub phi: bool,
}

impl From<Column> for ReportColumnPayload {
    fn from(column: Column) -> Self {
        ReportColumnPayload {
            key: column.key,
            label: column.label,
            kind: column.kind.into(),
            basis: column.basis,
            phi: column.phi,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(untagged)]
pub enum ReportCellPayload {
    Text(String),
    Number(i64),
}

fn cell_payload(cell: Cell) -> Option<ReportCellPayload> {
    match cell {
        Cell::Empty => None,
        Cell::Text(text) => Some(ReportCellPayload::Text(text)),
        Cell::Number(number) => Some(ReportCellPayload::Number(number)),
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ReportRowPayload {
    pub key: String,
    pub cells: Vec<Option<ReportCellPayload>>,
    pub drill: Option<String>,
    pub patient_id: Option<String>,
}

impl From<Row> for ReportRowPayload {
    fn from(row: Row) -> Self {
        ReportRowPayload {
            key: row.key,
            cells: row.cells.into_iter().map(cell_payload).collect(),
            drill: row.drill,
            patient_id: row.patient_id,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ReportPeriodPayload {
    pub from: String,
    pub to: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ReportFilterPayload {
    pub name: String,
    pub value: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ReportDefinitionPayload {
    pub term: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ReportPayload {
    pub name: String,
    pub title: String,
    pub generated_at: String,
    pub period: Option<ReportPeriodPayload>,
    pub office_id: Option<String>,
    pub filters: Vec<ReportFilterPayload>,
    pub columns: Vec<ReportColumnPayload>,
    pub rows: Vec<ReportRowPayload>,
    pub totals: Option<Vec<Option<ReportCellPayload>>>,
    pub totals_drill: Option<String>,
    pub definitions: Vec<ReportDefinitionPayload>,
    pub drilled: bool,
}

impl From<Report> for ReportPayload {
    fn from(report: Report) -> Self {
        ReportPayload {
            name: report.name,
            title: report.title,
            generated_at: instant_text(report.generated_at),
            period: report.period.map(|period| ReportPeriodPayload {
                from: date_text(period.from),
                to: date_text(period.to),
                label: period.label,
            }),
            office_id: report.office_id,
            filters: report
                .filters
                .into_iter()
                .map(|filter| ReportFilterPayload {
                    name: filter.name,
                    value: filter.value,
                    label: filter.label,
                })
                .collect(),
            columns: report.columns.into_iter().map(Into::into).collect(),
            rows: report.rows.into_iter().map(Into::into).collect(),
            totals: report
                .totals
                .map(|cells| cells.into_iter().map(cell_payload).collect()),
            totals_drill: report.totals_drill,
            definitions: report
                .definitions
                .into_iter()
                .map(|definition| ReportDefinitionPayload {
                    term: definition.term,
                    text: definition.text,
                })
                .collect(),
            drilled: report.drilled,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ReportIndexEntryPayload {
    pub name: String,
    pub key: String,
    pub title: String,
    pub group: String,
    pub default_period: Option<String>,
    pub filters: Vec<String>,
    pub required_filters: Vec<String>,
    pub group_by: Vec<ReportGroupByOptionPayload>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ReportGroupByOptionPayload {
    pub value: String,
    pub label: String,
}

impl From<&ReportDef> for ReportIndexEntryPayload {
    fn from(def: &ReportDef) -> Self {
        ReportIndexEntryPayload {
            name: def.name.to_string(),
            key: def.key.to_string(),
            title: def.title.to_string(),
            group: def.group.name().to_string(),
            default_period: def.default_period.name().map(str::to_string),
            filters: def
                .filters
                .iter()
                .map(|filter| filter.name().to_string())
                .collect(),
            required_filters: def
                .required_filters
                .iter()
                .map(|filter| filter.name().to_string())
                .collect(),
            group_by: def
                .group_by
                .iter()
                .map(|option| ReportGroupByOptionPayload {
                    value: option.value.to_string(),
                    label: option.label.to_string(),
                })
                .collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct FeeScheduleSummaryPayload {
    pub id: String,
    pub name: String,
}

impl From<FeeScheduleSummary> for FeeScheduleSummaryPayload {
    fn from(schedule: FeeScheduleSummary) -> Self {
        FeeScheduleSummaryPayload {
            id: schedule.id,
            name: schedule.name,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ProcedureCodeSummaryPayload {
    pub id: String,
    pub code: String,
    pub label: String,
}

impl From<ProcedureCodeSummary> for ProcedureCodeSummaryPayload {
    fn from(code: ProcedureCodeSummary) -> Self {
        ProcedureCodeSummaryPayload {
            id: code.id,
            code: code.code,
            label: code.label,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SetFeeRequest {
    pub idempotency_key: String,
    pub procedure_code_id: String,
    pub effective_from: String,
    pub amount_cents: i64,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub office_id: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub provider_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct FeeSetPayload {
    pub fee_schedule_id: String,
    pub procedure_code_id: String,
    pub effective_from: String,
    pub amount_cents: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct NetworkProviderPayload {
    pub id: String,
    pub name: String,
    pub role: Option<String>,
}

impl From<NetworkProvider> for NetworkProviderPayload {
    fn from(provider: NetworkProvider) -> Self {
        NetworkProviderPayload {
            id: provider.id,
            name: provider.name,
            role: provider.role,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct NetworkPlanPayload {
    pub insurance_plan_id: String,
    pub carrier_name: String,
    pub plan_name: String,
    pub has_allowed_schedule: bool,
}

impl From<NetworkPlan> for NetworkPlanPayload {
    fn from(plan: NetworkPlan) -> Self {
        NetworkPlanPayload {
            insurance_plan_id: plan.insurance_plan_id,
            carrier_name: plan.carrier_name,
            plan_name: plan.plan_name,
            has_allowed_schedule: plan.has_allowed_schedule,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ProviderPlanNetworkStatusPayload {
    pub provider_id: String,
    pub insurance_plan_id: String,
    pub in_network: bool,
}

impl From<ProviderPlanNetworkStatus> for ProviderPlanNetworkStatusPayload {
    fn from(status: ProviderPlanNetworkStatus) -> Self {
        ProviderPlanNetworkStatusPayload {
            provider_id: status.provider_id,
            insurance_plan_id: status.insurance_plan_id,
            in_network: status.in_network,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ProviderPlanNetworksPayload {
    pub providers: Vec<NetworkProviderPayload>,
    pub plans: Vec<NetworkPlanPayload>,
    pub statuses: Vec<ProviderPlanNetworkStatusPayload>,
}

impl From<ProviderPlanNetworks> for ProviderPlanNetworksPayload {
    fn from(networks: ProviderPlanNetworks) -> Self {
        ProviderPlanNetworksPayload {
            providers: networks.providers.into_iter().map(Into::into).collect(),
            plans: networks.plans.into_iter().map(Into::into).collect(),
            statuses: networks.statuses.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SetProviderPlanNetworkRequest {
    pub idempotency_key: String,
    pub provider_id: String,
    pub insurance_plan_id: String,
    pub in_network: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct OfficeBillingConfigPayload {
    pub office_id: String,
    pub office_name: String,
    pub billing_npi: Option<String>,
    pub tax_id: Option<String>,
    pub default_fee_schedule_id: Option<String>,
    pub require_inter_office_travel_minutes: Option<i64>,
}

impl From<OfficeBillingSummary> for OfficeBillingConfigPayload {
    fn from(summary: OfficeBillingSummary) -> Self {
        Self {
            office_id: summary.office_id,
            office_name: summary.office_name,
            billing_npi: summary.billing_npi,
            tax_id: summary.tax_id,
            default_fee_schedule_id: summary.default_fee_schedule_id,
            require_inter_office_travel_minutes: summary.require_inter_office_travel_minutes,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SetOfficeBillingConfigRequest {
    pub idempotency_key: String,
    #[serde(default)]
    pub billing_npi: Option<String>,
    #[serde(default)]
    pub tax_id: Option<String>,
    #[serde(default)]
    pub default_fee_schedule_id: Option<String>,
    #[serde(default)]
    pub require_inter_office_travel_minutes: Option<i64>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct PlanOfficeFeeSchedulePayload {
    pub insurance_plan_id: String,
    pub office_id: String,
    pub allowed_fee_schedule_id: String,
}

impl From<PlanOfficeFeeSchedule> for PlanOfficeFeeSchedulePayload {
    fn from(row: PlanOfficeFeeSchedule) -> Self {
        Self {
            insurance_plan_id: row.insurance_plan_id,
            office_id: row.office_id,
            allowed_fee_schedule_id: row.allowed_fee_schedule_id,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SetPlanOfficeFeeScheduleRequest {
    pub idempotency_key: String,
    pub insurance_plan_id: String,
    pub office_id: String,
    #[serde(default)]
    pub allowed_fee_schedule_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum FormTypePayload {
    HipaaAcknowledgment,
    FinancialPolicy,
    TreatmentConsent,
}

impl From<FormType> for FormTypePayload {
    fn from(kind: FormType) -> Self {
        match kind {
            FormType::HipaaAcknowledgment => Self::HipaaAcknowledgment,
            FormType::FinancialPolicy => Self::FinancialPolicy,
            FormType::TreatmentConsent => Self::TreatmentConsent,
        }
    }
}

impl From<FormTypePayload> for FormType {
    fn from(kind: FormTypePayload) -> Self {
        match kind {
            FormTypePayload::HipaaAcknowledgment => Self::HipaaAcknowledgment,
            FormTypePayload::FinancialPolicy => Self::FinancialPolicy,
            FormTypePayload::TreatmentConsent => Self::TreatmentConsent,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum HipaaRefusalReasonPayload {
    PatientRefused,
    Emergency,
    CommunicationBarrier,
    Other,
}

impl From<HipaaRefusalReason> for HipaaRefusalReasonPayload {
    fn from(reason: HipaaRefusalReason) -> Self {
        match reason {
            HipaaRefusalReason::PatientRefused => Self::PatientRefused,
            HipaaRefusalReason::Emergency => Self::Emergency,
            HipaaRefusalReason::CommunicationBarrier => Self::CommunicationBarrier,
            HipaaRefusalReason::Other => Self::Other,
        }
    }
}

impl From<HipaaRefusalReasonPayload> for HipaaRefusalReason {
    fn from(reason: HipaaRefusalReasonPayload) -> Self {
        match reason {
            HipaaRefusalReasonPayload::PatientRefused => Self::PatientRefused,
            HipaaRefusalReasonPayload::Emergency => Self::Emergency,
            HipaaRefusalReasonPayload::CommunicationBarrier => Self::CommunicationBarrier,
            HipaaRefusalReasonPayload::Other => Self::Other,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum FormStatusPayload {
    OnFile {
        form_type: FormTypePayload,
        form_signature_id: String,
        document_id: String,
        signed_on: String,
        signer_name: String,
        signer_person_id: Option<String>,
        filed_at: String,
        filed_by: String,
        filed_from: String,
    },
    Declined {
        form_type: FormTypePayload,
        form_signature_id: String,
        refusal_reason: HipaaRefusalReasonPayload,
        refusal_note: Option<String>,
        signed_on: String,
        filed_at: String,
        filed_by: String,
        filed_from: String,
    },
    Missing {
        form_type: FormTypePayload,
    },
}

impl From<FormSummary> for FormStatusPayload {
    fn from(summary: FormSummary) -> Self {
        let form_type = summary.form_type.into();
        match summary.status {
            FormStatus::OnFile {
                form_signature_id,
                document_id,
                signed_on,
                signer_name,
                signer_person_id,
                filed_at,
                filed_by,
                filed_from,
            } => Self::OnFile {
                form_type,
                form_signature_id,
                document_id,
                signed_on: date_text(signed_on),
                signer_name,
                signer_person_id,
                filed_at: instant_text(filed_at),
                filed_by,
                filed_from,
            },
            FormStatus::Declined {
                form_signature_id,
                refusal_reason,
                refusal_note,
                signed_on,
                filed_at,
                filed_by,
                filed_from,
            } => Self::Declined {
                form_type,
                form_signature_id,
                refusal_reason: refusal_reason.into(),
                refusal_note,
                signed_on: date_text(signed_on),
                filed_at: instant_text(filed_at),
                filed_by,
                filed_from,
            },
            FormStatus::Missing => Self::Missing { form_type },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct PatientFormsPayload {
    pub forms: Vec<FormStatusPayload>,
    pub missing_count: u8,
}

impl From<PatientForms> for PatientFormsPayload {
    fn from(forms: PatientForms) -> Self {
        PatientFormsPayload {
            forms: forms.forms.into_iter().map(Into::into).collect(),
            missing_count: forms.missing_count,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct FileSignedFormRequest {
    pub idempotency_key: String,
    pub relative_path: String,
    pub form_type: FormTypePayload,
    pub signer_name: String,
    #[serde(default)]
    pub signer_person_id: Option<String>,
    pub signed_on: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct FiledFormPayload {
    pub form_signature_id: String,
    pub document_id: String,
}

impl From<FiledForm> for FiledFormPayload {
    fn from(filed: FiledForm) -> Self {
        FiledFormPayload {
            form_signature_id: filed.form_signature_id,
            document_id: filed.document_id,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct RecordHipaaRefusalRequest {
    pub idempotency_key: String,
    pub reason: HipaaRefusalReasonPayload,
    #[serde(default)]
    pub note: Option<String>,
    pub signed_on: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct RecordedHipaaRefusalPayload {
    pub form_signature_id: String,
}

impl From<RecordedRefusal> for RecordedHipaaRefusalPayload {
    fn from(recorded: RecordedRefusal) -> Self {
        RecordedHipaaRefusalPayload {
            form_signature_id: recorded.form_signature_id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct OutboundMessagingStatusPayload {
    pub paused: bool,
    pub reason: Option<String>,
    pub paused_at: Option<String>,
    pub paused_by: Option<String>,
    #[ts(type = "number")]
    pub dedup_window_minutes: i64,
    #[ts(type = "number")]
    pub pending_count: i64,
}

impl From<prakari::messaging::OutboundMessagingStatus> for OutboundMessagingStatusPayload {
    fn from(status: prakari::messaging::OutboundMessagingStatus) -> Self {
        OutboundMessagingStatusPayload {
            paused: status.paused,
            reason: status.reason,
            paused_at: status
                .paused_at
                .map(|instant| instant.format("%Y-%m-%dT%H:%M:%SZ").to_string()),
            paused_by: status.paused_by,
            dedup_window_minutes: status.dedup_window_minutes,
            pending_count: status.pending_count,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SetOutboundMessagingPauseRequest {
    pub idempotency_key: String,
    pub paused: bool,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    #[ts(type = "number | null")]
    pub dedup_window_minutes: Option<i64>,
}
