use std::collections::HashMap;
use std::collections::HashSet;

use super::ADJUDICATED_EVENT;
use super::CONTRACTUAL_WRITE_OFF;
use super::CREATED_EVENT;
use super::ClaimError;
use super::ClaimEvent;
use super::ClaimKind;
use super::ClaimLineProjection;
use super::ClaimProjection;
use super::ClaimState;
use super::DENIED_EVENT;
use super::HeldPayment;
use super::PayerRefusal;
use super::REJECTED_EVENT;
use super::allowed_actions;
use super::eob::has_open_amount;
use super::scrub;
use super::scrub::Problem;
use super::stored::current_payload;
use super::stored::load_claim;
use super::stored::office_chart_of;
use super::stored::read_state;
use crate::chart_events;
use crate::chart_events::StreamType;
use crate::clinical::procedure_lifecycle::COMPLETED_STATUS;
use crate::coverage::{self, Basis, Computed, PayerAmounts, UnknownReason};
use crate::dates::SqlDate;
use crate::dates::parse_instant;
use crate::db::Db;
use crate::fee_catalog::provider_is_in_network;

use crate::journal::EntryState;
use crate::local_time;
use crate::predeterminations::{self, ApprovedPredeterminationTarget};
use crate::receipts::ReceiptError;
use crate::registration::{CoverageOrdinal, PlanKind};
use chrono::NaiveDate;
use rusqlite::OptionalExtension;
use rusqlite::params;
use serde::Serialize;
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "ClaimActionPayload")]
pub enum ClaimAction {
    Submit,
    Attach,
    Reject,
    Deny,
    PostEob,
    Replace,
    Close,
    Discard,
    UnpostPayment,
}

impl ClaimAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Submit => "submit",
            Self::Attach => "attach",
            Self::Reject => "reject",
            Self::Deny => "deny",
            Self::PostEob => "post_eob",
            Self::Replace => "replace",
            Self::Close => "close",
            Self::Discard => "discard",
            Self::UnpostPayment => "unpost_payment",
        }
    }

    pub fn of(event: ClaimEvent) -> Option<Self> {
        match event {
            ClaimEvent::Submitted => Some(Self::Submit),
            ClaimEvent::Revised => Some(Self::Attach),
            ClaimEvent::Rejected => Some(Self::Reject),
            ClaimEvent::Denied => Some(Self::Deny),
            ClaimEvent::Adjudicated => Some(Self::PostEob),
            ClaimEvent::Replaced => Some(Self::Replace),
            ClaimEvent::Closed => Some(Self::Close),
            ClaimEvent::Discarded => Some(Self::Discard),
            ClaimEvent::Created | ClaimEvent::Acknowledged => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimCoverage {
    pub coverage_id: String,
    pub ordinal: String,
    pub carrier: String,
    pub plan: String,
    pub plan_kind: PlanKind,
    pub member_id: Option<String>,
    pub group_number: Option<String>,
    pub effective_from: NaiveDate,
    pub effective_to: Option<NaiveDate>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnclaimedProcedure {
    pub procedure_id: String,
    pub code: String,
    pub tooth: Option<String>,
    pub surfaces: Option<String>,
    pub region: Option<String>,
    pub provider: String,
    pub fee_cents: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnclaimedDay {
    pub service_date: NaiveDate,
    pub procedures: Vec<UnclaimedProcedure>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimBilling {
    pub billing_npi: Option<String>,
    pub tax_id: Option<String>,
    pub place_of_service: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimIdentifiers {
    pub member_id: Option<String>,
    pub group_number: Option<String>,
    pub subscriber: String,
    pub relationship: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimEobLine {
    pub allowed_cents: i64,
    pub write_off_cents: i64,
    pub paid_cents: i64,
    pub patient_cents: i64,
    pub reason_codes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimCardLine {
    pub line_number: i64,
    pub procedure_id: String,
    pub code: String,
    pub service_date: NaiveDate,
    pub tooth: Option<String>,
    pub surfaces: Option<String>,
    pub region: Option<String>,
    pub provider: String,
    pub npi: Option<String>,
    pub fee_cents: i64,
    pub allowed_cents: i64,
    pub in_network: bool,
    pub billed_cents: Option<i64>,
    pub held_write_off_cents: Option<i64>,
    pub expected_cents: Option<i64>,
    pub expected_basis: Basis,
    pub open_cents: i64,
    pub recoupable_cents: i64,
    pub eob: Option<ClaimEobLine>,
    pub clinical_warning: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachableDocument {
    pub document_id: String,
    pub kind: String,
    pub teeth: Vec<String>,
    pub procedure_code: Option<String>,
    pub acquired_on: Option<NaiveDate>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimAttachment {
    pub document_id: String,
    pub kind: String,
    pub teeth: Vec<String>,
    pub acquired_on: Option<NaiveDate>,
    pub sent: bool,
    pub sent_at: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PredeterminationMismatchField {
    Code,
    Tooth,
    Fee,
}

impl PredeterminationMismatchField {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Code => "code",
            Self::Tooth => "tooth",
            Self::Fee => "fee",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PredeterminationMismatch {
    pub procedure_id: String,
    pub field: PredeterminationMismatchField,
    pub approved: String,
    pub completed: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimCard {
    pub claim_id: String,
    pub claim_kind: ClaimKind,
    pub status: String,
    pub coverage_ordinal: CoverageOrdinal,
    pub carrier: String,
    pub plan: String,
    pub submitted_at: Option<String>,
    pub fee_cents: i64,
    pub allowed_cents: i64,
    pub billing: ClaimBilling,
    pub identifiers: ClaimIdentifiers,
    pub lines: Vec<ClaimCardLine>,
    pub problems: Vec<Problem>,
    pub refusal: Option<PayerRefusal>,
    pub allowed_actions: Vec<ClaimAction>,
    pub follows_claim_id: Option<String>,
    pub replaces_claim_id: Option<String>,
    pub next_carrier: Option<String>,
    pub held_write_off_cents: i64,
    pub refused_on: Option<NaiveDate>,
    pub attachments: Vec<ClaimAttachment>,
    pub held_payments: Vec<HeldPayment>,
    pub predetermination_id: Option<String>,
    pub predetermination_number: Option<String>,
    pub predetermination_warnings: Vec<PredeterminationMismatch>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedClaimCard {
    pub id: String,
    pub source_system: String,
    pub source_claim_id: String,
    pub carrier_name: String,
    pub service_date: NaiveDate,
    pub submitted_on: Option<NaiveDate>,
    pub status: String,
    pub billed_cents: i64,
    pub paid_cents: i64,
    pub patient_cents: i64,
    pub note: Option<String>,
    pub imported_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatientClaims {
    pub coverages: Vec<ClaimCoverage>,
    pub unclaimed: Vec<UnclaimedDay>,
    pub claims: Vec<ClaimCard>,
    pub historical_claims: Vec<ImportedClaimCard>,
}

pub(super) fn attachable_of(
    db: &Db,
    patient_id: &str,
) -> Result<Vec<AttachableDocument>, ClaimError> {
    let chart_id = office_chart_of(db, patient_id)?.ok_or(ClaimError::UnknownPatient)?;
    let created = chart_events::creating_event_join("created", StreamType::Document, "document.id");
    let mut statement = db.conn().prepare(&format!(
        "SELECT document.id, document.kind, document.teeth, procedurecode.code, document.acquired_on \
         FROM document {created} \
         LEFT JOIN procedure ON procedure.id = document.procedure_id \
         LEFT JOIN procedurecode ON procedurecode.id = procedure.procedure_code_id \
         WHERE document.chart_id = ?1 AND document.status = ?2 \
         ORDER BY created.position DESC"
    ))?;
    let rows = statement
        .query_map(params![chart_id, super::REGISTERED_STATUS], |row| {
            let acquired_on: Option<SqlDate> = row.get(4)?;
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                acquired_on.map(|day| day.0),
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(|(document_id, kind, teeth, procedure_code, acquired_on)| {
            Ok(AttachableDocument {
                document_id,
                kind,
                teeth: crate::documents::teeth_in(db, &teeth, "$")?,
                procedure_code,
                acquired_on,
            })
        })
        .collect()
}

pub(super) fn claims_of(
    db: &Db,
    user_id: &str,
    patient_id: &str,
) -> Result<PatientClaims, ClaimError> {
    let chart_id = office_chart_of(db, patient_id)?.ok_or(ClaimError::UnknownPatient)?;
    Ok(PatientClaims {
        coverages: coverages_not_ended(db, patient_id, &chart_id)?,
        unclaimed: unclaimed_by_day(db, &chart_id)?,
        claims: claim_cards(db, user_id, &chart_id)?,
        historical_claims: historical_claim_cards(db, patient_id)?,
    })
}

fn historical_claim_cards(db: &Db, patient_id: &str) -> rusqlite::Result<Vec<ImportedClaimCard>> {
    let patients = crate::patient_merge::merged_patient_ids_expr("patient_id");
    let mut statement = db.conn().prepare(&format!(
        "SELECT id, source_system, source_claim_id, carrier_name, service_date, submitted_on, \
                status, billed_cents, paid_cents, patient_cents, note, imported_at \
         FROM imported_claim \
         WHERE {patients} \
         ORDER BY service_date DESC, id DESC"
    ))?;
    statement
        .query_map([patient_id], |row| {
            let service_date: SqlDate = row.get(4)?;
            let submitted_on: Option<SqlDate> = row.get(5)?;
            Ok(ImportedClaimCard {
                id: row.get(0)?,
                source_system: row.get(1)?,
                source_claim_id: row.get(2)?,
                carrier_name: row.get(3)?,
                service_date: service_date.0,
                submitted_on: submitted_on.map(|date| date.0),
                status: row.get(6)?,
                billed_cents: row.get(7)?,
                paid_cents: row.get(8)?,
                patient_cents: row.get(9)?,
                note: row.get(10)?,
                imported_at: row.get(11)?,
            })
        })?
        .collect()
}

fn coverages_not_ended(
    db: &Db,
    patient_id: &str,
    chart_id: &str,
) -> Result<Vec<ClaimCoverage>, ClaimError> {
    let home_office_id: String = db.conn().query_row(
        "SELECT home_office_id FROM patient WHERE id = ?1",
        [patient_id],
        |row| row.get(0),
    )?;
    let today = local_time::local_today(db, &home_office_id).map_err(ReceiptError::Zone)?;
    let mut statement = db.conn().prepare(
        "SELECT coverage.id, coverage.ordinal, carrier.name, plan.name, coverage.member_id, \
                coverage.group_number, coverage.effective_from, coverage.effective_to, \
                plan.plan_kind \
         FROM coverage JOIN insurance_plan plan ON plan.id = coverage.insurance_plan_id \
         JOIN carrier ON carrier.id = plan.carrier_id \
         WHERE coverage.chart_id = ?1 \
           AND coverage.effective_from <= ?2 \
           AND (coverage.effective_to IS NULL OR coverage.effective_to > ?2) \
         ORDER BY coverage.ordinal, coverage.effective_from, coverage.id",
    )?;
    let coverages = statement
        .query_map(params![chart_id, SqlDate(today)], |row| {
            let effective_from: SqlDate = row.get(6)?;
            let effective_to: Option<SqlDate> = row.get(7)?;
            let plan_kind: String = row.get(8)?;
            Ok(ClaimCoverage {
                coverage_id: row.get(0)?,
                ordinal: row.get(1)?,
                carrier: row.get(2)?,
                plan: row.get(3)?,
                plan_kind: PlanKind::parse(&plan_kind).ok_or(rusqlite::Error::InvalidQuery)?,
                member_id: row.get(4)?,
                group_number: row.get(5)?,
                effective_from: effective_from.0,
                effective_to: effective_to.map(|date| date.0),
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(coverages)
}

fn unclaimed_by_day(db: &Db, chart_id: &str) -> Result<Vec<UnclaimedDay>, ClaimError> {
    Ok(claimable_days(db, chart_id)?
        .into_iter()
        .map(|(service_date, claimable)| UnclaimedDay {
            service_date,
            procedures: claimable
                .into_iter()
                .map(|claimable| claimable.procedure)
                .collect(),
        })
        .collect())
}

pub(crate) struct Claimable {
    pub(crate) procedure: UnclaimedProcedure,
    pub(crate) procedure_code_id: String,
    pub(crate) office_id: String,
    pub(crate) provider_id: String,
    pub(crate) service_date: NaiveDate,
}

fn claimable_days(db: &Db, chart_id: &str) -> rusqlite::Result<Vec<(NaiveDate, Vec<Claimable>)>> {
    let mut statement = db.conn().prepare(
        "SELECT DISTINCT service_date FROM procedure \
         WHERE chart_id = ?1 AND status = ?2 AND fee_cents IS NOT NULL \
         ORDER BY service_date",
    )?;
    let service_dates = statement
        .query_map(params![chart_id, COMPLETED_STATUS], |row| {
            Ok(row.get::<_, SqlDate>(0)?.0)
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut days = Vec::new();
    for service_date in service_dates {
        let claimable = claimable_on(db, chart_id, service_date)?;
        if !claimable.is_empty() {
            days.push((service_date, claimable));
        }
    }
    Ok(days)
}

pub(crate) fn claimable_on(
    db: &Db,
    chart_id: &str,
    service_date: NaiveDate,
) -> rusqlite::Result<Vec<Claimable>> {
    claimable_between(
        db,
        chart_id,
        service_date,
        service_date.succ_opt().unwrap_or(NaiveDate::MAX),
    )
}

pub(crate) fn claimable_between(
    db: &Db,
    chart_id: &str,
    from: NaiveDate,
    until: NaiveDate,
) -> rusqlite::Result<Vec<Claimable>> {
    claimable_in_range(db, chart_id, from, until, "")
}

pub(crate) fn claimable_before(
    db: &Db,
    chart_id: &str,
    from: NaiveDate,
    until: NaiveDate,
    first_procedure_id: &str,
) -> rusqlite::Result<Vec<Claimable>> {
    Ok(
        claimable_in_range(db, chart_id, from, until, first_procedure_id)?
            .into_iter()
            .take_while(|claimable| claimable.procedure.procedure_id != first_procedure_id)
            .collect(),
    )
}

fn claimable_in_range(
    db: &Db,
    chart_id: &str,
    from: NaiveDate,
    until: NaiveDate,
    sentinel_procedure_id: &str,
) -> rusqlite::Result<Vec<Claimable>> {
    let mut statement = db.conn().prepare(&format!(
        "SELECT procedure.id, code.code, \
                (SELECT tooth FROM anatomical_target WHERE procedure_id = procedure.id \
                 ORDER BY id LIMIT 1), \
                (SELECT surfaces FROM anatomical_target WHERE procedure_id = procedure.id \
                 ORDER BY id LIMIT 1), \
                (SELECT region FROM anatomical_target WHERE procedure_id = procedure.id \
                 ORDER BY id LIMIT 1), \
                provider.name, procedure.fee_cents, procedure.procedure_code_id, \
                procedure.office_id, procedure.provider_id, procedure.service_date \
         FROM procedure JOIN procedurecode code ON code.id = procedure.procedure_code_id \
         JOIN provider ON provider.id = procedure.provider_id \
         {order_joins} \
         WHERE procedure.chart_id = ?1 AND procedure.service_date >= ?2 \
           AND procedure.service_date < ?3 \
           AND procedure.status = ?4 AND procedure.fee_cents IS NOT NULL \
           AND (procedure.id = ?5 OR NOT EXISTS ( \
               SELECT 1 FROM claim JOIN claim_line line ON line.claim_id = claim.id \
               WHERE line.procedure_id = procedure.id AND claim.status IN ({active}))) \
         ORDER BY procedure.service_date, {order}",
        order_joins = chart_events::plan::procedure_plan_order_joins(),
        order = chart_events::plan::procedure_plan_order(),
        active = ClaimState::sql_list(ClaimState::is_active),
    ))?;
    statement
        .query_map(
            params![
                chart_id,
                SqlDate(from),
                SqlDate(until),
                COMPLETED_STATUS,
                sentinel_procedure_id
            ],
            |row| {
                Ok(Claimable {
                    procedure: UnclaimedProcedure {
                        procedure_id: row.get(0)?,
                        code: row.get(1)?,
                        tooth: row.get(2)?,
                        surfaces: row.get(3)?,
                        region: row.get(4)?,
                        provider: row.get(5)?,
                        fee_cents: row.get(6)?,
                    },
                    procedure_code_id: row.get(7)?,
                    office_id: row.get(8)?,
                    provider_id: row.get(9)?,
                    service_date: row.get::<_, SqlDate>(10)?.0,
                })
            },
        )?
        .collect()
}

pub(crate) fn claimable_year_shares(
    db: &Db,
    chart_id: &str,
    service_date: NaiveDate,
) -> rusqlite::Result<Vec<(Claimable, Result<Computed, UnknownReason>)>> {
    let Some(window) = coverage::benefit_window_on(db, chart_id, service_date)? else {
        return Ok(claimable_on(db, chart_id, service_date)?
            .into_iter()
            .map(|claimable| (claimable, Err(UnknownReason::NoCoverage)))
            .collect());
    };
    Ok(coverage::unclaimed_year_shares(db, chart_id, &window)?.procedures)
}

pub(crate) fn claimable_shares_on(
    db: &Db,
    chart_id: &str,
    service_date: NaiveDate,
) -> rusqlite::Result<Vec<(Claimable, Result<Computed, UnknownReason>)>> {
    Ok(claimable_year_shares(db, chart_id, service_date)?
        .into_iter()
        .filter(|(claimable, _)| claimable.service_date == service_date)
        .collect())
}

struct FrozenActiveLine {
    fee_cents: i64,
    allowed_cents: i64,
    expected_cents: Option<i64>,
    provider_id: String,
    plan_id: String,
    plan_kind: PlanKind,
    allowed_fee_schedule_id: Option<String>,
}

pub(crate) fn active_line_figure(
    db: &Db,
    procedure_id: &str,
) -> rusqlite::Result<Option<(Option<PayerAmounts>, Basis)>> {
    let sql = format!(
        "SELECT line.fee_cents, line.allowed_cents, line.expected_cents, \
                procedure.provider_id, coverage.insurance_plan_id, \
                COALESCE((SELECT ipofs.allowed_fee_schedule_id \
                          FROM insurance_plan_office_fee_schedule ipofs \
                          WHERE ipofs.insurance_plan_id = plan.id \
                            AND ipofs.office_id = procedure.office_id), \
                         plan.allowed_fee_schedule_id), \
                plan.plan_kind \
         FROM claim_line line \
         JOIN claim ON claim.id = line.claim_id \
         JOIN procedure ON procedure.id = line.procedure_id \
         JOIN coverage ON coverage.id = claim.coverage_id \
         JOIN insurance_plan plan ON plan.id = coverage.insurance_plan_id \
         WHERE line.procedure_id = ?1 AND claim.status IN ({active}) LIMIT 1",
        active = ClaimState::sql_list(ClaimState::is_active),
    );
    let frozen: Option<FrozenActiveLine> = db
        .conn()
        .query_row(&sql, [procedure_id], |row| {
            let plan_kind: String = row.get(6)?;
            Ok(FrozenActiveLine {
                fee_cents: row.get(0)?,
                allowed_cents: row.get(1)?,
                expected_cents: row.get(2)?,
                provider_id: row.get(3)?,
                plan_id: row.get(4)?,
                plan_kind: PlanKind::parse(&plan_kind).ok_or(rusqlite::Error::InvalidQuery)?,
                allowed_fee_schedule_id: row.get(5)?,
            })
        })
        .optional()?;
    let Some(FrozenActiveLine {
        fee_cents,
        allowed_cents,
        expected_cents,
        provider_id,
        plan_id,
        plan_kind,
        allowed_fee_schedule_id,
    }) = frozen
    else {
        return Ok(None);
    };
    if plan_kind == PlanKind::Dhmo {
        let patient_cents = allowed_cents.min(fee_cents).max(0);
        return Ok(Some((
            Some(PayerAmounts {
                writeoff_cents: fee_cents - patient_cents,
                insurer_cents: 0,
                patient_cents,
            }),
            Basis::Dhmo,
        )));
    }
    let in_network = provider_is_in_network(
        db,
        &provider_id,
        &plan_id,
        allowed_fee_schedule_id.as_deref(),
    )?;
    let out_of_network_basis = !in_network && allowed_fee_schedule_id.is_some();
    let covered_cents = allowed_cents.min(fee_cents);
    Ok(Some(match expected_cents {
        Some(insurer_cents) if in_network => (
            Some(PayerAmounts {
                writeoff_cents: fee_cents - covered_cents,
                insurer_cents,
                patient_cents: covered_cents - insurer_cents,
            }),
            Basis::Estimate,
        ),
        Some(insurer_cents) => (
            Some(PayerAmounts {
                writeoff_cents: 0,
                insurer_cents,
                patient_cents: fee_cents - insurer_cents,
            }),
            if out_of_network_basis {
                Basis::OutOfNetworkEstimate
            } else {
                Basis::Estimate
            },
        ),
        None => (None, Basis::Unknown(UnknownReason::TermsUnknown)),
    }))
}

pub(super) fn in_claim_order<'a>(
    db: &Db,
    chart_id: &str,
    procedure_ids: &[&'a str],
) -> rusqlite::Result<Vec<&'a str>> {
    let order: Vec<String> = claimable_days(db, chart_id)?
        .into_iter()
        .flat_map(|(_, claimable)| claimable)
        .map(|claimable| claimable.procedure.procedure_id)
        .collect();
    let mut sorted = procedure_ids.to_vec();
    sorted.sort_by_key(|id| {
        order
            .iter()
            .position(|candidate| candidate == id)
            .unwrap_or(usize::MAX)
    });
    Ok(sorted)
}

struct ListedClaim {
    claim_id: String,
    status: String,
    submitted_at: Option<String>,
    fee_cents: i64,
    follows_claim_id: Option<String>,
    created_position: Option<i64>,
}

fn claim_cards(db: &Db, user_id: &str, chart_id: &str) -> Result<Vec<ClaimCard>, ClaimError> {
    let charts = crate::patient_merge::chart_with_merged_subquery("?1");
    let mut statement = db.conn().prepare(&format!(
        "SELECT claim.id, claim.status, claim.submitted_at, claim.fee_cents, \
                claim.follows_claim_id \
         FROM claim \
         WHERE claim.chart_id IN ({charts})"
    ))?;
    let mut listed = statement
        .query_map([chart_id], |row| {
            Ok(ListedClaim {
                claim_id: row.get(0)?,
                status: row.get(1)?,
                submitted_at: row.get(2)?,
                fee_cents: row.get(3)?,
                follows_claim_id: row.get(4)?,
                created_position: None,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let positions =
        chart_events::created_positions(db, chart_id, StreamType::Claim.as_str(), CREATED_EVENT)?;
    let position_of: HashMap<&str, i64> = positions
        .iter()
        .map(|(claim_id, position)| (claim_id.as_str(), *position))
        .collect();
    for claim in &mut listed {
        claim.created_position = position_of.get(claim.claim_id.as_str()).copied();
    }
    listed.sort_by_key(|claim| std::cmp::Reverse(claim.created_position));
    let present: HashSet<&str> = listed.iter().map(|claim| claim.claim_id.as_str()).collect();
    let anchors: Vec<usize> = listed
        .iter()
        .enumerate()
        .filter(|(_, claim)| {
            claim
                .follows_claim_id
                .as_deref()
                .is_none_or(|parent| !present.contains(parent))
        })
        .map(|(index, _)| index)
        .collect();
    let mut ordered = Vec::with_capacity(listed.len());
    for anchor in anchors {
        let parent = &listed[anchor].claim_id;
        ordered.push(anchor);
        ordered.extend(listed.iter().enumerate().filter_map(|(index, claim)| {
            (claim.follows_claim_id.as_deref() == Some(parent.as_str())).then_some(index)
        }));
    }
    ordered
        .into_iter()
        .map(|index| {
            let claim = &listed[index];
            claim_card(
                db,
                user_id,
                claim.claim_id.clone(),
                claim.status.clone(),
                claim.submitted_at.clone(),
                claim.fee_cents,
            )
        })
        .collect()
}

fn claim_card(
    db: &Db,
    user_id: &str,
    claim_id: String,
    status: String,
    submitted_at: Option<String>,
    fee_cents: i64,
) -> Result<ClaimCard, ClaimError> {
    let current = current_payload(db, &claim_id)?;
    let claim = load_claim(db, &claim_id)?.ok_or(ClaimError::UnknownClaim)?;
    let lines = card_lines(db, &current, &claim)?;
    let state = read_state(&status)?;
    let (coverage_ordinal, carrier, plan, billing, identifiers) = card_header(db, &current)?;
    let problems = match state {
        ClaimState::Created => scrub(db, &claim)?,
        _ => Vec::new(),
    };
    let held_write_off_cents = held_on_card(db, &claim)?;
    let next_coverage = next_coverage_on_card(db, &claim)?;
    let attachments = card_attachments(db, &current, submitted_at.as_deref())?;
    let mut allowed_actions: Vec<ClaimAction> = allowed_actions(Some(state), &claim.context())
        .into_iter()
        .filter_map(ClaimAction::of)
        .filter(|action| offered_now(&claim, state, *action))
        .collect();
    if super::unpost::offered(db, &claim.id)? {
        allowed_actions.push(ClaimAction::UnpostPayment);
    }
    let (predetermination_number, predetermination_warnings) =
        predetermination_link_and_warnings(db, &claim)?;
    Ok(ClaimCard {
        claim_id,
        claim_kind: claim.claim_kind,
        status,
        coverage_ordinal,
        carrier,
        plan,
        submitted_at,
        fee_cents,
        allowed_cents: lines.iter().map(|line| line.allowed_cents).sum(),
        billing,
        identifiers,
        lines,
        problems,
        refusal: claim.payer_refusal.clone(),
        follows_claim_id: claim.follows_claim_id.clone(),
        replaces_claim_id: claim.replaces_claim_id.clone(),
        next_carrier: next_carrier_name(db, next_coverage.as_deref())?,
        held_write_off_cents,
        refused_on: refused_on(db, &claim.id)?,
        attachments,
        allowed_actions,
        held_payments: super::held_payment::held_payments(db, user_id, &claim.carrier_id)?,
        predetermination_id: claim.predetermination_id.clone(),
        predetermination_number,
        predetermination_warnings,
    })
}

pub(crate) fn format_dollars_commas(cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    let magnitude = cents.unsigned_abs();
    let whole = (magnitude / 100).to_string();
    let mut grouped = String::with_capacity(whole.len() + whole.len() / 3);
    for (index, ch) in whole.chars().enumerate() {
        let remaining = whole.len() - index;
        if index > 0 && remaining.is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    format!("{sign}${grouped}.{:02}", magnitude % 100)
}

fn format_tooth(tooth: Option<&str>) -> String {
    match tooth {
        Some(value) if !value.is_empty() => format!("#{value}"),
        _ => "none".to_string(),
    }
}

fn procedure_code_text(db: &Db, procedure_code_id: &str) -> rusqlite::Result<String> {
    db.conn().query_row(
        "SELECT code FROM procedurecode WHERE id = ?1",
        [procedure_code_id],
        |row| row.get(0),
    )
}

fn procedure_first_tooth(db: &Db, procedure_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT tooth FROM anatomical_target WHERE procedure_id = ?1 ORDER BY id LIMIT 1",
            [procedure_id],
            |row| row.get(0),
        )
        .optional()
        .map(Option::flatten)
}

fn match_approved_target<'a>(
    targets: &'a [ApprovedPredeterminationTarget],
    plan_item_id: Option<&str>,
    claim_line_count: usize,
    procedure_code_id: &str,
    tooth: Option<&str>,
) -> Option<&'a ApprovedPredeterminationTarget> {
    if let Some(plan_item_id) = plan_item_id
        && let Some(found) = targets
            .iter()
            .find(|target| target.plan_item_id == plan_item_id)
    {
        return Some(found);
    }
    if targets.len() == 1 && claim_line_count == 1 {
        return targets.first();
    }
    targets.iter().find(|target| {
        target.approved_procedure_code_id.as_deref() == Some(procedure_code_id)
            && target.approved_tooth.as_deref() == tooth
    })
}

pub(super) fn predetermination_link_and_warnings(
    db: &Db,
    claim: &ClaimProjection,
) -> rusqlite::Result<(Option<String>, Vec<PredeterminationMismatch>)> {
    let Some(predetermination_id) = claim.predetermination_id.as_deref() else {
        return Ok((None, Vec::new()));
    };
    let number = predeterminations::predetermination_number(db, predetermination_id)?;
    let targets = predeterminations::targets_for_predetermination(db, predetermination_id)?;
    let mut warnings = Vec::new();
    for line in &claim.lines {
        let plan_item_id = chart_events::plan::procedure_plan_item_id(db, &line.procedure_id)?;
        let completed_tooth = procedure_first_tooth(db, &line.procedure_id)?;
        let Some(target) = match_approved_target(
            &targets,
            plan_item_id.as_deref(),
            claim.lines.len(),
            &line.procedure_code_id,
            completed_tooth.as_deref(),
        ) else {
            continue;
        };
        let completed_code = procedure_code_text(db, &line.procedure_code_id)?;
        if let (Some(approved_code_id), Some(approved_code)) = (
            target.approved_procedure_code_id.as_deref(),
            target.approved_code.as_deref(),
        ) && approved_code_id != line.procedure_code_id
        {
            warnings.push(PredeterminationMismatch {
                procedure_id: line.procedure_id.clone(),
                field: PredeterminationMismatchField::Code,
                approved: approved_code.to_string(),
                completed: completed_code.clone(),
                message: format!(
                    "Completed code {completed_code} differs from predetermination #{} approved {approved_code}.",
                    target.number
                ),
            });
        }
        if target.approved_tooth.as_deref() != completed_tooth.as_deref() {
            let approved = format_tooth(target.approved_tooth.as_deref());
            let completed = format_tooth(completed_tooth.as_deref());
            warnings.push(PredeterminationMismatch {
                procedure_id: line.procedure_id.clone(),
                field: PredeterminationMismatchField::Tooth,
                approved: approved.clone(),
                completed: completed.clone(),
                message: format!(
                    "Completed tooth {completed} differs from predetermination #{} approved {approved}.",
                    target.number
                ),
            });
        }
        if let Some(expected_fee_cents) = target.expected_fee_cents()
            && line.fee_cents != expected_fee_cents
        {
            let approved = format_dollars_commas(expected_fee_cents);
            let completed = format_dollars_commas(line.fee_cents);
            warnings.push(PredeterminationMismatch {
                procedure_id: line.procedure_id.clone(),
                field: PredeterminationMismatchField::Fee,
                approved: approved.clone(),
                completed: completed.clone(),
                message: format!(
                    "Completed fee {completed} differs from predetermination #{} approved {approved}.",
                    target.number
                ),
            });
        }
    }
    Ok((number, warnings))
}

fn card_attachments(
    db: &Db,
    payload: &str,
    submitted_at: Option<&str>,
) -> Result<Vec<ClaimAttachment>, ClaimError> {
    let mut statement = db.conn().prepare(
        "SELECT json_extract(value, '$.document_id') \
         FROM json_each(?1, '$.attachments') \
         WHERE json_extract(value, '$.document_id') IS NOT NULL \
         ORDER BY CAST(key AS INTEGER)",
    )?;
    let ids = statement
        .query_map([payload], |row| row.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    ids.into_iter()
        .map(|document_id| attachment_of(db, document_id, submitted_at))
        .collect()
}

fn attachment_of(
    db: &Db,
    document_id: String,
    submitted_at: Option<&str>,
) -> Result<ClaimAttachment, ClaimError> {
    let found = db
        .conn()
        .query_row(
            "SELECT kind, teeth, acquired_on FROM document WHERE id = ?1",
            [&document_id],
            |row| {
                let acquired_on: Option<SqlDate> = row.get(2)?;
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    acquired_on.map(|day| day.0),
                ))
            },
        )
        .optional()?;
    let Some((kind, teeth, acquired_on)) = found else {
        return Err(ClaimError::UnknownDocument);
    };
    Ok(ClaimAttachment {
        document_id,
        kind,
        teeth: crate::documents::teeth_in(db, &teeth, "$")?,
        acquired_on,
        sent: submitted_at.is_some(),
        sent_at: submitted_at.map(str::to_string),
    })
}

fn next_carrier_name(db: &Db, coverage_id: Option<&str>) -> rusqlite::Result<Option<String>> {
    let Some(coverage_id) = coverage_id else {
        return Ok(None);
    };
    db.conn()
        .query_row(
            "SELECT carrier.name FROM coverage \
             JOIN insurance_plan ON insurance_plan.id = coverage.insurance_plan_id \
             JOIN carrier ON carrier.id = insurance_plan.carrier_id \
             WHERE coverage.id = ?1",
            [coverage_id],
            |row| row.get(0),
        )
        .optional()
}

fn refused_on(db: &Db, claim_id: &str) -> Result<Option<NaiveDate>, ClaimError> {
    let recorded = chart_events::latest_recorded_at_among(
        db,
        StreamType::Claim.as_str(),
        claim_id,
        REJECTED_EVENT,
        DENIED_EVENT,
    )?;
    let Some(recorded) = recorded else {
        return Ok(None);
    };
    let Some(instant) = parse_instant(&recorded) else {
        return Ok(None);
    };
    Ok(Some(
        local_time::the_practice_date_at(db, instant).map_err(ReceiptError::Zone)?,
    ))
}

fn next_coverage_on_card(db: &Db, claim: &ClaimProjection) -> Result<Option<String>, ClaimError> {
    if claim
        .lines
        .iter()
        .any(|line| line.payer_allowed_cents.is_some())
    {
        return Ok(claim.next_coverage_id.clone());
    }
    Ok(super::creation::later_coverage_in_force(db, claim)?)
}

fn held_on_card(db: &Db, claim: &ClaimProjection) -> Result<i64, ClaimError> {
    let (earlier, follow) = chain_of(db, claim)?;
    if chain_ended(follow.as_ref())? {
        return Ok(0);
    }
    let mut held = 0;
    for line in &earlier.lines {
        if standing_write_off_on_procedure(db, &line.procedure_id, &earlier, follow.as_ref())? {
            continue;
        }
        held += settling_line(line, follow.as_ref());
    }
    Ok(held)
}

fn chain_of(
    db: &Db,
    claim: &ClaimProjection,
) -> Result<(ClaimProjection, Option<ClaimProjection>), ClaimError> {
    if let Some(earlier_id) = claim.follows_claim_id.as_deref() {
        let earlier = load_claim(db, earlier_id)?.ok_or(ClaimError::UnknownClaim)?;
        let follow = follow_still_open(db, &earlier.id)?.unwrap_or_else(|| claim.clone());
        return Ok((earlier, Some(follow)));
    }
    Ok((claim.clone(), follow_still_open(db, &claim.id)?))
}

pub(crate) fn later_payer_open(db: &Db, claim_id: &str) -> Result<bool, ClaimError> {
    let claim = load_claim(db, claim_id)?.ok_or(ClaimError::UnknownClaim)?;
    match follow_still_open(db, &claim.id)? {
        Some(follow) => Ok(!follow_has_ended(read_state(&follow.status)?)),
        None => Ok(
            claim.next_coverage_id.is_some() && read_state(&claim.status)? != ClaimState::Closed
        ),
    }
}

fn follow_has_ended(state: ClaimState) -> bool {
    !state.is_active()
}

fn follow_still_open(db: &Db, claim_id: &str) -> Result<Option<ClaimProjection>, ClaimError> {
    let ended = ClaimState::sql_list(follow_has_ended);
    let follow_id: Option<String> = db
        .conn()
        .query_row(
            &format!(
                "SELECT id FROM claim WHERE follows_claim_id = ?1 \
                 ORDER BY CASE WHEN status IN ({ended}) THEN 1 ELSE 0 END, id \
                 LIMIT 1"
            ),
            [claim_id],
            |row| row.get(0),
        )
        .optional()?;
    match follow_id {
        Some(id) => Ok(Some(load_claim(db, &id)?.ok_or(ClaimError::UnknownClaim)?)),
        None => Ok(None),
    }
}

fn chain_ended(follow: Option<&ClaimProjection>) -> Result<bool, ClaimError> {
    if let Some(follow) = follow
        && read_state(&follow.status)? == ClaimState::Closed
    {
        return Ok(true);
    }
    Ok(false)
}

fn standing_write_off_on_procedure(
    db: &Db,
    procedure_id: &str,
    earlier: &ClaimProjection,
    follow: Option<&ClaimProjection>,
) -> Result<bool, ClaimError> {
    let follow_id = follow.map(|claim| claim.id.as_str()).unwrap_or("");
    let named: i64 = db.conn().query_row(
        "SELECT EXISTS ( \
            SELECT 1 FROM journal_line line \
            JOIN journal_entry entry ON entry.id = line.entry_id AND entry.state = ?1 \
            JOIN account ON account.id = line.account_id AND account.role = ?2 \
            WHERE line.debit_cents > 0 AND line.procedure_id = ?3 \
              AND (line.claim_id = ?4 OR line.claim_id = ?5) \
         )",
        params![
            EntryState::Standing.as_str(),
            CONTRACTUAL_WRITE_OFF,
            procedure_id,
            earlier.id,
            follow_id
        ],
        |row| row.get(0),
    )?;
    Ok(named == 1)
}

fn settling_line(earlier: &ClaimLineProjection, follow: Option<&ClaimProjection>) -> i64 {
    if let Some(follow) = follow
        && let Some(line) = follow
            .lines
            .iter()
            .find(|line| line.procedure_id == earlier.procedure_id)
        && line.payer_allowed_cents.is_some()
    {
        return line.write_off_cents;
    }
    if earlier.payer_allowed_cents.is_some() {
        earlier.write_off_cents
    } else {
        0
    }
}

fn offered_now(claim: &ClaimProjection, state: ClaimState, action: ClaimAction) -> bool {
    match action {
        ClaimAction::PostEob => state != ClaimState::Adjudicated || has_open_amount(claim),
        ClaimAction::Submit
        | ClaimAction::Attach
        | ClaimAction::Reject
        | ClaimAction::Deny
        | ClaimAction::Replace
        | ClaimAction::Close
        | ClaimAction::Discard
        | ClaimAction::UnpostPayment => true,
    }
}

const SECONDARY_ORDINAL: &str = "secondary";

type CardHeader = (
    CoverageOrdinal,
    String,
    String,
    ClaimBilling,
    ClaimIdentifiers,
);

fn card_header(db: &Db, created: &str) -> rusqlite::Result<CardHeader> {
    db.conn().query_row(
        "SELECT json_extract(?1, '$.coverage.ordinal'), \
                json_extract(?1, '$.coverage.carrier_name'), \
                json_extract(?1, '$.coverage.plan_name'), \
                json_extract(?1, '$.billing.billing_npi'), \
                json_extract(?1, '$.billing.tax_id'), \
                json_extract(?1, '$.billing.place_of_service'), \
                json_extract(?1, '$.coverage.member_id'), \
                json_extract(?1, '$.coverage.group_number'), \
                json_extract(?1, '$.coverage.subscriber.first_name') || ' ' || \
                json_extract(?1, '$.coverage.subscriber.last_name'), \
                json_extract(?1, '$.coverage.subscriber_relationship')",
        [created],
        |row| {
            let ordinal: String = row.get(0)?;
            Ok((
                CoverageOrdinal::parse(&ordinal).ok_or(rusqlite::Error::InvalidQuery)?,
                row.get(1)?,
                row.get(2)?,
                ClaimBilling {
                    billing_npi: row.get(3)?,
                    tax_id: row.get(4)?,
                    place_of_service: row.get(5)?,
                },
                ClaimIdentifiers {
                    member_id: row.get(6)?,
                    group_number: row.get(7)?,
                    subscriber: row.get(8)?,
                    relationship: row.get(9)?,
                },
            ))
        },
    )
}

fn expected_basis(expected_cents: Option<i64>, second_payer: bool, encounter: bool) -> Basis {
    if encounter {
        return Basis::Dhmo;
    }
    match (expected_cents, second_payer) {
        (Some(_), _) => Basis::Estimate,
        (None, true) => Basis::Unknown(UnknownReason::SecondPayer),
        (None, false) => Basis::Unknown(UnknownReason::TermsUnknown),
    }
}

fn is_second_payer(db: &Db, created: &str) -> rusqlite::Result<bool> {
    let ordinal: Option<String> = db.conn().query_row(
        "SELECT json_extract(?1, '$.coverage.ordinal')",
        [created],
        |row| row.get(0),
    )?;
    Ok(ordinal.as_deref() == Some(SECONDARY_ORDINAL))
}

fn card_lines(
    db: &Db,
    created: &str,
    claim: &ClaimProjection,
) -> rusqlite::Result<Vec<ClaimCardLine>> {
    let second_payer = is_second_payer(db, created)?;
    let encounter = claim.claim_kind == ClaimKind::Encounter;
    let (plan_id, allowed_fee_schedule_id): (Option<String>, Option<String>) =
        db.conn().query_row(
            "SELECT json_extract(?1, '$.coverage.plan_id'), \
                    json_extract(?1, '$.coverage.allowed_fee_schedule_id')",
            [created],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
    let mut statement = db.conn().prepare(
        "SELECT line.key + 1, json_extract(line.value, '$.procedure_id'), \
                json_extract(line.value, '$.code'), json_extract(line.value, '$.service_date'), \
                json_extract(line.value, '$.anatomy[0].tooth'), \
                json_extract(line.value, '$.anatomy[0].surfaces'), \
                json_extract(line.value, '$.anatomy[0].region'), \
                (SELECT name FROM provider WHERE id = json_extract(line.value, '$.provider_id')), \
                json_extract(line.value, '$.npi'), json_extract(line.value, '$.fee_cents'), \
                json_extract(line.value, '$.allowed_cents'), \
                json_extract(line.value, '$.billed_cents'), \
                json_extract(line.value, '$.prior.write_off_cents'), \
                json_extract(line.value, '$.provider_id') \
         FROM json_each(?1, '$.lines') line ORDER BY line.key",
    )?;
    let raw_lines = statement
        .query_map([created], |row| {
            let service_date: SqlDate = row.get(3)?;
            Ok((
                ClaimCardLine {
                    line_number: row.get(0)?,
                    procedure_id: row.get(1)?,
                    code: row.get(2)?,
                    service_date: service_date.0,
                    tooth: row.get(4)?,
                    surfaces: row.get(5)?,
                    region: row.get(6)?,
                    provider: row.get(7)?,
                    npi: row.get(8)?,
                    fee_cents: row.get(9)?,
                    allowed_cents: row.get(10)?,
                    in_network: true,
                    billed_cents: row.get(11)?,
                    held_write_off_cents: row.get(12)?,
                    expected_cents: None,
                    expected_basis: expected_basis(None, second_payer, encounter),
                    open_cents: 0,
                    recoupable_cents: 0,
                    eob: None,
                    clinical_warning: None,
                },
                row.get::<_, Option<String>>(13)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    raw_lines
        .into_iter()
        .map(|(mut line, provider_id)| {
            line.in_network = if encounter {
                true
            } else {
                match (&plan_id, provider_id.as_deref()) {
                    (Some(plan_id), Some(provider_id)) => provider_is_in_network(
                        db,
                        provider_id,
                        plan_id,
                        allowed_fee_schedule_id.as_deref(),
                    )?,
                    _ => allowed_fee_schedule_id.is_some(),
                }
            };
            let Some(stored) = claim
                .lines
                .iter()
                .find(|stored| stored.procedure_id == line.procedure_id)
            else {
                return Ok(line);
            };
            let eob = stored
                .payer_allowed_cents
                .map(|allowed_cents| {
                    Ok::<_, rusqlite::Error>(ClaimEobLine {
                        allowed_cents,
                        write_off_cents: stored.write_off_cents,
                        paid_cents: stored.paid_cents,
                        patient_cents: stored.patient_cents,
                        reason_codes: eob_reason_codes(db, &claim.id, &line.procedure_id)?,
                    })
                })
                .transpose()?;
            Ok(ClaimCardLine {
                expected_cents: stored.expected_cents,
                expected_basis: expected_basis(stored.expected_cents, second_payer, encounter),
                open_cents: stored.open_cents,
                recoupable_cents: super::recoupment::recoupable_cents(
                    db,
                    &claim.id,
                    &line.procedure_id,
                )?,
                eob,
                clinical_warning: stored.clinical_warning.clone(),
                ..line
            })
        })
        .collect()
}

fn eob_reason_codes(db: &Db, claim_id: &str, procedure_id: &str) -> rusqlite::Result<Vec<String>> {
    let mut codes: Vec<String> = Vec::new();
    for event in chart_events::read_stream(db, StreamType::Claim, claim_id)?
        .into_iter()
        .filter(|event| event.event_type == ADJUDICATED_EVENT)
    {
        let reasons: Option<String> = db
            .conn()
            .query_row(
                "SELECT json_extract(line.value, '$.reason_codes') \
                 FROM json_each(?1, '$.lines') line \
                 WHERE json_extract(line.value, '$.procedure_id') = ?2",
                params![event.payload, procedure_id],
                |row| row.get(0),
            )
            .optional()?;
        for code in json_strings(db, &reasons.unwrap_or_else(|| String::from("[]")))? {
            if !codes.contains(&code) {
                codes.push(code);
            }
        }
    }
    Ok(codes)
}

fn json_strings(db: &Db, array: &str) -> rusqlite::Result<Vec<String>> {
    let mut statement = db
        .conn()
        .prepare("SELECT value FROM json_each(?1) ORDER BY key")?;
    statement.query_map([array], |row| row.get(0))?.collect()
}
