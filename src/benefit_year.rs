use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, NaiveDate, NaiveDateTime};
use rusqlite::{OptionalExtension, params};

use crate::claims::ClaimState;
use crate::clinical::procedure_lifecycle::COMPLETED_STATUS;
use crate::commands::{self, CommandError, CommandRequest};
use crate::coverage::{Limit, Terms, Used};
use crate::dates::{SqlDate, SqlInstant, add_years, short_date_text};
use crate::db::Db;
use crate::ids::new_ulid;
use crate::journal::EntryState;
use crate::lists;
use crate::local_time::{self, ZoneError};
use crate::permissions::{Access, Permission};
use crate::verifications::VerificationOutcome;

const ACCOUNTS_RECEIVABLE: &str = "accounts_receivable";
const CARRIER_PAYER: &str = "carrier";
const CORRECT_ANNUAL_MAX_ACCUMULATOR: &str = "correct_annual_max_accumulator";
const ADJUSTMENT_TABLE: &str = "benefit_accumulator_adjustment";
const CLAIM_TABLE: &str = "claim";
const SUCCESS_OUTCOME: &str = "success";
const EDIT: Access = Access {
    permission: Permission::PatientEdit,
    office_id: None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccumulatorScope {
    Patient,
    Family,
}

impl AccumulatorScope {
    pub fn as_str(self) -> &'static str {
        match self {
            AccumulatorScope::Patient => "patient",
            AccumulatorScope::Family => "family",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        [AccumulatorScope::Patient, AccumulatorScope::Family]
            .into_iter()
            .find(|scope| scope.as_str() == text)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnnualMaxSource {
    Payer,
    EobCorrection,
    Practice,
}

impl AnnualMaxSource {
    pub fn as_str(self) -> &'static str {
        match self {
            AnnualMaxSource::Payer => "payer",
            AnnualMaxSource::EobCorrection => "eob_correction",
            AnnualMaxSource::Practice => "practice",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewAccumulatorCorrection<'a> {
    pub patient_id: &'a str,
    pub coverage_id: &'a str,
    pub scope: AccumulatorScope,
    pub benefit_year_start: Option<NaiveDate>,
    pub used_cents: i64,
    pub source: &'a str,
    pub note: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccumulatorCorrectionResult {
    pub adjustment_id: String,
    pub used_cents: i64,
    pub remaining_cents: i64,
    pub source: String,
}

#[derive(Debug)]
pub enum AccumulatorError {
    UnknownPatient,
    UnknownCoverage,
    BlankSource,
    NegativeUsedAmount,
    PlanHasNoAnnualMax,
    PlanHasNoFamilyMax,
    InvalidBenefitYearStart,
    Zone(ZoneError),
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for AccumulatorError {
    fn from(failure: rusqlite::Error) -> Self {
        AccumulatorError::Database(failure)
    }
}

impl From<ZoneError> for AccumulatorError {
    fn from(failure: ZoneError) -> Self {
        AccumulatorError::Zone(failure)
    }
}

impl From<AccumulatorError> for CommandError {
    fn from(failure: AccumulatorError) -> Self {
        match failure {
            AccumulatorError::Database(failure) => CommandError::Database(failure),
            AccumulatorError::Zone(failure) => failure.into(),
            other => CommandError::Accumulator(other),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AccumulatorSummary {
    pub effective_terms: Terms,
    pub used: Used,
    pub annual_max_used_cents: Option<i64>,
    pub annual_max_remaining_cents: Option<i64>,
    pub family_annual_max_cents: Option<i64>,
    pub family_annual_max_used_cents: Option<i64>,
    pub family_annual_max_remaining_cents: Option<i64>,
    pub annual_max_source: Option<AnnualMaxSource>,
    pub annual_max_source_detail: Option<String>,
}

struct Subject {
    chart_id: String,
    office_id: String,
}

struct CoveragePlanCaps {
    annual_max_kind: String,
    annual_max_cents: Option<i64>,
    family_annual_max_cents: Option<i64>,
    benefit_year_start_month: u32,
}

struct InYearVerification {
    verified_on: NaiveDate,
    recorded_at: NaiveDateTime,
    annual_max_left_cents: Option<i64>,
    deductible_left_cents: Option<i64>,
    audit_position: Option<i64>,
}

struct AdjustmentAnchor {
    recorded_at: NaiveDateTime,
    day: NaiveDate,
    used_cents: i64,
    source: String,
    audit_position: Option<i64>,
}

#[derive(Clone, Copy)]
struct AdjustmentCutoff {
    day: NaiveDate,
    recorded_at: NaiveDateTime,
    audit_position: Option<i64>,
}

struct MemberMaxState {
    used_cents: i64,
    source: AnnualMaxSource,
    source_detail: Option<String>,
    anchor_order: Option<(NaiveDateTime, i64)>,
}

struct FamilyMaxState {
    used_cents: i64,
    remaining_cents: i64,
    source: AnnualMaxSource,
    source_detail: Option<String>,
}

pub(crate) struct NoteItem {
    pub phase: i64,
    pub year_start: NaiveDate,
    pub current: bool,
    pub maximum_left_cents: Option<i64>,
}

pub fn correct_annual_max_accumulator(
    db: &Db,
    request: &CommandRequest,
    correction: &NewAccumulatorCorrection,
) -> Result<AccumulatorCorrectionResult, CommandError> {
    let adjustment_id = commands::run_refusable(
        db,
        CORRECT_ANNUAL_MAX_ACCUMULATOR,
        request,
        EDIT,
        Some(correction.patient_id),
        |db, command| write_correction(db, request, correction, command.id()),
    )?;
    Ok(read_correction_result(db, &adjustment_id)?)
}

fn write_correction(
    db: &Db,
    request: &CommandRequest,
    correction: &NewAccumulatorCorrection,
    command_id: &str,
) -> Result<String, AccumulatorError> {
    let subject = subject_of(db, correction.patient_id)?.ok_or(AccumulatorError::UnknownPatient)?;
    let caps = coverage_caps(db, &subject.chart_id, correction.coverage_id)?
        .ok_or(AccumulatorError::UnknownCoverage)?;
    let source = correction.source.trim();
    if source.is_empty() {
        return Err(AccumulatorError::BlankSource);
    }
    if correction.used_cents < 0 {
        return Err(AccumulatorError::NegativeUsedAmount);
    }
    match correction.scope {
        AccumulatorScope::Patient
            if caps.annual_max_kind != "amount" || caps.annual_max_cents.is_none() =>
        {
            return Err(AccumulatorError::PlanHasNoAnnualMax);
        }
        AccumulatorScope::Family if caps.family_annual_max_cents.is_none() => {
            return Err(AccumulatorError::PlanHasNoFamilyMax);
        }
        _ => {}
    }
    let benefit_year_start = match correction.benefit_year_start {
        Some(day) => {
            if day.day() != 1 || day.month() != caps.benefit_year_start_month {
                return Err(AccumulatorError::InvalidBenefitYearStart);
            }
            day
        }
        None => {
            let today = local_time::local_today(db, &subject.office_id)?;
            year_start(today, caps.benefit_year_start_month)
        }
    };
    let note = correction
        .note
        .map(str::trim)
        .filter(|text| !text.is_empty());
    let id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO benefit_accumulator_adjustment \
         (id, coverage_id, scope, benefit_year_start, used_cents, source, note, \
          recorded_at, recorded_by, command_id, position) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, \
                 (SELECT COALESCE(MAX(position), 0) + 1 FROM benefit_accumulator_adjustment))",
        params![
            id,
            correction.coverage_id,
            correction.scope.as_str(),
            SqlDate(benefit_year_start),
            correction.used_cents,
            source,
            note,
            SqlInstant(db.now_utc()),
            request.user_id,
            command_id,
        ],
    )?;
    commands::audit_success(
        db,
        request,
        CORRECT_ANNUAL_MAX_ACCUMULATOR,
        ADJUSTMENT_TABLE,
        &id,
        Some(correction.patient_id),
        command_id,
    )?;
    Ok(id)
}

fn read_correction_result(
    db: &Db,
    adjustment_id: &str,
) -> rusqlite::Result<AccumulatorCorrectionResult> {
    let (coverage_id, scope_text, benefit_year_start, used_cents, source): (
        String,
        String,
        NaiveDate,
        i64,
        String,
    ) = db.conn().query_row(
        "SELECT coverage_id, scope, benefit_year_start, used_cents, source \
         FROM benefit_accumulator_adjustment WHERE id = ?1",
        [adjustment_id],
        |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get::<_, SqlDate>(2)?.0,
                row.get(3)?,
                row.get(4)?,
            ))
        },
    )?;
    let scope = AccumulatorScope::parse(&scope_text).ok_or(rusqlite::Error::InvalidQuery)?;
    let (annual_max_kind, annual_max_cents, family_annual_max_cents): (
        String,
        Option<i64>,
        Option<i64>,
    ) = db.conn().query_row(
        "SELECT plan.annual_max_kind, plan.annual_max_cents, plan.family_annual_max_cents \
         FROM coverage JOIN insurance_plan plan ON plan.id = coverage.insurance_plan_id \
         WHERE coverage.id = ?1",
        [&coverage_id],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    let annual_max = match (annual_max_kind.as_str(), annual_max_cents) {
        ("amount", Some(cents)) => Limit::Amount(cents),
        ("unlimited", _) => Limit::Unlimited,
        _ => Limit::Unknown,
    };
    let terms = Terms {
        deductible: Limit::Unlimited,
        coinsurance: crate::coverage::Coinsurance::Unknown,
        annual_max,
    };
    let summary = accumulator_summary(
        db,
        &coverage_id,
        &terms,
        family_annual_max_cents,
        benefit_year_start,
        &[],
    )?;
    let remaining_cents = match scope {
        AccumulatorScope::Patient => summary.annual_max_remaining_cents.unwrap_or(0),
        AccumulatorScope::Family => summary.family_annual_max_remaining_cents.unwrap_or(0),
    };
    Ok(AccumulatorCorrectionResult {
        adjustment_id: adjustment_id.to_string(),
        used_cents,
        remaining_cents,
        source,
    })
}

fn subject_of(db: &Db, patient_id: &str) -> rusqlite::Result<Option<Subject>> {
    let Some(chart_id) = lists::office_chart_id(db, patient_id)? else {
        return Ok(None);
    };
    db.conn()
        .query_row(
            "SELECT home_office_id FROM patient WHERE id = ?1",
            [patient_id],
            |row| {
                Ok(Subject {
                    chart_id: chart_id.clone(),
                    office_id: row.get(0)?,
                })
            },
        )
        .optional()
}

fn coverage_caps(
    db: &Db,
    chart_id: &str,
    coverage_id: &str,
) -> rusqlite::Result<Option<CoveragePlanCaps>> {
    db.conn()
        .query_row(
            "SELECT plan.annual_max_kind, plan.annual_max_cents, \
                    plan.family_annual_max_cents, plan.benefit_year_start_month \
             FROM coverage \
             JOIN insurance_plan plan ON plan.id = coverage.insurance_plan_id \
             WHERE coverage.id = ?1 AND coverage.chart_id = ?2",
            [coverage_id, chart_id],
            |row| {
                Ok(CoveragePlanCaps {
                    annual_max_kind: row.get(0)?,
                    annual_max_cents: row.get(1)?,
                    family_annual_max_cents: row.get(2)?,
                    benefit_year_start_month: row.get(3)?,
                })
            },
        )
        .optional()
}

pub(crate) fn year_start(day: NaiveDate, start_month: u32) -> NaiveDate {
    let year = if day.month() >= start_month {
        day.year()
    } else {
        day.year() - 1
    };
    NaiveDate::from_ymd_opt(year, start_month, 1).unwrap_or(day)
}

pub(crate) fn accumulator_for_coverage_on(
    db: &Db,
    coverage_id: &str,
    terms: &Terms,
    family_annual_max_cents: Option<i64>,
    benefit_year_start_month: u32,
    day: NaiveDate,
) -> rusqlite::Result<AccumulatorSummary> {
    let start = year_start(day, benefit_year_start_month);
    accumulator_summary(db, coverage_id, terms, family_annual_max_cents, start, &[])
}

pub(crate) fn effective_used_before(
    db: &Db,
    coverage_id: &str,
    terms: &Terms,
    family_annual_max_cents: Option<i64>,
    year_start: NaiveDate,
    excluding: &[&str],
) -> rusqlite::Result<(Terms, Used)> {
    let summary = accumulator_summary(
        db,
        coverage_id,
        terms,
        family_annual_max_cents,
        year_start,
        excluding,
    )?;
    Ok((summary.effective_terms, summary.used))
}

pub(crate) fn effective_used_in_year(
    db: &Db,
    coverage_id: &str,
    terms: &Terms,
    family_annual_max_cents: Option<i64>,
    year_start: NaiveDate,
) -> rusqlite::Result<(Terms, Used)> {
    effective_used_before(
        db,
        coverage_id,
        terms,
        family_annual_max_cents,
        year_start,
        &[],
    )
}

pub(crate) fn accumulator_summary(
    db: &Db,
    coverage_id: &str,
    terms: &Terms,
    family_annual_max_cents: Option<i64>,
    year_start: NaiveDate,
    excluding: &[&str],
) -> rusqlite::Result<AccumulatorSummary> {
    let year_end = add_years(year_start, 1);
    let verified = in_year_verifications(db, coverage_id, year_start, year_end)?;
    let deductible_cents = deductible_used(
        db,
        coverage_id,
        terms,
        &verified,
        year_start,
        year_end,
        excluding,
    )?;
    let ind_cap = match terms.annual_max {
        Limit::Amount(cap) => Some(cap),
        Limit::Unlimited | Limit::Unknown => None,
    };
    let individual = if ind_cap.is_some() || family_annual_max_cents.is_some() {
        Some(member_max_state(
            db,
            coverage_id,
            ind_cap,
            Some(&verified),
            year_start,
            year_end,
            excluding,
        )?)
    } else {
        None
    };
    let (annual_max_used_cents, annual_max_remaining_cents) = match (ind_cap, &individual) {
        (Some(cap), Some(state)) => (
            Some(state.used_cents),
            Some((cap - state.used_cents).max(0)),
        ),
        _ => (None, None),
    };
    let family = match family_annual_max_cents {
        Some(fam_cap) => Some(family_max_state(
            db,
            coverage_id,
            ind_cap,
            fam_cap,
            individual.as_ref(),
            year_start,
            year_end,
            excluding,
        )?),
        None => None,
    };
    let (family_annual_max_used_cents, family_annual_max_remaining_cents) = match &family {
        Some(state) => (Some(state.used_cents), Some(state.remaining_cents)),
        None => (None, None),
    };
    let (effective_terms, maximum_cents, annual_max_source, annual_max_source_detail) =
        combine_limits(terms, family_annual_max_cents, individual, family);
    Ok(AccumulatorSummary {
        effective_terms,
        used: Used {
            deductible_cents,
            maximum_cents,
        },
        annual_max_used_cents,
        annual_max_remaining_cents,
        family_annual_max_cents,
        family_annual_max_used_cents,
        family_annual_max_remaining_cents,
        annual_max_source,
        annual_max_source_detail,
    })
}

fn combine_limits(
    terms: &Terms,
    family_annual_max_cents: Option<i64>,
    individual: Option<MemberMaxState>,
    family: Option<FamilyMaxState>,
) -> (Terms, i64, Option<AnnualMaxSource>, Option<String>) {
    match (
        terms.annual_max,
        family_annual_max_cents,
        individual,
        family,
    ) {
        (Limit::Amount(ind_cap), Some(_), Some(ind), Some(fam)) => {
            let ind_rem = (ind_cap - ind.used_cents).max(0);
            let effective_rem = ind_rem.min(fam.remaining_cents);
            let (source, detail) = if fam.remaining_cents < ind_rem {
                (Some(fam.source), fam.source_detail)
            } else {
                (Some(ind.source), ind.source_detail)
            };
            (*terms, ind_cap - effective_rem, source, detail)
        }
        (Limit::Amount(ind_cap), None, Some(ind), _) => {
            let ind_rem = (ind_cap - ind.used_cents).max(0);
            (
                *terms,
                ind_cap - ind_rem,
                Some(ind.source),
                ind.source_detail,
            )
        }
        (Limit::Unlimited, Some(fam_cap), _, Some(fam)) => (
            Terms {
                annual_max: Limit::Amount(fam_cap),
                ..*terms
            },
            fam_cap - fam.remaining_cents,
            Some(fam.source),
            fam.source_detail,
        ),
        _ => (*terms, 0, None, None),
    }
}

fn deductible_used(
    db: &Db,
    coverage_id: &str,
    terms: &Terms,
    verified: &[InYearVerification],
    year_start: NaiveDate,
    year_end: NaiveDate,
    excluding: &[&str],
) -> rusqlite::Result<i64> {
    let Limit::Amount(cap) = terms.deductible else {
        return Ok(0);
    };
    let deductible_left = verified.iter().find_map(|verification| {
        let left = verification.deductible_left_cents?;
        Some((verification.verified_on, left))
    });
    let ded_from = deductible_left.map_or(year_start, |(verified_on, _)| verified_on);
    let ded_taken = claim_totals_from(db, coverage_id, ded_from, year_end, None, excluding)?.1;
    Ok(match deductible_left {
        Some((_, left)) => cap - (left - ded_taken).clamp(0, cap),
        None => ded_taken.clamp(0, cap),
    })
}

fn member_max_state(
    db: &Db,
    coverage_id: &str,
    annual_max_cap: Option<i64>,
    cached_verifications: Option<&[InYearVerification]>,
    year_start: NaiveDate,
    year_end: NaiveDate,
    excluding: &[&str],
) -> rusqlite::Result<MemberMaxState> {
    let adjustment = latest_patient_adjustment(db, coverage_id, year_start)?;
    let loaded_verifications;
    let verifications = match cached_verifications {
        Some(list) => list,
        None => {
            loaded_verifications = in_year_verifications(db, coverage_id, year_start, year_end)?;
            &loaded_verifications
        }
    };
    let verification = annual_max_cap.and_then(|_| {
        verifications.iter().find_map(|entry| {
            let left = entry.annual_max_left_cents?;
            Some((
                entry.verified_on,
                entry.recorded_at,
                left,
                entry.audit_position,
            ))
        })
    });
    match (annual_max_cap, adjustment, verification) {
        (Some(cap), Some(adj), Some((verified_on, ver_at, ver_left, ver_audit))) => {
            let ver_newer = ver_at > adj.recorded_at
                || (ver_at == adj.recorded_at && ver_audit > adj.audit_position);
            if ver_newer {
                let paid =
                    claim_totals_from(db, coverage_id, verified_on, year_end, None, excluding)?.0;
                Ok(MemberMaxState {
                    used_cents: cap - (ver_left - paid).clamp(0, cap),
                    source: AnnualMaxSource::Payer,
                    source_detail: None,
                    anchor_order: Some((ver_at, ver_audit.unwrap_or(0))),
                })
            } else {
                let cutoff = AdjustmentCutoff {
                    day: adj.day,
                    recorded_at: adj.recorded_at,
                    audit_position: adj.audit_position,
                };
                let paid =
                    claim_totals_from(db, coverage_id, adj.day, year_end, Some(cutoff), excluding)?
                        .0;
                Ok(MemberMaxState {
                    used_cents: adj.used_cents + paid,
                    source: AnnualMaxSource::EobCorrection,
                    source_detail: Some(adj.source),
                    anchor_order: Some((adj.recorded_at, adj.audit_position.unwrap_or(0))),
                })
            }
        }
        (_, Some(adj), None) | (None, Some(adj), Some(_)) => {
            let cutoff = AdjustmentCutoff {
                day: adj.day,
                recorded_at: adj.recorded_at,
                audit_position: adj.audit_position,
            };
            let paid =
                claim_totals_from(db, coverage_id, adj.day, year_end, Some(cutoff), excluding)?.0;
            Ok(MemberMaxState {
                used_cents: adj.used_cents + paid,
                source: AnnualMaxSource::EobCorrection,
                source_detail: Some(adj.source),
                anchor_order: Some((adj.recorded_at, adj.audit_position.unwrap_or(0))),
            })
        }
        (Some(cap), None, Some((verified_on, ver_at, ver_left, ver_audit))) => {
            let paid =
                claim_totals_from(db, coverage_id, verified_on, year_end, None, excluding)?.0;
            Ok(MemberMaxState {
                used_cents: cap - (ver_left - paid).clamp(0, cap),
                source: AnnualMaxSource::Payer,
                source_detail: None,
                anchor_order: Some((ver_at, ver_audit.unwrap_or(0))),
            })
        }
        (_, None, _) => {
            let paid = claim_totals_from(db, coverage_id, year_start, year_end, None, excluding)?.0;
            Ok(MemberMaxState {
                used_cents: paid,
                source: AnnualMaxSource::Practice,
                source_detail: None,
                anchor_order: None,
            })
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn family_max_state(
    db: &Db,
    coverage_id: &str,
    ind_cap: Option<i64>,
    fam_cap: i64,
    current_member: Option<&MemberMaxState>,
    year_start: NaiveDate,
    year_end: NaiveDate,
    excluding: &[&str],
) -> rusqlite::Result<FamilyMaxState> {
    let family_ids = family_coverages(db, coverage_id)?;
    if let Some(adj) = latest_family_adjustment(db, coverage_id, year_start)? {
        let cutoff = AdjustmentCutoff {
            day: adj.day,
            recorded_at: adj.recorded_at,
            audit_position: adj.audit_position,
        };
        let mut subsequent = 0;
        for member_id in &family_ids {
            subsequent +=
                claim_totals_from(db, member_id, adj.day, year_end, Some(cutoff), excluding)?.0;
        }
        let used_cents = adj.used_cents + subsequent;
        return Ok(FamilyMaxState {
            used_cents,
            remaining_cents: (fam_cap - used_cents).max(0),
            source: AnnualMaxSource::EobCorrection,
            source_detail: Some(adj.source),
        });
    }
    let mut used_cents = 0;
    let mut source = AnnualMaxSource::Practice;
    let mut source_detail: Option<String> = None;
    let mut newest_anchor: Option<(NaiveDateTime, i64)> = None;
    for member_id in &family_ids {
        let owned;
        let state = if member_id == coverage_id {
            match current_member {
                Some(existing) => existing,
                None => {
                    owned = member_max_state(
                        db, member_id, ind_cap, None, year_start, year_end, excluding,
                    )?;
                    &owned
                }
            }
        } else {
            owned = member_max_state(
                db, member_id, ind_cap, None, year_start, year_end, excluding,
            )?;
            &owned
        };
        used_cents += state.used_cents;
        if state.source != AnnualMaxSource::Practice {
            let take = match (newest_anchor, state.anchor_order) {
                (None, _) => true,
                (Some(prev), Some(curr)) => curr > prev,
                (Some(_), None) => false,
            };
            if take {
                source = state.source;
                source_detail = state.source_detail.clone();
                newest_anchor = state.anchor_order;
            }
        }
    }
    Ok(FamilyMaxState {
        used_cents,
        remaining_cents: (fam_cap - used_cents).max(0),
        source,
        source_detail,
    })
}

fn family_coverages(db: &Db, coverage_id: &str) -> rusqlite::Result<Vec<String>> {
    db.conn()
        .prepare(
            "SELECT member.id \
             FROM coverage target \
             JOIN coverage member \
               ON member.subscriber_person_id = target.subscriber_person_id \
              AND member.insurance_plan_id = target.insurance_plan_id \
             WHERE target.id = ?1 \
             ORDER BY member.id",
        )?
        .query_map([coverage_id], |row| row.get(0))?
        .collect()
}

fn coverage_office_id(db: &Db, coverage_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT patient.home_office_id \
             FROM coverage \
             JOIN chart ON chart.id = coverage.chart_id \
             JOIN patient ON patient.id = chart.patient_id \
             WHERE coverage.id = ?1",
            [coverage_id],
            |row| row.get(0),
        )
        .optional()
}

fn adjustment_local_day(
    db: &Db,
    coverage_id: &str,
    recorded_at: NaiveDateTime,
) -> rusqlite::Result<NaiveDate> {
    if let Some(office_id) = coverage_office_id(db, coverage_id)?
        && let Ok(day) = local_time::local_date_at(db, &office_id, recorded_at)
    {
        return Ok(day);
    }
    Ok(recorded_at.date())
}

fn latest_patient_adjustment(
    db: &Db,
    coverage_id: &str,
    year_start: NaiveDate,
) -> rusqlite::Result<Option<AdjustmentAnchor>> {
    let found: Option<(String, NaiveDateTime, i64, String, Option<i64>)> = db
        .conn()
        .query_row(
            "SELECT adj.coverage_id, adj.recorded_at, adj.used_cents, adj.source, \
                    (SELECT MAX(audit.position) FROM audit_event audit \
                     WHERE audit.command_id = adj.command_id AND audit.outcome = ?4) \
             FROM benefit_accumulator_adjustment adj \
             WHERE adj.coverage_id = ?1 AND adj.scope = ?2 AND adj.benefit_year_start = ?3 \
             ORDER BY adj.recorded_at DESC, adj.position DESC \
             LIMIT 1",
            params![
                coverage_id,
                AccumulatorScope::Patient.as_str(),
                SqlDate(year_start),
                SUCCESS_OUTCOME,
            ],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get::<_, SqlInstant>(1)?.0,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .optional()?;
    found
        .map(
            |(cov_id, recorded_at, used_cents, source, audit_position)| {
                Ok(AdjustmentAnchor {
                    day: adjustment_local_day(db, &cov_id, recorded_at)?,
                    recorded_at,
                    used_cents,
                    source,
                    audit_position,
                })
            },
        )
        .transpose()
}

fn latest_family_adjustment(
    db: &Db,
    coverage_id: &str,
    year_start: NaiveDate,
) -> rusqlite::Result<Option<AdjustmentAnchor>> {
    let found: Option<(String, NaiveDateTime, i64, String, Option<i64>)> = db
        .conn()
        .query_row(
            "SELECT adj.coverage_id, adj.recorded_at, adj.used_cents, adj.source, \
                    (SELECT MAX(audit.position) FROM audit_event audit \
                     WHERE audit.command_id = adj.command_id AND audit.outcome = ?4) \
             FROM coverage target \
             JOIN coverage member \
               ON member.subscriber_person_id = target.subscriber_person_id \
              AND member.insurance_plan_id = target.insurance_plan_id \
             JOIN benefit_accumulator_adjustment adj \
               ON adj.coverage_id = member.id \
              AND adj.scope = ?2 \
              AND adj.benefit_year_start = ?3 \
             WHERE target.id = ?1 \
             ORDER BY adj.recorded_at DESC, adj.position DESC \
             LIMIT 1",
            params![
                coverage_id,
                AccumulatorScope::Family.as_str(),
                SqlDate(year_start),
                SUCCESS_OUTCOME,
            ],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get::<_, SqlInstant>(1)?.0,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .optional()?;
    found
        .map(
            |(cov_id, recorded_at, used_cents, source, audit_position)| {
                Ok(AdjustmentAnchor {
                    day: adjustment_local_day(db, &cov_id, recorded_at)?,
                    recorded_at,
                    used_cents,
                    source,
                    audit_position,
                })
            },
        )
        .transpose()
}

fn in_year_verifications(
    db: &Db,
    coverage_id: &str,
    year_start: NaiveDate,
    year_end: NaiveDate,
) -> rusqlite::Result<Vec<InYearVerification>> {
    db.conn()
        .prepare(
            "SELECT v.verified_on, v.recorded_at, v.annual_max_remaining_cents, \
                    v.deductible_remaining_cents, \
                    (SELECT MAX(audit.position) FROM audit_event audit \
                     WHERE audit.command_id = v.command_id AND audit.outcome = ?5) \
             FROM coverage_verification v \
             WHERE v.coverage_id = ?1 AND v.outcome = ?2 \
               AND v.verified_on >= ?3 AND v.verified_on < ?4 \
             ORDER BY v.verified_on DESC, v.position DESC",
        )?
        .query_map(
            params![
                coverage_id,
                VerificationOutcome::BenefitsConfirmed.as_str(),
                SqlDate(year_start),
                SqlDate(year_end),
                SUCCESS_OUTCOME,
            ],
            |row| {
                Ok(InYearVerification {
                    verified_on: row.get::<_, SqlDate>(0)?.0,
                    recorded_at: row.get::<_, SqlInstant>(1)?.0,
                    annual_max_left_cents: row.get(2)?,
                    deductible_left_cents: row.get(3)?,
                    audit_position: row.get(4)?,
                })
            },
        )?
        .collect()
}

struct ProcedureClaimMoney {
    procedure_id: String,
    counted_cents: i64,
    deductible_cents: i64,
    on_a_closed_claim: bool,
}

fn claim_totals_from(
    db: &Db,
    coverage_id: &str,
    first_day: NaiveDate,
    year_end: NaiveDate,
    cutoff: Option<AdjustmentCutoff>,
    excluding: &[&str],
) -> rusqlite::Result<(i64, i64)> {
    Ok(
        claim_money_by_procedure(db, coverage_id, first_day, year_end, cutoff)?
            .iter()
            .filter(|money| !excluding.contains(&money.procedure_id.as_str()))
            .fold((0, 0), |(paid, deductible), money| {
                (
                    paid + money.counted_cents,
                    deductible + money.deductible_cents,
                )
            }),
    )
}

pub(crate) fn procedures_settled_by_claims(
    db: &Db,
    coverage_id: &str,
    year_start: NaiveDate,
) -> rusqlite::Result<BTreeSet<String>> {
    let year_end = add_years(year_start, 1);
    Ok(
        claim_money_by_procedure(db, coverage_id, year_start, year_end, None)?
            .into_iter()
            .filter(|money| {
                money.counted_cents > 0 || money.deductible_cents > 0 || money.on_a_closed_claim
            })
            .map(|money| money.procedure_id)
            .collect(),
    )
}

fn claim_money_by_procedure(
    db: &Db,
    coverage_id: &str,
    first_day: NaiveDate,
    year_end: NaiveDate,
    cutoff: Option<AdjustmentCutoff>,
) -> rusqlite::Result<Vec<ProcedureClaimMoney>> {
    let has_cutoff: i64 = i64::from(cutoff.is_some());
    let cutoff_day = cutoff.map(|value| SqlDate(value.day));
    let cutoff_instant = cutoff.map(|value| SqlInstant(value.recorded_at));
    let cutoff_audit = cutoff.and_then(|value| value.audit_position);
    db.conn()
        .prepare(
            "SELECT procedure_id, MAX(net_paid, expected), deductible, closed \
             FROM (SELECT procedure_id, \
                     SUM(line_net_paid) AS net_paid, \
                     MAX(CASE WHEN payer_allowed_cents IS NULL \
                                   AND status IN (?3, ?4, ?5) \
                                   AND pending_counts = 1 \
                              THEN COALESCE(expected_cents, 0) \
                              ELSE 0 END) AS expected, \
                     MAX(CASE WHEN (payer_allowed_cents IS NULL AND status IN (?3, ?4, ?5) AND pending_counts = 1) \
                                   OR line_net_paid > 0 \
                                   OR (payer_allowed_cents IS NOT NULL AND paid_cents = 0) \
                              THEN COALESCE(expected_deductible_cents, 0) \
                              ELSE 0 END) AS deductible, \
                     MAX(status = ?10) AS closed \
                   FROM (SELECT line.procedure_id AS procedure_id, \
                           claim.status AS status, \
                           line.payer_allowed_cents AS payer_allowed_cents, \
                           line.paid_cents AS paid_cents, \
                           line.expected_cents AS expected_cents, \
                           line.expected_deductible_cents AS expected_deductible_cents, \
                           CASE WHEN ?12 = 0 OR procedure.service_date > ?13 \
                                     OR COALESCE((SELECT MAX(audit.occurred_at) \
                                                  FROM audit_event audit \
                                                  WHERE audit.target_table = ?16 \
                                                    AND audit.target_id = claim.id \
                                                    AND audit.outcome = ?17), '') > ?14 \
                                     OR (COALESCE((SELECT MAX(audit.occurred_at) \
                                                   FROM audit_event audit \
                                                   WHERE audit.target_table = ?16 \
                                                     AND audit.target_id = claim.id \
                                                     AND audit.outcome = ?17), '') = ?14 \
                                         AND ?15 IS NOT NULL \
                                         AND COALESCE((SELECT MAX(audit.position) \
                                                       FROM audit_event audit \
                                                       WHERE audit.target_table = ?16 \
                                                         AND audit.target_id = claim.id \
                                                         AND audit.outcome = ?17), 0) > ?15) \
                                THEN 1 ELSE 0 END AS pending_counts, \
                           COALESCE((SELECT SUM(paid.credit_cents) \
                                     FROM journal_line paid \
                                     JOIN journal_entry entry ON entry.id = paid.entry_id \
                                                             AND entry.state = ?7 \
                                     JOIN account ON account.id = paid.account_id \
                                                  AND account.role = ?8 \
                                     JOIN allocation ON allocation.command_id = entry.command_id \
                                                    AND allocation.procedure_id = paid.procedure_id \
                                                    AND allocation.reversed_by_command_id IS NULL \
                                     JOIN receipt ON receipt.id = allocation.receipt_id \
                                                 AND receipt.payer_kind = ?9 \
                                     WHERE paid.claim_id = line.claim_id \
                                       AND paid.procedure_id = line.procedure_id \
                                       AND paid.credit_cents > 0 \
                                       AND (?12 = 0 OR procedure.service_date > ?13 \
                                            OR entry.entered_at > ?14 \
                                            OR (entry.entered_at = ?14 \
                                                AND ?15 IS NOT NULL \
                                                AND COALESCE((SELECT MAX(audit.position) \
                                                              FROM audit_event audit \
                                                              WHERE audit.command_id = entry.command_id \
                                                                AND audit.outcome = ?17), 0) > ?15))), 0) \
                           - COALESCE((SELECT SUM(recoupment.amount_cents) \
                                       FROM recoupment \
                                       WHERE recoupment.claim_id = line.claim_id \
                                         AND recoupment.procedure_id = line.procedure_id \
                                         AND (?12 = 0 OR procedure.service_date > ?13 \
                                              OR COALESCE((SELECT MAX(audit.occurred_at) \
                                                           FROM audit_event audit \
                                                           WHERE audit.command_id = recoupment.command_id \
                                                             AND audit.outcome = ?17), '') > ?14 \
                                              OR (COALESCE((SELECT MAX(audit.occurred_at) \
                                                            FROM audit_event audit \
                                                            WHERE audit.command_id = recoupment.command_id \
                                                              AND audit.outcome = ?17), '') = ?14 \
                                                  AND ?15 IS NOT NULL \
                                                  AND COALESCE((SELECT MAX(audit.position) \
                                                                FROM audit_event audit \
                                                                WHERE audit.command_id = recoupment.command_id \
                                                                  AND audit.outcome = ?17), 0) > ?15))), 0) \
                               AS line_net_paid \
                         FROM claim_line line \
                         JOIN claim ON claim.id = line.claim_id \
                         JOIN procedure ON procedure.id = line.procedure_id \
                         WHERE claim.coverage_id = ?1 \
                           AND procedure.service_date >= ?2 AND procedure.service_date < ?11 \
                           AND procedure.status = ?6) \
                   GROUP BY procedure_id)",
        )?
        .query_map(
            params![
                coverage_id,
                SqlDate(first_day),
                ClaimState::Created.as_str(),
                ClaimState::Submitted.as_str(),
                ClaimState::Acknowledged.as_str(),
                COMPLETED_STATUS,
                EntryState::Standing.as_str(),
                ACCOUNTS_RECEIVABLE,
                CARRIER_PAYER,
                ClaimState::Closed.as_str(),
                SqlDate(year_end),
                has_cutoff,
                cutoff_day,
                cutoff_instant,
                cutoff_audit,
                CLAIM_TABLE,
                SUCCESS_OUTCOME,
            ],
            |row| {
                Ok(ProcedureClaimMoney {
                    procedure_id: row.get(0)?,
                    counted_cents: row.get(1)?,
                    deductible_cents: row.get(2)?,
                    on_a_closed_claim: row.get(3)?,
                })
            },
        )?
        .collect()
}

pub(crate) fn maximum_left_at_start(terms: &Terms, used: Used) -> Option<i64> {
    match terms.annual_max {
        Limit::Amount(cap) => Some((cap - used.maximum_cents).max(0)),
        Limit::Unlimited | Limit::Unknown => None,
    }
}

pub(crate) fn max_note(items: &[NoteItem]) -> Option<String> {
    let mut sentences: Vec<String> = Vec::new();
    sentences.extend(runs_out_sentence(items));
    sentences.extend(later_year_sentences(items));
    (!sentences.is_empty()).then(|| sentences.join(" "))
}

fn runs_out_sentence(items: &[NoteItem]) -> Option<String> {
    let in_year: Vec<&NoteItem> = items.iter().filter(|item| item.current).collect();
    let running_out = in_year
        .iter()
        .find(|item| item.maximum_left_cents == Some(0))?;
    let exhausted = running_out.phase;
    let mut later: Vec<i64> = in_year
        .iter()
        .map(|item| item.phase)
        .filter(|phase| *phase > exhausted)
        .collect();
    later.dedup();
    let mut sentence = format!("The annual maximum runs out in phase {exhausted}.");
    if !later.is_empty() {
        sentence.push_str(&format!(
            " {} {} estimated with no insurance payment until the benefit year renews on {}.",
            phase_label(&later),
            verb(&later),
            short_date_text(add_years(running_out.year_start, 1))
        ));
    }
    Some(sentence)
}

fn later_year_sentences(items: &[NoteItem]) -> Vec<String> {
    let mut by_year: BTreeMap<NaiveDate, Vec<i64>> = BTreeMap::new();
    for item in items {
        if !item.current && item.maximum_left_cents.is_some() {
            let phases = by_year.entry(item.year_start).or_default();
            if !phases.contains(&item.phase) {
                phases.push(item.phase);
            }
        }
    }
    by_year
        .into_iter()
        .map(|(year_start, phases)| {
            format!(
                "{} {} targeted after {} and {} estimated against that benefit year's maximum.",
                phase_label(&phases),
                verb(&phases),
                short_date_text(year_start),
                verb(&phases)
            )
        })
        .collect()
}

fn phase_label(phases: &[i64]) -> String {
    match phases {
        [only] => format!("Phase {only}"),
        [head @ .., last] => {
            let head: Vec<String> = head.iter().map(i64::to_string).collect();
            format!("Phases {} and {last}", head.join(", "))
        }
        [] => String::new(),
    }
}

fn verb(phases: &[i64]) -> &'static str {
    if phases.len() == 1 { "is" } else { "are" }
}
