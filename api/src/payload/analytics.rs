use prakari::analytics::{
    HuddleProviderSummary, HuddleVisitHighlight, HuddleYesterdaySummary, KpiComparison,
    MorningHuddle, PracticeScorecard, PracticeScorecardTrends, ScorecardMonthPoint,
};
use prakari::dates::{date_text, local_datetime_text};
use serde::Serialize;
use ts_rs::TS;

use super::{AnalyticsGoalsPayload, ReportPeriodPayload};

#[derive(Debug, Clone, Serialize, TS)]
pub struct HuddleYesterdayPayload {
    pub date: String,
    #[ts(type = "number")]
    pub completed_count: i64,
    #[ts(type = "number")]
    pub cancelled_count: i64,
    #[ts(type = "number")]
    pub no_show_count: i64,
    #[ts(type = "number")]
    pub completed_production_cents: i64,
}

impl From<HuddleYesterdaySummary> for HuddleYesterdayPayload {
    fn from(value: HuddleYesterdaySummary) -> Self {
        Self {
            date: date_text(value.date),
            completed_count: value.completed_count,
            cancelled_count: value.cancelled_count,
            no_show_count: value.no_show_count,
            completed_production_cents: value.completed_production_cents,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct HuddleProviderSummaryPayload {
    pub provider_id: String,
    pub provider_name: String,
    #[ts(type = "number")]
    pub appointment_count: i64,
    #[ts(type = "number")]
    pub booked_minutes: i64,
}

impl From<HuddleProviderSummary> for HuddleProviderSummaryPayload {
    fn from(value: HuddleProviderSummary) -> Self {
        Self {
            provider_id: value.provider_id,
            provider_name: value.provider_name,
            appointment_count: value.appointment_count,
            booked_minutes: value.booked_minutes,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct HuddleVisitHighlightPayload {
    pub appointment_id: String,
    pub patient_id: String,
    pub patient_name: String,
    pub starts_local: String,
    pub status: String,
    pub confirmation: String,
    #[ts(type = "number | null")]
    pub balance_cents: Option<i64>,
    pub missing_forms_count: Option<u8>,
    #[ts(type = "number | null")]
    pub effective_misses: Option<i64>,
    pub flags: Vec<String>,
}

impl From<HuddleVisitHighlight> for HuddleVisitHighlightPayload {
    fn from(value: HuddleVisitHighlight) -> Self {
        Self {
            appointment_id: value.appointment_id,
            patient_id: value.patient_id,
            patient_name: value.patient_name,
            starts_local: local_datetime_text(value.starts_local),
            status: value.status,
            confirmation: value.confirmation,
            balance_cents: value.balance_cents,
            missing_forms_count: value.missing_forms_count,
            effective_misses: value.effective_misses,
            flags: value.flags,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct MorningHuddlePayload {
    pub office_id: String,
    pub office_name: String,
    pub timezone: String,
    pub date: String,
    #[ts(type = "number")]
    pub scheduled_count: i64,
    #[ts(type = "number")]
    pub confirmed_count: i64,
    #[ts(type = "number")]
    pub unconfirmed_count: i64,
    #[ts(type = "number")]
    pub asap_count: i64,
    #[ts(type = "number")]
    pub medical_alert_count: i64,
    #[ts(type = "number")]
    pub verify_coverage_count: i64,
    #[ts(type = "number")]
    pub missing_forms_count: i64,
    #[ts(type = "number")]
    pub lab_ready_count: i64,
    #[ts(type = "number")]
    pub lab_overdue_count: i64,
    #[ts(type = "number")]
    pub low_reliability_count: i64,
    #[ts(type = "number")]
    pub total_patient_balance_cents: i64,
    #[ts(type = "number | null")]
    pub scheduled_production_cents: Option<i64>,
    #[ts(type = "number | null")]
    pub daily_production_goal_cents: Option<i64>,
    #[ts(type = "number")]
    pub cancelled_production_cents: i64,
    #[ts(type = "number")]
    pub booked_minutes: i64,
    #[ts(type = "number")]
    pub available_minutes: i64,
    #[ts(type = "number")]
    pub open_minutes: i64,
    #[ts(type = "number")]
    pub utilization_pct_bp: i64,
    pub yesterday: HuddleYesterdayPayload,
    pub provider_summaries: Vec<HuddleProviderSummaryPayload>,
    pub highlights: Vec<HuddleVisitHighlightPayload>,
}

impl From<MorningHuddle> for MorningHuddlePayload {
    fn from(value: MorningHuddle) -> Self {
        Self {
            office_id: value.office_id,
            office_name: value.office_name,
            timezone: value.timezone,
            date: date_text(value.date),
            scheduled_count: value.scheduled_count,
            confirmed_count: value.confirmed_count,
            unconfirmed_count: value.unconfirmed_count,
            asap_count: value.asap_count,
            medical_alert_count: value.medical_alert_count,
            verify_coverage_count: value.verify_coverage_count,
            missing_forms_count: value.missing_forms_count,
            lab_ready_count: value.lab_ready_count,
            lab_overdue_count: value.lab_overdue_count,
            low_reliability_count: value.low_reliability_count,
            total_patient_balance_cents: value.total_patient_balance_cents,
            scheduled_production_cents: value.scheduled_production_cents,
            daily_production_goal_cents: value.daily_production_goal_cents,
            cancelled_production_cents: value.cancelled_production_cents,
            booked_minutes: value.booked_minutes,
            available_minutes: value.available_minutes,
            open_minutes: value.open_minutes,
            utilization_pct_bp: value.utilization_pct_bp,
            yesterday: value.yesterday.into(),
            provider_summaries: value
                .provider_summaries
                .into_iter()
                .map(Into::into)
                .collect(),
            highlights: value.highlights.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, TS)]
pub struct KpiComparisonPayload {
    #[ts(type = "number | null")]
    pub current: Option<i64>,
    #[ts(type = "number | null")]
    pub prior: Option<i64>,
    #[ts(type = "number | null")]
    pub delta: Option<i64>,
    #[ts(type = "number | null")]
    pub target: Option<i64>,
}

impl From<KpiComparison> for KpiComparisonPayload {
    fn from(value: KpiComparison) -> Self {
        Self {
            current: value.current,
            prior: value.prior,
            delta: value.delta,
            target: value.target,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct PracticeScorecardPayload {
    pub period: ReportPeriodPayload,
    pub prior_period: ReportPeriodPayload,
    pub office_id: Option<String>,
    pub includes_financial: bool,
    pub goals: AnalyticsGoalsPayload,
    pub gross_production_cents: KpiComparisonPayload,
    pub net_production_cents: KpiComparisonPayload,
    pub net_collections_cents: KpiComparisonPayload,
    pub collection_rate_bp: KpiComparisonPayload,
    pub case_acceptance_rate_bp: KpiComparisonPayload,
    pub case_acceptance_presented_cents: KpiComparisonPayload,
    pub case_acceptance_accepted_cents: KpiComparisonPayload,
    pub hygiene_reappointment_bp: KpiComparisonPayload,
    pub hygiene_production_share_bp: KpiComparisonPayload,
    pub schedule_utilization_bp: KpiComparisonPayload,
    pub completed_utilization_bp: KpiComparisonPayload,
    pub no_show_rate_bp: KpiComparisonPayload,
    pub new_patients_count: KpiComparisonPayload,
    pub active_patient_retention_bp: KpiComparisonPayload,
    pub active_patients_count: KpiComparisonPayload,
    #[ts(type = "number | null")]
    pub ar_total_cents: Option<i64>,
    #[ts(type = "number | null")]
    pub ar_over_90_cents: Option<i64>,
    #[ts(type = "number | null")]
    pub ar_over_90_pct_bp: Option<i64>,
}

impl From<PracticeScorecard> for PracticeScorecardPayload {
    fn from(value: PracticeScorecard) -> Self {
        Self {
            period: ReportPeriodPayload {
                from: date_text(value.period.from),
                to: date_text(value.period.to),
                label: value.period.label,
            },
            prior_period: ReportPeriodPayload {
                from: date_text(value.prior_period.from),
                to: date_text(value.prior_period.to),
                label: value.prior_period.label,
            },
            office_id: value.office_id,
            includes_financial: value.includes_financial,
            goals: value.goals.into(),
            gross_production_cents: value.gross_production_cents.into(),
            net_production_cents: value.net_production_cents.into(),
            net_collections_cents: value.net_collections_cents.into(),
            collection_rate_bp: value.collection_rate_bp.into(),
            case_acceptance_rate_bp: value.case_acceptance_rate_bp.into(),
            case_acceptance_presented_cents: value.case_acceptance_presented_cents.into(),
            case_acceptance_accepted_cents: value.case_acceptance_accepted_cents.into(),
            hygiene_reappointment_bp: value.hygiene_reappointment_bp.into(),
            hygiene_production_share_bp: value.hygiene_production_share_bp.into(),
            schedule_utilization_bp: value.schedule_utilization_bp.into(),
            completed_utilization_bp: value.completed_utilization_bp.into(),
            no_show_rate_bp: value.no_show_rate_bp.into(),
            new_patients_count: value.new_patients_count.into(),
            active_patient_retention_bp: value.active_patient_retention_bp.into(),
            active_patients_count: value.active_patients_count.into(),
            ar_total_cents: value.ar_total_cents,
            ar_over_90_cents: value.ar_over_90_cents,
            ar_over_90_pct_bp: value.ar_over_90_pct_bp,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ScorecardMonthPointPayload {
    pub month: String,
    pub label: String,
    pub from: String,
    pub to: String,
    #[ts(type = "number | null")]
    pub gross_production_cents: Option<i64>,
    #[ts(type = "number | null")]
    pub net_production_cents: Option<i64>,
    #[ts(type = "number | null")]
    pub net_collections_cents: Option<i64>,
    #[ts(type = "number | null")]
    pub collection_rate_bp: Option<i64>,
    #[ts(type = "number | null")]
    pub case_acceptance_rate_bp: Option<i64>,
    #[ts(type = "number | null")]
    pub case_acceptance_presented_cents: Option<i64>,
    #[ts(type = "number | null")]
    pub case_acceptance_accepted_cents: Option<i64>,
    #[ts(type = "number | null")]
    pub hygiene_reappointment_bp: Option<i64>,
    #[ts(type = "number | null")]
    pub hygiene_production_share_bp: Option<i64>,
    #[ts(type = "number | null")]
    pub schedule_utilization_bp: Option<i64>,
    #[ts(type = "number | null")]
    pub completed_utilization_bp: Option<i64>,
    #[ts(type = "number | null")]
    pub no_show_rate_bp: Option<i64>,
    #[ts(type = "number | null")]
    pub new_patients_count: Option<i64>,
}

impl From<ScorecardMonthPoint> for ScorecardMonthPointPayload {
    fn from(value: ScorecardMonthPoint) -> Self {
        Self {
            month: value.month,
            label: value.label,
            from: date_text(value.from),
            to: date_text(value.to),
            gross_production_cents: value.gross_production_cents,
            net_production_cents: value.net_production_cents,
            net_collections_cents: value.net_collections_cents,
            collection_rate_bp: value.collection_rate_bp,
            case_acceptance_rate_bp: value.case_acceptance_rate_bp,
            case_acceptance_presented_cents: value.case_acceptance_presented_cents,
            case_acceptance_accepted_cents: value.case_acceptance_accepted_cents,
            hygiene_reappointment_bp: value.hygiene_reappointment_bp,
            hygiene_production_share_bp: value.hygiene_production_share_bp,
            schedule_utilization_bp: value.schedule_utilization_bp,
            completed_utilization_bp: value.completed_utilization_bp,
            no_show_rate_bp: value.no_show_rate_bp,
            new_patients_count: value.new_patients_count,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct PracticeScorecardTrendsPayload {
    pub scorecard: PracticeScorecardPayload,
    pub months: Vec<ScorecardMonthPointPayload>,
}

impl From<PracticeScorecardTrends> for PracticeScorecardTrendsPayload {
    fn from(value: PracticeScorecardTrends) -> Self {
        Self {
            scorecard: value.scorecard.into(),
            months: value.months.into_iter().map(Into::into).collect(),
        }
    }
}
