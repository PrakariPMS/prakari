use std::collections::BTreeMap;

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, Row, params};

use crate::benefit_year::{self, NoteItem};
use crate::chart_events;
use crate::claims::{self, Claimable};
use crate::commands::{self, CommandError, CommandRequest};
use crate::dates::{SqlDate, SqlInstant, add_years, date_text, short_date_text};
use crate::db::Db;
use crate::fee_catalog::{
    NO_PROVIDER, chosen_fee_cents_on, find_fee_cents, provider_is_in_network,
    resolve_plan_allowed_fee_schedule_id,
};
use crate::frequency_limit::{self, LimitHit, Subject, Target};
use crate::ids::new_ulid;
use crate::local_time;
use crate::permissions::{Access, Permission};
use crate::plans;
use crate::registration::PlanKind;
use crate::visit_state::AppointmentStatus;
pub use prakari_rules::money::{
    Basis, Coinsurance, FrequencyLimitFacts, Limit, Line, LineRule, PayerAmounts, Split, Terms,
    UnknownReason, Used, cdt_coverage_category, coverage_category_fallback, share, share_lines,
    split,
};

const STORE_ESTIMATE: &str = "store_estimate";
const ESTIMATE_TABLE: &str = "estimate";
const PRIMARY_ORDINAL: &str = "primary";
const UNKNOWN: &str = "unknown";
const UNLIMITED: &str = "unlimited";
const AMOUNT: &str = "amount";
const PERCENT: &str = "percent";
const WRITE_PLANS: Access = Access {
    permission: Permission::PlanWrite,
    office_id: None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewEstimate<'a> {
    pub chart_id: &'a str,
    pub procedure_code_id: &'a str,
    pub office_id: &'a str,
    pub provider_id: &'a str,
    pub service_date: NaiveDate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Estimate {
    pub id: String,
    pub chart_id: String,
    pub coverage_id: String,
    pub insurance_plan_id: String,
    pub fee_cents: i64,
    pub allowed_cents: i64,
    pub deductible: Limit,
    pub coinsurance: Coinsurance,
    pub annual_max: Limit,
    pub writeoff_cents: i64,
    pub insurer_cents: Option<i64>,
    pub patient_cents: Option<i64>,
    pub calculated_at: String,
}

#[derive(Debug)]
pub enum CoverageError {
    UnknownChart,
    NoActiveCoverage,
    NoFee,
    NoAllowedFee,
    Database(rusqlite::Error),
}

crate::commands::command_error_impl!(CoverageError => Coverage);

#[derive(Clone)]
struct ActiveCoverage {
    coverage_id: String,
    insurance_plan_id: String,
    plan_kind: PlanKind,
    fee_schedule_id: Option<String>,
    allowed_fee_schedule_id: Option<String>,
    terms: Terms,
    category_coinsurance: BTreeMap<String, (i64, bool)>,
    family_annual_max_cents: Option<i64>,
    benefit_year_start_month: u32,
    effective_from: NaiveDate,
    effective_to: Option<NaiveDate>,
}

impl ActiveCoverage {
    fn is_dhmo(&self) -> bool {
        self.plan_kind == PlanKind::Dhmo
    }

    fn dhmo_schedule_id(&self) -> Option<&str> {
        self.allowed_fee_schedule_id
            .as_deref()
            .or(self.fee_schedule_id.as_deref())
    }

    fn limits_known(&self) -> bool {
        self.terms.deductible != Limit::Unknown && self.terms.annual_max != Limit::Unknown
    }

    fn has_coinsurance_terms(&self) -> bool {
        self.terms.coinsurance != Coinsurance::Unknown || !self.category_coinsurance.is_empty()
    }

    fn line_terms(&self, category: Option<&str>) -> (Coinsurance, bool) {
        if let Some(cat) = category {
            if let Some(&(percent, deductible_applies)) = self.category_coinsurance.get(cat) {
                return (Coinsurance::Percent(percent), deductible_applies);
            }
            if let Some(fallback) = coverage_category_fallback(cat)
                && let Some(&(percent, deductible_applies)) = self.category_coinsurance.get(fallback)
            {
                return (Coinsurance::Percent(percent), deductible_applies);
            }
        }
        (self.terms.coinsurance, true)
    }
}

fn dhmo_split(fee_cents: i64, copay_cents: i64) -> Split {
    let patient_cents = copay_cents.min(fee_cents).max(0);
    Split {
        writeoff_cents: fee_cents - patient_cents,
        deductible_cents: 0,
        payer_cents: Some((0, patient_cents)),
    }
}

pub(crate) struct BenefitWindow {
    coverage: ActiveCoverage,
    start: NaiveDate,
    from: NaiveDate,
    until: NaiveDate,
}

impl BenefitWindow {
    fn of(coverage: ActiveCoverage, start: NaiveDate) -> Self {
        let next_start = add_years(start, 1);
        BenefitWindow {
            from: start.max(coverage.effective_from),
            until: coverage
                .effective_to
                .map_or(next_start, |ends| ends.min(next_start)),
            start,
            coverage,
        }
    }
}

pub(crate) struct YearShare {
    pub(crate) procedures: Vec<(Claimable, Result<Computed, UnknownReason>)>,
    effective_terms: Terms,
    used_after: Used,
}

#[derive(Debug, Clone, Copy)]
struct BenefitYearFigure {
    start: NaiveDate,
    current: bool,
    maximum_left_cents: Option<i64>,
}

pub fn store_estimate(
    db: &Db,
    request: &CommandRequest,
    estimate: &NewEstimate,
) -> Result<Estimate, CommandError> {
    let patient_id = chart_patient(db, estimate.chart_id)?;
    let estimate_id = commands::run_refusable(
        db,
        STORE_ESTIMATE,
        request,
        WRITE_PLANS,
        patient_id.as_deref(),
        |db, command_id| store(db, request, estimate, command_id),
    )?;
    Ok(read_estimate(db, &estimate_id)?)
}

fn store(
    db: &Db,
    request: &CommandRequest,
    estimate: &NewEstimate,
    command_id: &str,
) -> Result<String, CoverageError> {
    let patient_id = chart_patient(db, estimate.chart_id)?.ok_or(CoverageError::UnknownChart)?;
    let computed = compute(db, estimate)?;
    let estimate_id = insert(db, estimate, &computed, command_id)?;
    commands::audit_success(
        db,
        request,
        STORE_ESTIMATE,
        ESTIMATE_TABLE,
        &estimate_id,
        Some(&patient_id),
        command_id,
    )?;
    Ok(estimate_id)
}

pub(crate) struct Computed {
    coverage: Option<ActiveCoverage>,
    fee_cents: i64,
    allowed_cents: i64,
    in_network: bool,
    coinsurance: Coinsurance,
    split: Split,
    year: Option<BenefitYearFigure>,
    limit: Option<LimitHit>,
}

impl Computed {
    pub(crate) fn self_pay(fee_cents: i64) -> Self {
        Computed {
            coverage: None,
            fee_cents,
            allowed_cents: fee_cents,
            in_network: false,
            coinsurance: Coinsurance::Unknown,
            split: Split {
                writeoff_cents: 0,
                deductible_cents: 0,
                payer_cents: Some((0, fee_cents)),
            },
            year: None,
            limit: None,
        }
    }

    pub(crate) fn amounts(&self) -> Option<PayerAmounts> {
        self.split
            .payer_cents
            .map(|(insurer_cents, patient_cents)| PayerAmounts {
                writeoff_cents: self.split.writeoff_cents,
                insurer_cents,
                patient_cents,
            })
    }

    pub(crate) fn has_coverage(&self) -> bool {
        self.coverage.is_some()
    }

    pub(crate) fn allowed_cents(&self) -> i64 {
        self.allowed_cents
    }
}

pub(crate) fn estimate_provider_id(
    db: &Db,
    chart_id: &str,
    today: NaiveDate,
) -> rusqlite::Result<Option<String>> {
    let next_booked: Option<String> = db
        .conn()
        .query_row(
            "SELECT reservation.provider_id \
             FROM appointment \
             JOIN resource_reservation reservation \
               ON reservation.appointment_id = appointment.id \
              AND reservation.released_at IS NULL \
              AND reservation.provider_id IS NOT NULL \
             WHERE appointment.chart_id = ?1 \
               AND appointment.status = ?3 \
               AND substr(appointment.starts_local, 1, 10) >= ?2 \
               AND NOT EXISTS ( \
                   SELECT 1 FROM appointment replacement \
                   WHERE replacement.replaces_appointment_id = appointment.id) \
             ORDER BY appointment.starts_local, appointment.id, \
                      CASE reservation.role WHEN 'dentist' THEN 0 ELSE 1 END, \
                      reservation.id \
             LIMIT 1",
            params![
                chart_id,
                date_text(today),
                AppointmentStatus::Scheduled.as_str(),
            ],
            |row| row.get(0),
        )
        .optional()?;
    if next_booked.is_some() {
        return Ok(next_booked);
    }
    let record: Option<Option<String>> = db
        .conn()
        .query_row(
            "SELECT patient.provider_of_record_id \
             FROM chart JOIN patient ON patient.id = chart.patient_id \
             WHERE chart.id = ?1",
            [chart_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(record.flatten())
}

pub(crate) fn compute(db: &Db, estimate: &NewEstimate) -> Result<Computed, CoverageError> {
    compute_on(db, estimate, estimate.service_date)
}

fn compute_on(
    db: &Db,
    estimate: &NewEstimate,
    fee_date: NaiveDate,
) -> Result<Computed, CoverageError> {
    let coverage = active_primary_coverage(db, estimate)?.ok_or(CoverageError::NoActiveCoverage)?;
    let fee_cents = charged_fee_cents(db, estimate, fee_date)?;
    if coverage.is_dhmo() {
        let copay_cents = dhmo_copay_cents(db, estimate, &coverage, fee_date)?;
        return Ok(Computed {
            coverage: Some(coverage),
            fee_cents,
            allowed_cents: copay_cents,
            in_network: true,
            coinsurance: Coinsurance::Unknown,
            split: dhmo_split(fee_cents, copay_cents),
            year: None,
            limit: None,
        });
    }
    let allowed_cents = allowed_cents(db, estimate, &coverage, fee_cents, fee_date)?;
    let in_network = provider_is_in_network(
        db,
        estimate.provider_id,
        &coverage.insurance_plan_id,
        coverage.allowed_fee_schedule_id.as_deref(),
    )?;
    let start = benefit_year::year_start(estimate.service_date, coverage.benefit_year_start_month);
    let (effective_terms, used) = benefit_year::effective_used_in_year(
        db,
        &coverage.coverage_id,
        &coverage.terms,
        coverage.family_annual_max_cents,
        start,
    )?;
    let category = procedure_code_category(db, estimate.procedure_code_id)?;
    let (coinsurance, deductible_applies) = coverage.line_terms(category.as_deref());
    let rule = LineRule {
        line: Line {
            fee_cents,
            allowed_cents,
            in_network,
        },
        coinsurance,
        deductible_applies,
    };
    let split = share_lines(&[rule], &effective_terms, used)
        .into_iter()
        .next()
        .unwrap_or_else(|| Split {
            writeoff_cents: 0,
            deductible_cents: 0,
            payer_cents: None,
        });
    Ok(Computed {
        coverage: Some(coverage),
        fee_cents,
        allowed_cents,
        in_network,
        coinsurance,
        split,
        year: None,
        limit: None,
    })
}

pub(crate) struct ClaimLineExpectation<'a> {
    pub procedure_id: &'a str,
    pub procedure_code_id: &'a str,
    pub service_date: NaiveDate,
    pub line: Line,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ExpectedLine {
    pub expected_cents: Option<i64>,
    pub expected_deductible_cents: Option<i64>,
}

pub(crate) fn expected_insurer_cents(
    db: &Db,
    chart_id: &str,
    coverage_id: &str,
    lines: &[ClaimLineExpectation<'_>],
) -> rusqlite::Result<Vec<ExpectedLine>> {
    if lines.is_empty() {
        return Ok(Vec::new());
    }
    let Some(coverage) = coverage_by_id(db, coverage_id)? else {
        return Ok(vec![ExpectedLine::default(); lines.len()]);
    };
    if coverage.is_dhmo() {
        return Ok(vec![
            ExpectedLine {
                expected_cents: Some(0),
                expected_deductible_cents: Some(0),
            };
            lines.len()
        ]);
    }
    if !coverage.limits_known() || !coverage.has_coinsurance_terms() {
        return Ok(vec![ExpectedLine::default(); lines.len()]);
    }
    let excluding: Vec<&str> = lines.iter().map(|entry| entry.procedure_id).collect();
    let mut by_year: BTreeMap<NaiveDate, Vec<usize>> = BTreeMap::new();
    for (index, entry) in lines.iter().enumerate() {
        let start = benefit_year::year_start(entry.service_date, coverage.benefit_year_start_month);
        by_year.entry(start).or_default().push(index);
    }
    let mut expected = vec![ExpectedLine::default(); lines.len()];
    for (start, indices) in by_year {
        let first_id = lines[indices[0]].procedure_id;
        let window = BenefitWindow::of(coverage.clone(), start);
        let (effective_terms, used) =
            used_before_claim(db, chart_id, &window, first_id, &excluding)?;
        let mut to_share: Vec<(usize, LineRule)> = Vec::new();
        for index in indices {
            let entry = &lines[index];
            let category = procedure_code_category(db, entry.procedure_code_id)?;
            let (coinsurance, deductible_applies) = coverage.line_terms(category.as_deref());
            if coinsurance != Coinsurance::Unknown {
                let subject = Subject {
                    chart_id,
                    target: Target::Procedure(entry.procedure_id),
                    procedure_code_id: entry.procedure_code_id,
                    phase_on: entry.service_date,
                };
                if frequency_limit::reached(db, &coverage.insurance_plan_id, &subject)?.is_some() {
                    expected[index] = ExpectedLine {
                        expected_cents: Some(0),
                        expected_deductible_cents: Some(0),
                    };
                    continue;
                }
            }
            to_share.push((
                index,
                LineRule {
                    line: entry.line,
                    coinsurance,
                    deductible_applies,
                },
            ));
        }
        let share_rules: Vec<LineRule> = to_share.iter().map(|(_, rule)| *rule).collect();
        for ((index, _), split) in to_share
            .into_iter()
            .zip(share_lines(&share_rules, &effective_terms, used))
        {
            expected[index] = split
                .payer_cents
                .map(|(insurer_cents, _)| ExpectedLine {
                    expected_cents: Some(insurer_cents),
                    expected_deductible_cents: Some(split.deductible_cents),
                })
                .unwrap_or_default();
        }
    }
    Ok(expected)
}

fn used_before_claim(
    db: &Db,
    chart_id: &str,
    window: &BenefitWindow,
    first_procedure_id: &str,
    excluding: &[&str],
) -> rusqlite::Result<(Terms, Used)> {
    let coverage = &window.coverage;
    let (effective_terms, used) = benefit_year::effective_used_before(
        db,
        &coverage.coverage_id,
        &coverage.terms,
        coverage.family_annual_max_cents,
        window.start,
        excluding,
    )?;
    let earlier =
        claims::claimable_before(db, chart_id, window.from, window.until, first_procedure_id)?;
    if earlier.is_empty() {
        return Ok((effective_terms, used));
    }
    let (mut results, priced) = price_claimable(db, chart_id, coverage, &earlier)?;
    let settled =
        benefit_year::procedures_settled_by_claims(db, &coverage.coverage_id, window.start)?;
    let left_to_share: Vec<_> = priced
        .into_iter()
        .filter(|entry| {
            let id = earlier[entry.index].procedure.procedure_id.as_str();
            !settled.contains(id) && !excluding.contains(&id)
        })
        .collect();
    let used_after = share_from(
        &mut results,
        coverage,
        &effective_terms,
        left_to_share,
        used,
    );
    Ok((effective_terms, used_after))
}

pub(crate) struct PricedItem<'a> {
    pub plan_item_id: &'a str,
    pub procedure_code_id: &'a str,
    pub fee_date: NaiveDate,
    pub phase_on: NaiveDate,
}

pub(crate) fn computed_amounts_and_basis(
    result: &Result<Computed, UnknownReason>,
) -> (Option<PayerAmounts>, Basis) {
    match result {
        Ok(computed) => {
            let Some(coverage) = computed.coverage.as_ref() else {
                return (computed.amounts(), Basis::SelfPay);
            };
            if coverage.is_dhmo() {
                let basis = match &computed.limit {
                    Some(hit) => frequency_basis(hit),
                    None => Basis::Dhmo,
                };
                return (computed.amounts(), basis);
            }
            let out_of_network =
                !computed.in_network && coverage.allowed_fee_schedule_id.is_some();
            let basis = match (
                &computed.limit,
                computed.split.payer_cents,
                computed.year,
                out_of_network,
            ) {
                (Some(hit), _, _, _) => frequency_basis(hit),
                (None, None, _, _) => Basis::Unknown(UnknownReason::TermsUnknown),
                (None, Some(_), None, false) => Basis::Estimate,
                (None, Some(_), None, true) => Basis::OutOfNetworkEstimate,
                (None, Some(_), Some(year), false) => Basis::EstimateInBenefitYear {
                    year_start: short_date_text(year.start),
                },
                (None, Some(_), Some(year), true) => Basis::OutOfNetworkEstimateInBenefitYear {
                    year_start: short_date_text(year.start),
                },
            };
            (computed.amounts(), basis)
        }
        Err(reason) => (None, Basis::Unknown(*reason)),
    }
}

fn frequency_basis(hit: &LimitHit) -> Basis {
    Basis::FrequencyLimit(FrequencyLimitFacts {
        carrier: hit.carrier.clone(),
        category: hit.category.clone(),
        max_count: hit.max_count,
        window_months: hit.window_months,
        same_tooth: hit.same_tooth,
        last_on: short_date_text(hit.last_on),
        last_tooth: hit.last_tooth.clone(),
    })
}

fn limited_computed(coverage: &ActiveCoverage, line: &PricedYearLine, hit: LimitHit) -> Computed {
    Computed {
        coverage: Some(coverage.clone()),
        fee_cents: line.fee_cents,
        allowed_cents: line.fee_cents,
        in_network: line.in_network,
        coinsurance: line.coinsurance,
        split: Split {
            writeoff_cents: 0,
            deductible_cents: 0,
            payer_cents: Some((0, line.fee_cents)),
        },
        year: None,
        limit: Some(hit),
    }
}

fn without_limited<'a>(
    db: &Db,
    coverage: &ActiveCoverage,
    subject_of: impl Fn(usize) -> Subject<'a>,
    priced: Vec<PricedYearLine>,
    results: &mut [Result<Computed, UnknownReason>],
) -> rusqlite::Result<Vec<PricedYearLine>> {
    if !coverage.limits_known() || (!coverage.is_dhmo() && !coverage.has_coinsurance_terms()) {
        return Ok(priced);
    }
    let mut shared = Vec::new();
    for entry in priced {
        if !coverage.is_dhmo() && entry.coinsurance == Coinsurance::Unknown {
            shared.push(entry);
            continue;
        }
        let subject = subject_of(entry.index);
        match frequency_limit::reached(db, &coverage.insurance_plan_id, &subject)? {
            Some(hit) => results[entry.index] = Ok(limited_computed(coverage, &entry, hit)),
            None => shared.push(entry),
        }
    }
    Ok(shared)
}

pub(crate) fn shared_plan_item_computations(
    db: &Db,
    chart_id: &str,
    office_id: &str,
    provider_id: &str,
    coverage_date: NaiveDate,
    items: &[PricedItem<'_>],
) -> rusqlite::Result<Vec<Result<Computed, UnknownReason>>> {
    if items.is_empty() {
        return Ok(Vec::new());
    }
    let Some(coverage) = active_primary_coverage_on(db, chart_id, coverage_date)? else {
        return items
            .iter()
            .map(|item| {
                let estimate = NewEstimate {
                    chart_id,
                    procedure_code_id: item.procedure_code_id,
                    office_id,
                    provider_id,
                    service_date: coverage_date,
                };
                match charged_fee_cents(db, &estimate, item.fee_date) {
                    Ok(fee_cents) => Ok(Ok(Computed::self_pay(fee_cents))),
                    Err(CoverageError::NoFee) => Ok(Err(UnknownReason::NoCoverage)),
                    Err(CoverageError::Database(failure)) => Err(failure),
                    Err(_) => Ok(Err(UnknownReason::NoCoverage)),
                }
            })
            .collect();
    };
    let in_network = if coverage.is_dhmo() {
        true
    } else {
        provider_is_in_network(
            db,
            provider_id,
            &coverage.insurance_plan_id,
            coverage.allowed_fee_schedule_id.as_deref(),
        )?
    };
    let mut results: Vec<Result<Computed, UnknownReason>> = (0..items.len())
        .map(|_| Err(UnknownReason::NoCoverage))
        .collect();
    let mut priced: Vec<PricedYearLine> = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let estimate = NewEstimate {
            chart_id,
            procedure_code_id: item.procedure_code_id,
            office_id,
            provider_id,
            service_date: coverage_date,
        };
        let fee_cents = match charged_fee_cents(db, &estimate, item.fee_date) {
            Ok(fee_cents) => fee_cents,
            Err(CoverageError::NoFee) => {
                results[index] = Err(UnknownReason::NoFee);
                continue;
            }
            Err(CoverageError::Database(failure)) => return Err(failure),
            Err(_) => {
                results[index] = Err(UnknownReason::NoCoverage);
                continue;
            }
        };
        let allowed_result = if coverage.is_dhmo() {
            dhmo_copay_cents(db, &estimate, &coverage, item.fee_date)
        } else {
            allowed_cents(db, &estimate, &coverage, fee_cents, item.fee_date)
        };
        let allowed_cents = match allowed_result {
            Ok(allowed_cents) => allowed_cents,
            Err(CoverageError::NoAllowedFee) => {
                results[index] = Err(UnknownReason::NoAllowedFee);
                continue;
            }
            Err(CoverageError::Database(failure)) => return Err(failure),
            Err(_) => {
                results[index] = Err(UnknownReason::NoCoverage);
                continue;
            }
        };
        let category = procedure_code_category(db, item.procedure_code_id)?;
        let (coinsurance, deductible_applies) = coverage.line_terms(category.as_deref());
        priced.push(PricedYearLine {
            index,
            fee_cents,
            allowed_cents,
            in_network,
            coinsurance,
            deductible_applies,
        });
    }
    let subject_of = |index: usize| Subject {
        chart_id,
        target: Target::PlanItem(items[index].plan_item_id),
        procedure_code_id: items[index].procedure_code_id,
        phase_on: items[index].phase_on,
    };
    let priced = without_limited(db, &coverage, subject_of, priced, &mut results)?;
    if coverage.is_dhmo() {
        for entry in priced {
            results[entry.index] = Ok(Computed {
                coverage: Some(coverage.clone()),
                fee_cents: entry.fee_cents,
                allowed_cents: entry.allowed_cents,
                in_network: true,
                coinsurance: entry.coinsurance,
                split: dhmo_split(entry.fee_cents, entry.allowed_cents),
                year: None,
                limit: None,
            });
        }
        return Ok(results);
    }
    share_by_benefit_year(
        db,
        chart_id,
        results,
        &coverage,
        priced,
        items,
        coverage_date,
    )
}

struct PricedYearLine {
    index: usize,
    fee_cents: i64,
    allowed_cents: i64,
    in_network: bool,
    coinsurance: Coinsurance,
    deductible_applies: bool,
}

fn share_by_benefit_year(
    db: &Db,
    chart_id: &str,
    mut results: Vec<Result<Computed, UnknownReason>>,
    coverage: &ActiveCoverage,
    priced: Vec<PricedYearLine>,
    items: &[PricedItem<'_>],
    today: NaiveDate,
) -> rusqlite::Result<Vec<Result<Computed, UnknownReason>>> {
    let month = coverage.benefit_year_start_month;
    let current_start = benefit_year::year_start(today, month);
    let mut by_year: BTreeMap<NaiveDate, Vec<PricedYearLine>> = BTreeMap::new();
    for entry in priced {
        let start = benefit_year::year_start(items[entry.index].phase_on, month);
        by_year.entry(start).or_default().push(entry);
    }
    for (start, entries) in by_year {
        let window = BenefitWindow::of(coverage.clone(), start);
        let year_share = unclaimed_year_shares(db, chart_id, &window)?;
        let line_rules: Vec<LineRule> = entries
            .iter()
            .map(|entry| LineRule {
                line: Line {
                    fee_cents: entry.fee_cents,
                    allowed_cents: entry.allowed_cents,
                    in_network: entry.in_network,
                },
                coinsurance: entry.coinsurance,
                deductible_applies: entry.deductible_applies,
            })
            .collect();
        let splits = share_lines(
            &line_rules,
            &year_share.effective_terms,
            year_share.used_after,
        );
        let mut left =
            benefit_year::maximum_left_at_start(&year_share.effective_terms, year_share.used_after);
        for (entry, split) in entries.into_iter().zip(splits) {
            let PricedYearLine {
                index,
                fee_cents,
                allowed_cents,
                in_network,
                coinsurance,
                deductible_applies: _,
            } = entry;
            left = left
                .zip(split.payer_cents)
                .map(|(left, (insurer_cents, _))| left - insurer_cents);
            results[index] = Ok(Computed {
                coverage: Some(coverage.clone()),
                fee_cents,
                allowed_cents,
                in_network,
                coinsurance,
                split,
                year: Some(BenefitYearFigure {
                    start,
                    current: start == current_start,
                    maximum_left_cents: left,
                }),
                limit: None,
            });
        }
    }
    Ok(results)
}

pub(crate) struct PlanFigures {
    pub items: BTreeMap<String, Result<Computed, UnknownReason>>,
    pub max_note: Option<String>,
}

impl PlanFigures {
    pub(crate) fn none() -> Self {
        PlanFigures {
            items: BTreeMap::new(),
            max_note: None,
        }
    }
}

pub(crate) fn plan_version_estimates_for(
    db: &Db,
    chart_id: &str,
    version_id: &str,
    office_id: &str,
    provider_id: &str,
    coverage_date: NaiveDate,
    counted_open: &[&str],
) -> rusqlite::Result<BTreeMap<String, Result<Computed, UnknownReason>>> {
    Ok(plan_version_figures_for(
        db,
        chart_id,
        version_id,
        office_id,
        provider_id,
        coverage_date,
        counted_open,
    )?
    .items)
}

struct Participant {
    open: bool,
    plan_item_id: String,
    procedure_code_id: String,
    fee_date: NaiveDate,
    phase: i64,
    group: String,
    uncounted: bool,
}

fn participants_of(
    db: &Db,
    version_id: &str,
    office_id: &str,
    counted_open: &[&str],
) -> rusqlite::Result<Vec<Participant>> {
    let listed = chart_events::plan::version_items(db, version_id)?;
    if listed.is_empty() {
        return Ok(Vec::new());
    }
    let zone = local_time::building_zone(db, office_id)?;
    let standings: Vec<_> = listed.iter().map(|item| item.standing()).collect();
    let uncounted = chart_events::plan::uncounted_options(&standings);
    let mut participants: Vec<Participant> = Vec::new();
    for item in listed {
        if chart_events::plan::completion_procedure_id(db, &item.id)?.is_some() {
            continue;
        }
        let fee_date = local_time::date_in_zone(zone, item.recorded_at.0);
        let standing = if counted_open.contains(&item.id.as_str()) {
            plans::PROPOSED_STATUS
        } else {
            item.status.as_str()
        };
        participants.push(Participant {
            open: plans::is_open_plan_item(false, standing, item.referred),
            group: item
                .alternative_to
                .clone()
                .unwrap_or_else(|| item.id.clone()),
            uncounted: uncounted.contains(&item.id),
            plan_item_id: item.id,
            procedure_code_id: item.procedure_code_id,
            fee_date,
            phase: item.phase,
        });
    }
    participants.sort_by_key(|participant| !participant.open);
    Ok(participants)
}

pub(crate) fn plan_version_figures_for(
    db: &Db,
    chart_id: &str,
    version_id: &str,
    office_id: &str,
    provider_id: &str,
    coverage_date: NaiveDate,
    counted_open: &[&str],
) -> rusqlite::Result<PlanFigures> {
    let participants = participants_of(db, version_id, office_id, counted_open)?;
    let targets = chart_events::plan::phase_targets(db, version_id)?;
    let shared = |chosen: &[&Participant]| {
        let priced_items: Vec<PricedItem<'_>> = chosen
            .iter()
            .map(|participant| PricedItem {
                plan_item_id: participant.plan_item_id.as_str(),
                procedure_code_id: participant.procedure_code_id.as_str(),
                fee_date: participant.fee_date,
                phase_on: phase_date(&targets, participant.phase, coverage_date),
            })
            .collect();
        shared_plan_item_computations(
            db,
            chart_id,
            office_id,
            provider_id,
            coverage_date,
            &priced_items,
        )
    };
    let counted: Vec<&Participant> = participants
        .iter()
        .filter(|participant| !participant.uncounted)
        .collect();
    let computed = shared(&counted)?;
    let note_items: Vec<NoteItem> = counted
        .iter()
        .zip(&computed)
        .filter(|(participant, _)| participant.open)
        .filter_map(|(participant, result)| {
            let year = result.as_ref().ok()?.year?;
            Some(NoteItem {
                phase: participant.phase,
                year_start: year.start,
                current: year.current,
                maximum_left_cents: year.maximum_left_cents,
            })
        })
        .collect();
    let mut items: BTreeMap<String, Result<Computed, UnknownReason>> = counted
        .iter()
        .zip(computed)
        .map(|(participant, result)| (participant.plan_item_id.clone(), result))
        .collect();
    let mut substituted_figures = Vec::new();
    for option in participants
        .iter()
        .filter(|participant| participant.uncounted)
    {
        let substituted: Vec<&Participant> = participants
            .iter()
            .filter(|other| {
                other.plan_item_id == option.plan_item_id
                    || (!other.uncounted && other.group != option.group)
            })
            .collect();
        let result = substituted
            .iter()
            .zip(shared(&substituted)?)
            .find(|(other, _)| other.plan_item_id == option.plan_item_id)
            .map(|(_, result)| result);
        if let Some(result) = result {
            substituted_figures.push((option.plan_item_id.clone(), result));
        }
    }
    items.extend(substituted_figures);
    Ok(PlanFigures {
        items,
        max_note: benefit_year::max_note(&note_items),
    })
}

fn phase_date(targets: &[(i64, SqlDate)], phase: i64, today: NaiveDate) -> NaiveDate {
    targets
        .iter()
        .find(|(targeted, _)| *targeted == phase)
        .map(|(_, target_on)| target_on.0)
        .filter(|target_on| *target_on > today)
        .unwrap_or(today)
}

pub(crate) fn benefit_window_on(
    db: &Db,
    chart_id: &str,
    service_date: NaiveDate,
) -> rusqlite::Result<Option<BenefitWindow>> {
    Ok(
        active_primary_coverage_on(db, chart_id, service_date)?.map(|coverage| {
            let start = benefit_year::year_start(service_date, coverage.benefit_year_start_month);
            BenefitWindow::of(coverage, start)
        }),
    )
}

fn allowed_for_claimable(
    db: &Db,
    coverage: &ActiveCoverage,
    claimable: &Claimable,
) -> rusqlite::Result<Result<i64, UnknownReason>> {
    let schedule_id = if coverage.is_dhmo() {
        let Some(schedule_id) = coverage.dhmo_schedule_id() else {
            return Ok(Err(UnknownReason::NoAllowedFee));
        };
        schedule_id
    } else {
        let Some(schedule_id) = coverage.allowed_fee_schedule_id.as_deref() else {
            return Ok(Ok(claimable.procedure.fee_cents));
        };
        schedule_id
    };
    Ok(find_fee_cents(
        db,
        schedule_id,
        &claimable.procedure_code_id,
        &claimable.office_id,
        &claimable.provider_id,
        claimable.service_date,
    )?
    .ok_or(UnknownReason::NoAllowedFee))
}

fn share_from(
    results: &mut [Result<Computed, UnknownReason>],
    coverage: &ActiveCoverage,
    effective_terms: &Terms,
    entries: Vec<PricedYearLine>,
    used: Used,
) -> Used {
    let line_rules: Vec<LineRule> = entries
        .iter()
        .map(|entry| LineRule {
            line: Line {
                fee_cents: entry.fee_cents,
                allowed_cents: entry.allowed_cents,
                in_network: entry.in_network,
            },
            coinsurance: entry.coinsurance,
            deductible_applies: entry.deductible_applies,
        })
        .collect();
    let splits = share_lines(&line_rules, effective_terms, used);
    let mut after = used;
    for (entry, split) in entries.into_iter().zip(splits) {
        after.deductible_cents += split.deductible_cents;
        after.maximum_cents += split
            .payer_cents
            .map_or(0, |(insurer_cents, _)| insurer_cents);
        results[entry.index] = Ok(Computed {
            coverage: Some(coverage.clone()),
            fee_cents: entry.fee_cents,
            allowed_cents: entry.allowed_cents,
            in_network: entry.in_network,
            coinsurance: entry.coinsurance,
            split,
            year: None,
            limit: None,
        });
    }
    after
}

type PricedClaimable = (Vec<Result<Computed, UnknownReason>>, Vec<PricedYearLine>);

fn price_claimable(
    db: &Db,
    chart_id: &str,
    coverage: &ActiveCoverage,
    claimable: &[Claimable],
) -> rusqlite::Result<PricedClaimable> {
    let mut results: Vec<Result<Computed, UnknownReason>> = Vec::new();
    let mut priced: Vec<PricedYearLine> = Vec::new();
    for (index, one) in claimable.iter().enumerate() {
        match allowed_for_claimable(db, coverage, one)? {
            Ok(allowed_cents) => {
                let in_network = if coverage.is_dhmo() {
                    true
                } else {
                    provider_is_in_network(
                        db,
                        &one.provider_id,
                        &coverage.insurance_plan_id,
                        coverage.allowed_fee_schedule_id.as_deref(),
                    )?
                };
                let category = procedure_code_category(db, &one.procedure_code_id)?;
                let (coinsurance, deductible_applies) = coverage.line_terms(category.as_deref());
                priced.push(PricedYearLine {
                    index,
                    fee_cents: one.procedure.fee_cents,
                    allowed_cents,
                    in_network,
                    coinsurance,
                    deductible_applies,
                });
                results.push(Err(UnknownReason::NoCoverage));
            }
            Err(reason) => results.push(Err(reason)),
        }
    }
    let subject_of = |index: usize| Subject {
        chart_id,
        target: Target::Procedure(&claimable[index].procedure.procedure_id),
        procedure_code_id: &claimable[index].procedure_code_id,
        phase_on: claimable[index].service_date,
    };
    let priced = without_limited(db, coverage, subject_of, priced, &mut results)?;
    Ok((results, priced))
}

pub(crate) fn unclaimed_year_shares(
    db: &Db,
    chart_id: &str,
    window: &BenefitWindow,
) -> rusqlite::Result<YearShare> {
    let coverage = &window.coverage;
    let claimable = claims::claimable_between(db, chart_id, window.from, window.until)?;
    let (mut results, priced) = price_claimable(db, chart_id, coverage, &claimable)?;
    if coverage.is_dhmo() {
        for entry in priced {
            results[entry.index] = Ok(Computed {
                coverage: Some(coverage.clone()),
                fee_cents: entry.fee_cents,
                allowed_cents: entry.allowed_cents,
                in_network: true,
                coinsurance: entry.coinsurance,
                split: dhmo_split(entry.fee_cents, entry.allowed_cents),
                year: None,
                limit: None,
            });
        }
        return Ok(YearShare {
            procedures: claimable.into_iter().zip(results).collect(),
            effective_terms: coverage.terms,
            used_after: Used::default(),
        });
    }
    let (effective_terms, used) = benefit_year::effective_used_in_year(
        db,
        &coverage.coverage_id,
        &coverage.terms,
        coverage.family_annual_max_cents,
        window.start,
    )?;
    let settled =
        benefit_year::procedures_settled_by_claims(db, &coverage.coverage_id, window.start)?;
    let (left_to_lines, left_to_share): (Vec<_>, Vec<_>) = priced
        .into_iter()
        .partition(|entry| settled.contains(&claimable[entry.index].procedure.procedure_id));
    let used_after = share_from(
        &mut results,
        coverage,
        &effective_terms,
        left_to_share,
        used,
    );
    share_from(
        &mut results,
        coverage,
        &effective_terms,
        left_to_lines,
        used,
    );
    Ok(YearShare {
        procedures: claimable.into_iter().zip(results).collect(),
        effective_terms,
        used_after,
    })
}

pub(crate) fn insert(
    db: &Db,
    estimate: &NewEstimate,
    computed: &Computed,
    command_id: &str,
) -> rusqlite::Result<String> {
    let coverage = computed
        .coverage
        .as_ref()
        .ok_or(rusqlite::Error::InvalidQuery)?;
    insert_estimate(
        db,
        estimate,
        coverage,
        (computed.fee_cents, computed.allowed_cents),
        computed.coinsurance,
        &computed.split,
        command_id,
    )
}

fn chart_patient(db: &Db, chart_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT patient_id FROM chart WHERE id = ?1",
            [chart_id],
            |row| row.get(0),
        )
        .optional()
}

fn active_primary_coverage(
    db: &Db,
    estimate: &NewEstimate,
) -> rusqlite::Result<Option<ActiveCoverage>> {
    let Some(mut cov) = active_primary_coverage_on(db, estimate.chart_id, estimate.service_date)?
    else {
        return Ok(None);
    };
    cov.allowed_fee_schedule_id = resolve_plan_allowed_fee_schedule_id(
        db,
        &cov.insurance_plan_id,
        estimate.office_id,
        cov.allowed_fee_schedule_id.as_deref(),
    )?;
    Ok(Some(cov))
}

const ACTIVE_COVERAGE_SELECT: &str = "SELECT coverage.id, plan.id, plan.allowed_fee_schedule_id, \
    plan.deductible_kind, plan.deductible_cents, \
    plan.coinsurance_kind, plan.coinsurance_percent, \
    plan.annual_max_kind, plan.annual_max_cents, plan.family_annual_max_cents, \
    plan.benefit_year_start_month, \
    coverage.effective_from, coverage.effective_to, \
    plan.plan_kind, plan.fee_schedule_id \
    FROM coverage JOIN insurance_plan plan ON plan.id = coverage.insurance_plan_id ";

fn active_coverage_row(row: &Row) -> rusqlite::Result<ActiveCoverage> {
    let plan_kind: String = row.get(13)?;
    Ok(ActiveCoverage {
        coverage_id: row.get(0)?,
        insurance_plan_id: row.get(1)?,
        plan_kind: PlanKind::parse(&plan_kind).ok_or(rusqlite::Error::InvalidQuery)?,
        fee_schedule_id: row.get(14)?,
        allowed_fee_schedule_id: row.get(2)?,
        terms: plan_terms(row, 3)?,
        category_coinsurance: BTreeMap::new(),
        family_annual_max_cents: row.get(9)?,
        benefit_year_start_month: row.get(10)?,
        effective_from: row.get::<_, SqlDate>(11)?.0,
        effective_to: row.get::<_, Option<SqlDate>>(12)?.map(|date| date.0),
    })
}

fn load_plan_category_coinsurance(
    db: &Db,
    insurance_plan_id: &str,
) -> rusqlite::Result<BTreeMap<String, (i64, bool)>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT category, coinsurance_percent, deductible_applies \
         FROM insurance_plan_category_coinsurance \
         WHERE insurance_plan_id = ?1",
    )?;
    statement
        .query_map([insurance_plan_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                (row.get::<_, i64>(1)?, row.get::<_, bool>(2)?),
            ))
        })?
        .collect()
}

fn procedure_code_category(
    db: &Db,
    procedure_code_id: &str,
) -> rusqlite::Result<Option<String>> {
    let row: Option<(String, Option<String>)> = db
        .conn()
        .prepare_cached("SELECT code, coverage_category FROM procedurecode WHERE id = ?1")?
        .query_row([procedure_code_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    Ok(row.and_then(|(code, stored)| {
        stored.or_else(|| cdt_coverage_category(&code).map(str::to_string))
    }))
}

fn with_category_coinsurance(
    db: &Db,
    coverage: Option<ActiveCoverage>,
) -> rusqlite::Result<Option<ActiveCoverage>> {
    let Some(mut cov) = coverage else {
        return Ok(None);
    };
    cov.category_coinsurance = load_plan_category_coinsurance(db, &cov.insurance_plan_id)?;
    Ok(Some(cov))
}

fn coverage_by_id(db: &Db, coverage_id: &str) -> rusqlite::Result<Option<ActiveCoverage>> {
    let coverage = db
        .conn()
        .query_row(
            &format!("{ACTIVE_COVERAGE_SELECT} WHERE coverage.id = ?1"),
            [coverage_id],
            active_coverage_row,
        )
        .optional()?;
    with_category_coinsurance(db, coverage)
}

fn active_primary_coverage_on(
    db: &Db,
    chart_id: &str,
    service_date: NaiveDate,
) -> rusqlite::Result<Option<ActiveCoverage>> {
    let coverage = db
        .conn()
        .query_row(
            &format!(
                "{ACTIVE_COVERAGE_SELECT} \
                 WHERE coverage.chart_id = ?1 AND coverage.ordinal = ?2 \
                   AND coverage.effective_from <= ?3 \
                   AND (coverage.effective_to IS NULL OR ?3 < coverage.effective_to)"
            ),
            params![chart_id, PRIMARY_ORDINAL, SqlDate(service_date)],
            active_coverage_row,
        )
        .optional()?;
    with_category_coinsurance(db, coverage)
}

fn plan_terms(row: &Row, first_column: usize) -> rusqlite::Result<Terms> {
    Ok(Terms {
        deductible: limit(row, first_column)?,
        coinsurance: coinsurance(row, first_column + 2)?,
        annual_max: limit(row, first_column + 4)?,
    })
}

fn limit(row: &Row, kind_column: usize) -> rusqlite::Result<Limit> {
    let kind: String = row.get(kind_column)?;
    let cents: Option<i64> = row.get(kind_column + 1)?;
    match (kind.as_str(), cents) {
        (UNKNOWN, _) => Ok(Limit::Unknown),
        (UNLIMITED, _) => Ok(Limit::Unlimited),
        (AMOUNT, Some(cents)) => Ok(Limit::Amount(cents)),
        _ => Err(rusqlite::Error::InvalidColumnType(
            kind_column,
            kind,
            rusqlite::types::Type::Text,
        )),
    }
}

fn coinsurance(row: &Row, kind_column: usize) -> rusqlite::Result<Coinsurance> {
    let kind: String = row.get(kind_column)?;
    let percent: Option<i64> = row.get(kind_column + 1)?;
    match (kind.as_str(), percent) {
        (UNKNOWN, _) => Ok(Coinsurance::Unknown),
        (PERCENT, Some(percent)) => Ok(Coinsurance::Percent(percent)),
        _ => Err(rusqlite::Error::InvalidColumnType(
            kind_column,
            kind,
            rusqlite::types::Type::Text,
        )),
    }
}

fn limit_parts(limit: Limit) -> (&'static str, Option<i64>) {
    match limit {
        Limit::Unknown => (UNKNOWN, None),
        Limit::Unlimited => (UNLIMITED, None),
        Limit::Amount(cents) => (AMOUNT, Some(cents)),
    }
}

fn coinsurance_parts(coinsurance: Coinsurance) -> (&'static str, Option<i64>) {
    match coinsurance {
        Coinsurance::Unknown => (UNKNOWN, None),
        Coinsurance::Percent(percent) => (PERCENT, Some(percent)),
    }
}

fn charged_fee_cents(
    db: &Db,
    estimate: &NewEstimate,
    fee_date: NaiveDate,
) -> Result<i64, CoverageError> {
    chosen_fee_cents_on(
        db,
        estimate.chart_id,
        estimate.provider_id,
        estimate.procedure_code_id,
        estimate.office_id,
        estimate.service_date,
        fee_date,
    )?
    .ok_or(CoverageError::NoFee)
}

fn dhmo_copay_cents(
    db: &Db,
    estimate: &NewEstimate,
    coverage: &ActiveCoverage,
    fee_date: NaiveDate,
) -> Result<i64, CoverageError> {
    let schedule_id = coverage
        .dhmo_schedule_id()
        .ok_or(CoverageError::NoAllowedFee)?;
    find_fee_cents(
        db,
        schedule_id,
        estimate.procedure_code_id,
        estimate.office_id,
        estimate.provider_id,
        fee_date,
    )?
    .ok_or(CoverageError::NoAllowedFee)
}

fn allowed_cents(
    db: &Db,
    estimate: &NewEstimate,
    coverage: &ActiveCoverage,
    fee_cents: i64,
    fee_date: NaiveDate,
) -> Result<i64, CoverageError> {
    let Some(allowed_fee_schedule_id) = resolve_plan_allowed_fee_schedule_id(
        db,
        &coverage.insurance_plan_id,
        estimate.office_id,
        coverage.allowed_fee_schedule_id.as_deref(),
    )?
    else {
        return Ok(fee_cents);
    };
    find_fee_cents(
        db,
        &allowed_fee_schedule_id,
        estimate.procedure_code_id,
        estimate.office_id,
        estimate.provider_id,
        fee_date,
    )?
    .ok_or(CoverageError::NoAllowedFee)
}

fn insert_estimate(
    db: &Db,
    estimate: &NewEstimate,
    coverage: &ActiveCoverage,
    (fee_cents, allowed_cents): (i64, i64),
    resolved_coinsurance: Coinsurance,
    split: &Split,
    command_id: &str,
) -> rusqlite::Result<String> {
    let estimate_id = new_ulid(db)?;
    let (
        deductible_kind,
        deductible_cents,
        coinsurance_kind,
        coinsurance_percent,
        annual_max_kind,
        annual_max_cents,
    ) = if coverage.is_dhmo() && split.payer_cents.is_some() {
        (AMOUNT, Some(0), PERCENT, Some(0), UNLIMITED, None)
    } else {
        let (deductible_kind, deductible_cents) = limit_parts(coverage.terms.deductible);
        let (coinsurance_kind, coinsurance_percent) = coinsurance_parts(resolved_coinsurance);
        let (annual_max_kind, annual_max_cents) = limit_parts(coverage.terms.annual_max);
        (
            deductible_kind,
            deductible_cents,
            coinsurance_kind,
            coinsurance_percent,
            annual_max_kind,
            annual_max_cents,
        )
    };
    let insurer_cents = split.payer_cents.map(|(insurer, _)| insurer);
    let patient_cents = split.payer_cents.map(|(_, patient)| patient);
    db.conn().execute(
        "INSERT INTO estimate \
         (id, chart_id, coverage_id, insurance_plan_id, procedure_code_id, office_id, provider_id, \
          service_date, fee_cents, allowed_cents, deductible_kind, deductible_cents, \
          coinsurance_kind, coinsurance_percent, annual_max_kind, annual_max_cents, \
          writeoff_cents, insurer_cents, patient_cents, calculated_at, command_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, \
                 ?19, ?20, ?21)",
        params![
            estimate_id,
            estimate.chart_id,
            coverage.coverage_id,
            coverage.insurance_plan_id,
            estimate.procedure_code_id,
            estimate.office_id,
            (estimate.provider_id != NO_PROVIDER).then_some(estimate.provider_id),
            SqlDate(estimate.service_date),
            fee_cents,
            allowed_cents,
            deductible_kind,
            deductible_cents,
            coinsurance_kind,
            coinsurance_percent,
            annual_max_kind,
            annual_max_cents,
            split.writeoff_cents,
            insurer_cents,
            patient_cents,
            SqlInstant(db.now_utc()),
            command_id,
        ],
    )?;
    Ok(estimate_id)
}

fn read_estimate(db: &Db, estimate_id: &str) -> rusqlite::Result<Estimate> {
    db.conn().query_row(
        "SELECT id, chart_id, coverage_id, insurance_plan_id, fee_cents, allowed_cents, \
                deductible_kind, deductible_cents, coinsurance_kind, coinsurance_percent, \
                annual_max_kind, annual_max_cents, writeoff_cents, insurer_cents, patient_cents, \
                calculated_at \
         FROM estimate WHERE id = ?1",
        [estimate_id],
        |row| {
            Ok(Estimate {
                id: row.get(0)?,
                chart_id: row.get(1)?,
                coverage_id: row.get(2)?,
                insurance_plan_id: row.get(3)?,
                fee_cents: row.get(4)?,
                allowed_cents: row.get(5)?,
                deductible: limit(row, 6)?,
                coinsurance: coinsurance(row, 8)?,
                annual_max: limit(row, 10)?,
                writeoff_cents: row.get(12)?,
                insurer_cents: row.get(13)?,
                patient_cents: row.get(14)?,
                calculated_at: row.get(15)?,
            })
        },
    )
}
