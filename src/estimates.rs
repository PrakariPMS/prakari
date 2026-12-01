use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};

use crate::benefit_year::{self, AnnualMaxSource};
use crate::chart_summary::{self, Subject, SummaryPlanItem};
use crate::clinical::{ClinicalError, Reference};
use crate::commands::{self, CommandError, PatientSight, ReadTarget, Reader};
use crate::coverage::{self, Basis, Coinsurance, Limit, Terms};
use crate::dates::{self, SqlDate};
use crate::db::Db;
use crate::fee_catalog::{NO_PROVIDER, provider_is_in_network};
use crate::permissions::{Access, Permission};
use crate::plans;
use crate::registration::{CoverageOrdinal, PlanKind};
use crate::verifications::{self, VerificationOutcome};

const PATIENT_ESTIMATE: &str = "patient_estimate";
const VIEW_CHART: Access = Access {
    permission: Permission::ChartView,
    office_id: None,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EstimateLine {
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
    pub basis: Option<Basis>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EstimateTotals {
    pub fee_cents: i64,
    pub writeoff_cents: Option<i64>,
    pub insurer_cents: Option<i64>,
    pub patient_cents: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EstimateCoverage {
    pub coverage_id: String,
    pub ordinal: CoverageOrdinal,
    pub carrier_name: String,
    pub plan_name: String,
    pub plan_kind: PlanKind,
    pub monthly_capitation_cents: Option<i64>,
    pub member_id: Option<String>,
    pub in_network: bool,
    pub verified_on: Option<NaiveDate>,
    pub verification_outcome: Option<VerificationOutcome>,
    pub annual_max_source: Option<AnnualMaxSource>,
    pub annual_max_source_detail: Option<String>,
    pub annual_max_used_cents: Option<i64>,
    pub annual_max_remaining_cents: Option<i64>,
    pub family_annual_max_cents: Option<i64>,
    pub family_annual_max_used_cents: Option<i64>,
    pub family_annual_max_remaining_cents: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatientEstimate {
    pub chart_id: String,
    pub patient_id: String,
    pub calculated_at: String,
    pub coverages: Vec<EstimateCoverage>,
    pub lines: Vec<EstimateLine>,
    pub totals: EstimateTotals,
}

pub fn patient_estimate(
    db: &Db,
    reader: &Reader,
    chart_id: &str,
) -> Result<PatientEstimate, CommandError> {
    patient_estimate_for_provider(db, reader, chart_id, None)
}

pub fn patient_estimate_for_provider(
    db: &Db,
    reader: &Reader,
    chart_id: &str,
    provider_id: Option<&str>,
) -> Result<PatientEstimate, CommandError> {
    commands::read(
        db,
        reader,
        PATIENT_ESTIMATE,
        VIEW_CHART,
        ReadTarget::Chart(chart_id),
        |db| read_estimate(db, reader.user_id, chart_id, provider_id),
    )
}

fn require_provider_exists(db: &Db, provider_id: &str) -> Result<(), CommandError> {
    let found: Option<i64> = db
        .conn()
        .query_row(
            "SELECT 1 FROM provider WHERE id = ?1",
            [provider_id],
            |row| row.get(0),
        )
        .optional()?;
    if found.is_none() {
        return Err(ClinicalError::UnknownReference(Reference::Provider).into());
    }
    Ok(())
}

fn read_estimate(
    db: &Db,
    reader_id: &str,
    chart_id: &str,
    provider_id: Option<&str>,
) -> Result<PatientEstimate, CommandError> {
    let subject = chart_summary::subject_of(db, chart_id)?;
    if let Some(provider_id) = provider_id {
        require_provider_exists(db, provider_id)?;
    }
    let resolved_provider = match provider_id {
        Some(id) => Some(id.to_string()),
        None => coverage::estimate_provider_id(db, chart_id, subject.today)?,
    };
    let effective_provider = resolved_provider.as_deref().unwrap_or(NO_PROVIDER);
    let sees_patient =
        PatientSight::of(db, reader_id, &subject.patient_id)?.holds(db, Permission::PatientView)?;
    let lines = open_lines(chart_summary::current_plan_for_provider(
        db,
        chart_id,
        &subject,
        sees_patient,
        &[],
        Some(effective_provider),
    )?);
    let coverages = if sees_patient {
        coverages_in_force(db, chart_id, &subject, effective_provider)?
    } else {
        Vec::new()
    };
    Ok(PatientEstimate {
        chart_id: chart_id.to_string(),
        patient_id: subject.patient_id,
        calculated_at: dates::instant_text(db.now_utc()),
        coverages,
        totals: totals_of(&lines),
        lines,
    })
}

fn open_lines(plan: Option<chart_summary::SummaryPlan>) -> Vec<EstimateLine> {
    plan.into_iter()
        .flat_map(|plan| plan.items)
        .filter(open_item)
        .map(|item| line_of(&item))
        .collect()
}

fn open_item(item: &SummaryPlanItem) -> bool {
    item.counted
        && plans::is_open_plan_item(item.completed_on.is_some(), &item.status, item.referred)
}

fn line_of(item: &SummaryPlanItem) -> EstimateLine {
    EstimateLine {
        plan_item_id: item.plan_item_id.clone(),
        code: item.code.clone(),
        label: item.label.clone(),
        target: item.target.clone(),
        phase: item.phase,
        fee_cents: item.fee_cents,
        allowed_cents: item.estimate.and(item.allowed_cents),
        writeoff_cents: item.estimate.map(|amounts| amounts.writeoff_cents),
        insurer_cents: item.estimate.map(|amounts| amounts.insurer_cents),
        patient_cents: item.estimate.map(|amounts| amounts.patient_cents),
        basis: item.estimate_basis.clone(),
    }
}

fn totals_of(lines: &[EstimateLine]) -> EstimateTotals {
    let fee_cents = lines.iter().filter_map(|line| line.fee_cents).sum();
    match payer_totals(lines) {
        Some((writeoff_cents, insurer_cents, patient_cents)) => EstimateTotals {
            fee_cents,
            writeoff_cents: Some(writeoff_cents),
            insurer_cents: Some(insurer_cents),
            patient_cents: Some(patient_cents),
        },
        None => EstimateTotals {
            fee_cents,
            writeoff_cents: None,
            insurer_cents: None,
            patient_cents: None,
        },
    }
}

fn payer_totals(lines: &[EstimateLine]) -> Option<(i64, i64, i64)> {
    let mut writeoff_cents = 0;
    let mut insurer_cents = 0;
    let mut patient_cents = 0;
    for line in lines {
        let (Some(writeoff), Some(insurer), Some(patient)) =
            (line.writeoff_cents, line.insurer_cents, line.patient_cents)
        else {
            return None;
        };
        writeoff_cents += writeoff;
        insurer_cents += insurer;
        patient_cents += patient;
    }
    Some((writeoff_cents, insurer_cents, patient_cents))
}

struct CoverageRow {
    coverage_id: String,
    ordinal: String,
    carrier_name: String,
    plan_name: String,
    plan_kind: String,
    monthly_capitation_cents: Option<i64>,
    member_id: Option<String>,
    plan_id: String,
    allowed_fee_schedule_id: Option<String>,
    deductible_kind: String,
    deductible_cents: Option<i64>,
    coinsurance_kind: String,
    coinsurance_percent: Option<i64>,
    annual_max_kind: String,
    annual_max_cents: Option<i64>,
    family_annual_max_cents: Option<i64>,
    benefit_year_start_month: u32,
}

fn parse_limit(kind: &str, cents: Option<i64>) -> Limit {
    match (kind, cents) {
        ("amount", Some(value)) => Limit::Amount(value),
        ("unlimited", _) => Limit::Unlimited,
        _ => Limit::Unknown,
    }
}

fn parse_coinsurance(kind: &str, percent: Option<i64>) -> Coinsurance {
    match (kind, percent) {
        ("percent", Some(value)) => Coinsurance::Percent(value),
        _ => Coinsurance::Unknown,
    }
}

fn coverages_in_force(
    db: &Db,
    chart_id: &str,
    subject: &Subject,
    provider_id: &str,
) -> Result<Vec<EstimateCoverage>, CommandError> {
    let mut statement = db.conn().prepare(
        "SELECT coverage.id, coverage.ordinal, carrier.name, insurance_plan.name, \
                coverage.member_id, insurance_plan.id, insurance_plan.allowed_fee_schedule_id, \
                insurance_plan.deductible_kind, insurance_plan.deductible_cents, \
                insurance_plan.coinsurance_kind, insurance_plan.coinsurance_percent, \
                insurance_plan.annual_max_kind, insurance_plan.annual_max_cents, \
                insurance_plan.family_annual_max_cents, insurance_plan.benefit_year_start_month, \
                insurance_plan.plan_kind, insurance_plan.monthly_capitation_cents \
         FROM coverage \
         JOIN insurance_plan ON insurance_plan.id = coverage.insurance_plan_id \
         JOIN carrier ON carrier.id = insurance_plan.carrier_id \
         WHERE coverage.chart_id = ?1 \
           AND coverage.effective_from <= ?2 \
           AND (coverage.effective_to IS NULL OR ?2 < coverage.effective_to) \
         ORDER BY coverage.ordinal, coverage.id",
    )?;
    let rows = statement
        .query_map(params![chart_id, SqlDate(subject.today)], |row| {
            Ok(CoverageRow {
                coverage_id: row.get(0)?,
                ordinal: row.get(1)?,
                carrier_name: row.get(2)?,
                plan_name: row.get(3)?,
                member_id: row.get(4)?,
                plan_id: row.get(5)?,
                allowed_fee_schedule_id: row.get(6)?,
                deductible_kind: row.get(7)?,
                deductible_cents: row.get(8)?,
                coinsurance_kind: row.get(9)?,
                coinsurance_percent: row.get(10)?,
                annual_max_kind: row.get(11)?,
                annual_max_cents: row.get(12)?,
                family_annual_max_cents: row.get(13)?,
                benefit_year_start_month: row.get(14)?,
                plan_kind: row.get(15)?,
                monthly_capitation_cents: row.get(16)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    rows.into_iter()
        .map(|row| {
            let ordinal =
                CoverageOrdinal::parse(&row.ordinal).ok_or(rusqlite::Error::InvalidQuery)?;
            let plan_kind = PlanKind::parse(&row.plan_kind).ok_or(rusqlite::Error::InvalidQuery)?;
            let latest = verifications::latest_verification_of(db, &row.coverage_id)?;
            if plan_kind == PlanKind::Dhmo {
                return Ok(EstimateCoverage {
                    coverage_id: row.coverage_id,
                    ordinal,
                    carrier_name: row.carrier_name,
                    plan_name: row.plan_name,
                    plan_kind,
                    monthly_capitation_cents: row.monthly_capitation_cents,
                    member_id: row.member_id,
                    in_network: true,
                    verified_on: latest.map(|(date, _)| date),
                    verification_outcome: latest.map(|(_, outcome)| outcome),
                    annual_max_source: None,
                    annual_max_source_detail: None,
                    annual_max_used_cents: None,
                    annual_max_remaining_cents: None,
                    family_annual_max_cents: None,
                    family_annual_max_used_cents: None,
                    family_annual_max_remaining_cents: None,
                });
            }
            let in_network = provider_is_in_network(
                db,
                provider_id,
                &row.plan_id,
                row.allowed_fee_schedule_id.as_deref(),
            )?;
            let terms = Terms {
                deductible: parse_limit(&row.deductible_kind, row.deductible_cents),
                coinsurance: parse_coinsurance(&row.coinsurance_kind, row.coinsurance_percent),
                annual_max: parse_limit(&row.annual_max_kind, row.annual_max_cents),
            };
            let accumulator = benefit_year::accumulator_for_coverage_on(
                db,
                &row.coverage_id,
                &terms,
                row.family_annual_max_cents,
                row.benefit_year_start_month,
                subject.today,
            )?;
            Ok(EstimateCoverage {
                coverage_id: row.coverage_id,
                ordinal,
                carrier_name: row.carrier_name,
                plan_name: row.plan_name,
                plan_kind,
                monthly_capitation_cents: row.monthly_capitation_cents,
                member_id: row.member_id,
                in_network,
                verified_on: latest.map(|(date, _)| date),
                verification_outcome: latest.map(|(_, outcome)| outcome),
                annual_max_source: accumulator.annual_max_source,
                annual_max_source_detail: accumulator.annual_max_source_detail,
                annual_max_used_cents: accumulator.annual_max_used_cents,
                annual_max_remaining_cents: accumulator.annual_max_remaining_cents,
                family_annual_max_cents: accumulator.family_annual_max_cents,
                family_annual_max_used_cents: accumulator.family_annual_max_used_cents,
                family_annual_max_remaining_cents: accumulator.family_annual_max_remaining_cents,
            })
        })
        .collect()
}
