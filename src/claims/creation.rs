use super::ATTACH_CLAIM_DOCUMENTS;
use super::CLAIM_TABLE;
use super::CREATE_CLAIM;
use super::CREATED_EVENT;
use super::ClaimContext;
use super::ClaimError;
use super::ClaimEvent;
use super::ClaimKind;
use super::ClaimLineProjection;
use super::ClaimProjection;
use super::ClaimState;
use super::EMPTY_PAYLOAD;
use super::NewClaim;
use super::PLACE_OF_SERVICE;
use super::REGISTERED_STATUS;
use super::REPLACE_CLAIM;
use super::REPLACED_EVENT;
use super::REVISED_EVENT;
use super::SCHEMA_VERSION;
use super::card::in_claim_order;
use super::stored::current_payload;
use super::stored::load_claim;
use super::stored::procedure_on_active_claim;
use super::stored::require_transition;
use super::transition;
use crate::chart_events;
use crate::chart_events::NewEvent;
use crate::chart_events::StreamType;
use crate::clinical::counts;
use crate::clinical::procedure_lifecycle::COMPLETED_STATUS;
use crate::clinical::writable_chart;
use crate::commands;
use crate::commands::Command;
use crate::commands::CommandRequest;
use crate::coverage::ClaimLineExpectation;
use crate::coverage::ExpectedLine;
use crate::coverage::Line;
use crate::coverage::expected_insurer_cents;
use crate::dates::SqlDate;
use crate::db::Db;
use crate::documents::{DocumentKind, load_document};
use crate::fee_catalog::{
    find_fee_cents, provider_is_in_network, resolve_plan_allowed_fee_schedule_id,
};
use crate::ids::new_ulid;
use crate::perio;
use crate::perio_rules;
use crate::predeterminations;
use crate::procedure_codes::revision_as_of;
use crate::registration::PlanKind;
use chrono::NaiveDate;
use rusqlite::OptionalExtension;
use rusqlite::params;

const IDENTITY_JSON: &str = "SELECT json_object(\
    'person_id', person.id, 'first_name', person.first_name, 'last_name', person.last_name, \
    'birth_date', person.birth_date, \
    'address', json_object('street', person.street, 'city', person.city, \
                           'region', person.region, 'postal_code', person.postal_code)) \
    FROM chart JOIN patient ON patient.id = chart.patient_id \
    JOIN person ON person.id = patient.person_id WHERE chart.id = ?1";

const COVERAGE_JSON: &str = "SELECT json_object(\
    'coverage_id', coverage.id, 'ordinal', coverage.ordinal, \
    'effective_from', coverage.effective_from, 'effective_to', coverage.effective_to, \
    'member_id', coverage.member_id, 'group_number', coverage.group_number, \
    'subscriber_relationship', coverage.subscriber_relationship, \
    'plan_id', plan.id, 'plan_name', plan.name, \
    'plan_kind', plan.plan_kind, 'monthly_capitation_cents', plan.monthly_capitation_cents, \
    'carrier_id', carrier.id, 'carrier_name', carrier.name, \
    'fee_schedule_id', plan.fee_schedule_id, \
    'allowed_fee_schedule_id', COALESCE(\
      (SELECT ipofs.allowed_fee_schedule_id FROM insurance_plan_office_fee_schedule ipofs \
       WHERE ipofs.insurance_plan_id = plan.id AND ipofs.office_id = ?2), \
      plan.allowed_fee_schedule_id), \
    'deductible', json_object('kind', plan.deductible_kind, 'cents', plan.deductible_cents), \
    'coinsurance', json_object('kind', plan.coinsurance_kind, 'percent', plan.coinsurance_percent), \
    'annual_max', json_object('kind', plan.annual_max_kind, 'cents', plan.annual_max_cents), \
    'subscriber', json_object('person_id', subscriber.id, 'first_name', subscriber.first_name, \
                              'last_name', subscriber.last_name, 'birth_date', subscriber.birth_date)) \
    FROM coverage JOIN insurance_plan plan ON plan.id = coverage.insurance_plan_id \
    JOIN carrier ON carrier.id = plan.carrier_id \
    JOIN person subscriber ON subscriber.id = coverage.subscriber_person_id \
    WHERE coverage.id = ?1";

const BILLING_JSON: &str = "SELECT json_object(\
    'billing_npi', COALESCE(office.billing_npi, practice.billing_npi), \
    'tax_id', COALESCE(office.tax_id, practice.tax_id), \
    'place_of_service', ?2) \
    FROM chart JOIN patient ON patient.id = chart.patient_id \
    JOIN practice ON practice.id = patient.practice_id \
    LEFT JOIN office ON office.id = ?3 \
    WHERE chart.id = ?1";

const LINE_JSON: &str = "SELECT json_object(\
    'procedure_id', procedure.id, 'procedure_code_id', procedure.procedure_code_id, \
    'code', code.code, 'code_edition', procedure.code_edition, 'description', ?3, \
    'service_date', procedure.service_date, 'provider_id', procedure.provider_id, \
    'npi', (SELECT npi FROM provider WHERE provider.id = procedure.provider_id), \
    'office_id', procedure.office_id, 'fee_cents', ?5, \
    'allowed_cents', ?2, 'expected_cents', ?4, 'expected_deductible_cents', ?6, \
    'clinical_warning', ?7, \
    'anatomy', json((SELECT json_group_array(json_object(\
        'numbering_system', target.numbering_system, 'tooth', target.tooth, \
        'surfaces', target.surfaces, 'region_kind', target.region_kind, \
        'region', target.region)) \
      FROM (SELECT * FROM anatomical_target WHERE procedure_id = procedure.id ORDER BY id) target))) \
    FROM procedure JOIN procedurecode code ON code.id = procedure.procedure_code_id \
    WHERE procedure.id = ?1";

const PRIMARY_ORDINAL: &str = "primary";

struct CoverageOnChart {
    id: String,
    insurance_plan_id: String,
    plan_kind: PlanKind,
    primary: bool,
    fee_schedule_id: Option<String>,
    allowed_fee_schedule_id: Option<String>,
    effective_from: NaiveDate,
    effective_to: Option<NaiveDate>,
}

impl CoverageOnChart {
    fn is_dhmo(&self) -> bool {
        self.plan_kind == PlanKind::Dhmo
    }

    fn claim_kind(&self) -> ClaimKind {
        if self.is_dhmo() {
            ClaimKind::Encounter
        } else {
            ClaimKind::Ffs
        }
    }

    fn dhmo_schedule_id(&self) -> Option<&str> {
        self.allowed_fee_schedule_id
            .as_deref()
            .or(self.fee_schedule_id.as_deref())
    }
}

struct ClaimedProcedure {
    id: String,
    chart_id: String,
    procedure_code_id: String,
    office_id: String,
    provider_id: String,
    service_date: NaiveDate,
    status: String,
    fee_cents: Option<i64>,
}

struct FrozenLine {
    procedure_id: String,
    procedure_code_id: String,
    service_date: NaiveDate,
    fee_cents: i64,
    allowed_cents: i64,
    in_network: bool,
    description: Option<String>,
    clinical_warning: Option<String>,
}

impl FrozenLine {
    fn as_line(&self) -> Line {
        Line {
            fee_cents: self.fee_cents,
            allowed_cents: self.allowed_cents,
            in_network: self.in_network,
        }
    }

    fn as_expectation(&self) -> ClaimLineExpectation<'_> {
        ClaimLineExpectation {
            procedure_id: &self.procedure_id,
            procedure_code_id: &self.procedure_code_id,
            service_date: self.service_date,
            line: self.as_line(),
        }
    }

    fn json(&self, db: &Db, expected: ExpectedLine) -> rusqlite::Result<String> {
        db.conn().query_row(
            LINE_JSON,
            params![
                self.procedure_id,
                self.allowed_cents,
                self.description,
                expected.expected_cents,
                self.fee_cents,
                expected.expected_deductible_cents,
                self.clinical_warning,
            ],
            |row| row.get(0),
        )
    }
}

const FOLLOW_LINE_JSON: &str = "SELECT json_insert(?1, '$.billed_cents', ?2, \
    '$.procedure_fee_cents', ?3, '$.prior', json_object('claim_id', ?4, 'allowed_cents', ?5, \
    'paid_cents', ?6, 'write_off_cents', ?7, 'patient_cents', ?8, 'open_cents', ?9))";

const LATER_COVERAGE: &str = "SELECT later.id FROM coverage later \
    JOIN coverage own ON own.id = ?2 \
    WHERE later.chart_id = ?1 AND later.ordinal = 'secondary' AND own.ordinal = 'primary' \
      AND NOT EXISTS (SELECT 1 FROM claim_line line \
                      JOIN procedure ON procedure.id = line.procedure_id \
                      WHERE line.claim_id = ?3 \
                        AND NOT (later.effective_from <= procedure.service_date \
                                 AND (later.effective_to IS NULL \
                                      OR procedure.service_date < later.effective_to))) \
    ORDER BY later.effective_from DESC LIMIT 1";

fn expectations(
    db: &Db,
    chart_id: &str,
    coverage: &CoverageOnChart,
    lines: &[ClaimLineExpectation<'_>],
) -> rusqlite::Result<Vec<ExpectedLine>> {
    if !coverage.primary {
        return Ok(vec![ExpectedLine::default(); lines.len()]);
    }
    expected_insurer_cents(db, chart_id, &coverage.id, lines)
}

pub(super) fn create(
    db: &Db,
    request: &CommandRequest,
    claim: &NewClaim,
    document_ids: &[&str],
    command_id: &Command,
) -> Result<String, ClaimError> {
    let owner = writable_chart(db, claim.chart_id).map_err(ClaimError::Chart)?;
    if claim.procedure_ids.is_empty() {
        return Err(ClaimError::NoProcedures);
    }
    let coverage = coverage_on_chart(db, claim)?.ok_or(ClaimError::UnknownCoverage)?;
    let procedure_ids = in_claim_order(db, claim.chart_id, claim.procedure_ids)?;
    let lines = procedure_ids
        .iter()
        .map(|procedure_id| frozen_line(db, claim, &coverage, procedure_id))
        .collect::<Result<Vec<_>, _>>()?;
    let expected = expectations(
        db,
        claim.chart_id,
        &coverage,
        &lines
            .iter()
            .map(FrozenLine::as_expectation)
            .collect::<Vec<_>>(),
    )?;
    let mut attachments = document_ids
        .iter()
        .map(|document_id| frozen_attachment(db, claim, document_id))
        .collect::<Result<Vec<_>, _>>()?;
    if let Some(srp_date) = latest_srp_service_date(db, &lines)?
        && !has_perio_chart_document(db, document_ids)?
        && let Some(auto_doc_id) =
            auto_attach_perio_chart(db, claim.chart_id, srp_date, command_id)?
    {
        attachments.push(frozen_attachment(db, claim, &auto_doc_id)?);
    }
    let fee_cents: i64 = lines.iter().map(|line| line.fee_cents).sum();
    let lines_json = lines
        .iter()
        .zip(&expected)
        .map(|(line, expected_cents)| line.json(db, *expected_cents))
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let linked_predet = linked_predetermination(db, claim.chart_id, &coverage, &lines)?;
    let payload = created_payload(
        db,
        claim,
        coverage.claim_kind(),
        &lines_json,
        &attachments,
        fee_cents,
        linked_predet.as_ref(),
    )?;
    let claim_id = new_ulid(db)?;
    transition(None, ClaimEvent::Created, &ClaimContext::default())?;
    chart_events::append_event(
        db,
        command_id,
        db.now_utc(),
        &NewEvent {
            chart_id: claim.chart_id,
            stream_type: StreamType::Claim,
            stream_id: &claim_id,
            event_type: CREATED_EVENT,
            schema_version: SCHEMA_VERSION,
            payload: &payload,
        },
    )?;
    commands::audit_success(
        db,
        request,
        CREATE_CLAIM,
        CLAIM_TABLE,
        &claim_id,
        Some(&owner.patient_id),
        command_id,
    )?;
    Ok(claim_id)
}

pub(super) fn replace(
    db: &Db,
    request: &CommandRequest,
    claim_id: &str,
    command_id: &Command,
) -> Result<String, ClaimError> {
    let old = load_claim(db, claim_id)?.ok_or(ClaimError::UnknownClaim)?;
    let owner = writable_chart(db, &old.chart_id).map_err(ClaimError::Chart)?;
    require_transition(&old, ClaimEvent::Replaced)?;
    chart_events::append_event(
        db,
        command_id,
        db.now_utc(),
        &NewEvent {
            chart_id: &old.chart_id,
            stream_type: StreamType::Claim,
            stream_id: &old.id,
            event_type: REPLACED_EVENT,
            schema_version: SCHEMA_VERSION,
            payload: EMPTY_PAYLOAD,
        },
    )?;
    let new_id = match old.follows_claim_id.clone() {
        Some(followed_id) => replacement_of_the_followed_claim(db, &old, &followed_id, command_id)?,
        None => replacement_of_the_procedures(db, &old, command_id)?,
    };
    commands::audit_success(
        db,
        request,
        REPLACE_CLAIM,
        CLAIM_TABLE,
        &old.id,
        Some(&owner.patient_id),
        command_id,
    )?;
    Ok(new_id)
}

fn replacement_of_the_procedures(
    db: &Db,
    old: &ClaimProjection,
    command_id: &Command,
) -> Result<String, ClaimError> {
    let procedure_ids: Vec<&str> = old
        .lines
        .iter()
        .map(|line| line.procedure_id.as_str())
        .collect();
    let claim = NewClaim {
        chart_id: &old.chart_id,
        coverage_id: &old.coverage_id,
        procedure_ids: &procedure_ids,
    };
    let coverage = coverage_on_chart(db, &claim)?.ok_or(ClaimError::UnknownCoverage)?;
    let lines = procedure_ids
        .iter()
        .map(|procedure_id| frozen_line(db, &claim, &coverage, procedure_id))
        .collect::<Result<Vec<_>, _>>()?;
    let expected = expectations(
        db,
        claim.chart_id,
        &coverage,
        &lines
            .iter()
            .map(FrozenLine::as_expectation)
            .collect::<Vec<_>>(),
    )?;
    let fee_cents: i64 = lines.iter().map(|line| line.fee_cents).sum();
    let lines_json = lines
        .iter()
        .zip(&expected)
        .map(|(line, expected_cents)| line.json(db, *expected_cents))
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let linked_predet = linked_predetermination(db, claim.chart_id, &coverage, &lines)?;
    let payload = created_payload(
        db,
        &claim,
        coverage.claim_kind(),
        &lines_json,
        &[],
        fee_cents,
        linked_predet.as_ref(),
    )?;
    let payload: String = db.conn().query_row(
        "SELECT json_insert(?1, '$.replaces_claim_id', ?2)",
        params![payload, old.id],
        |row| row.get(0),
    )?;
    append_created_claim(db, &old.chart_id, &payload, command_id)
}

fn replacement_of_the_followed_claim(
    db: &Db,
    old: &ClaimProjection,
    followed_id: &str,
    command_id: &Command,
) -> Result<String, ClaimError> {
    let followed = load_claim(db, followed_id)?.ok_or(ClaimError::UnknownClaim)?;
    let claim = NewClaim {
        chart_id: &old.chart_id,
        coverage_id: &old.coverage_id,
        procedure_ids: &[],
    };
    let coverage = coverage_on_chart(db, &claim)?.ok_or(ClaimError::UnknownCoverage)?;
    let mut lines = Vec::new();
    for earlier in &followed.lines {
        lines.push(follow_line(db, &coverage, earlier)?);
    }
    let fee_cents: i64 = lines.iter().map(|line| line.fee_cents).sum();
    let lines_json = lines
        .iter()
        .zip(&followed.lines)
        .map(|(line, earlier)| follow_line_json(db, line, earlier, &followed.id))
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let payload: String = db.conn().query_row(
        "SELECT json_insert(?1, '$.follows_claim_id', ?2, '$.replaces_claim_id', ?3)",
        params![
            created_payload(
                db,
                &claim,
                coverage.claim_kind(),
                &lines_json,
                &[],
                fee_cents,
                None
            )?,
            followed.id,
            old.id
        ],
        |row| row.get(0),
    )?;
    append_created_claim(db, &old.chart_id, &payload, command_id)
}

fn append_created_claim(
    db: &Db,
    chart_id: &str,
    payload: &str,
    command_id: &Command,
) -> Result<String, ClaimError> {
    let claim_id = new_ulid(db)?;
    transition(None, ClaimEvent::Created, &ClaimContext { linked: true })?;
    chart_events::append_event(
        db,
        command_id,
        db.now_utc(),
        &NewEvent {
            chart_id,
            stream_type: StreamType::Claim,
            stream_id: &claim_id,
            event_type: CREATED_EVENT,
            schema_version: SCHEMA_VERSION,
            payload,
        },
    )?;
    Ok(claim_id)
}

pub(super) fn later_coverage_in_force(
    db: &Db,
    claim: &ClaimProjection,
) -> rusqlite::Result<Option<String>> {
    if claim.follows_claim_id.is_some() {
        return Ok(None);
    }
    db.conn()
        .query_row(
            LATER_COVERAGE,
            params![claim.chart_id, claim.coverage_id, claim.id],
            |row| row.get(0),
        )
        .optional()
}

pub(super) fn create_follow(
    db: &Db,
    followed: &ClaimProjection,
    next_coverage_id: &str,
    command_id: &Command,
) -> Result<String, ClaimError> {
    let claim = NewClaim {
        chart_id: &followed.chart_id,
        coverage_id: next_coverage_id,
        procedure_ids: &[],
    };
    let coverage = coverage_on_chart(db, &claim)?.ok_or(ClaimError::UnknownCoverage)?;
    let mut lines = Vec::new();
    for earlier in &followed.lines {
        if procedure_on_active_claim(db, &earlier.procedure_id)? {
            return Err(ClaimError::ProcedureOnActiveClaim);
        }
        lines.push(follow_line(db, &coverage, earlier)?);
    }
    let fee_cents: i64 = lines.iter().map(|line| line.fee_cents).sum();
    let lines_json = lines
        .iter()
        .zip(&followed.lines)
        .map(|(line, earlier)| follow_line_json(db, line, earlier, &followed.id))
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let payload: String = db.conn().query_row(
        "SELECT json_insert(?1, '$.follows_claim_id', ?2)",
        params![
            created_payload(
                db,
                &claim,
                coverage.claim_kind(),
                &lines_json,
                &[],
                fee_cents,
                None
            )?,
            followed.id
        ],
        |row| row.get(0),
    )?;
    let claim_id = new_ulid(db)?;
    transition(None, ClaimEvent::Created, &ClaimContext { linked: true })?;
    chart_events::append_event(
        db,
        command_id,
        db.now_utc(),
        &NewEvent {
            chart_id: &followed.chart_id,
            stream_type: StreamType::Claim,
            stream_id: &claim_id,
            event_type: CREATED_EVENT,
            schema_version: SCHEMA_VERSION,
            payload: &payload,
        },
    )?;
    Ok(claim_id)
}

fn follow_line(
    db: &Db,
    coverage: &CoverageOnChart,
    earlier: &ClaimLineProjection,
) -> Result<FrozenLine, ClaimError> {
    let procedure =
        claimed_procedure(db, &earlier.procedure_id)?.ok_or(ClaimError::UnknownProcedure)?;
    let allowed_cents = match allowed_cents(db, coverage, &procedure, earlier.fee_cents) {
        Err(ClaimError::NoAllowedFee) => earlier.fee_cents,
        other => other?,
    };
    let in_network = if coverage.is_dhmo() {
        true
    } else {
        provider_is_in_network(
            db,
            &procedure.provider_id,
            &coverage.insurance_plan_id,
            coverage.allowed_fee_schedule_id.as_deref(),
        )?
    };
    let description = revision_as_of(db, &procedure.procedure_code_id, procedure.service_date)?
        .map(|revision| revision.description);
    Ok(FrozenLine {
        procedure_id: procedure.id,
        procedure_code_id: procedure.procedure_code_id,
        service_date: procedure.service_date,
        fee_cents: earlier.fee_cents - earlier.paid_cents,
        allowed_cents,
        in_network,
        description,
        clinical_warning: earlier.clinical_warning.clone(),
    })
}

fn follow_line_json(
    db: &Db,
    line: &FrozenLine,
    earlier: &ClaimLineProjection,
    followed_id: &str,
) -> rusqlite::Result<String> {
    db.conn().query_row(
        FOLLOW_LINE_JSON,
        params![
            line.json(db, ExpectedLine::default())?,
            earlier.patient_cents + earlier.open_cents,
            earlier.fee_cents,
            followed_id,
            earlier.payer_allowed_cents.unwrap_or(earlier.allowed_cents),
            earlier.paid_cents,
            earlier.write_off_cents,
            earlier.patient_cents,
            earlier.open_cents,
        ],
        |row| row.get(0),
    )
}

fn coverage_on_chart(db: &Db, claim: &NewClaim) -> rusqlite::Result<Option<CoverageOnChart>> {
    db.conn()
        .query_row(
            "SELECT plan.allowed_fee_schedule_id, coverage.effective_from, coverage.effective_to, \
                    coverage.ordinal, coverage.insurance_plan_id, plan.plan_kind, \
                    plan.fee_schedule_id \
             FROM coverage JOIN insurance_plan plan ON plan.id = coverage.insurance_plan_id \
             WHERE coverage.id = ?1 AND coverage.chart_id = ?2",
            params![claim.coverage_id, claim.chart_id],
            |row| {
                let effective_from: SqlDate = row.get(1)?;
                let effective_to: Option<SqlDate> = row.get(2)?;
                let ordinal: String = row.get(3)?;
                let plan_kind: String = row.get(5)?;
                Ok(CoverageOnChart {
                    id: claim.coverage_id.to_string(),
                    insurance_plan_id: row.get(4)?,
                    plan_kind: PlanKind::parse(&plan_kind).ok_or(rusqlite::Error::InvalidQuery)?,
                    primary: ordinal == PRIMARY_ORDINAL,
                    fee_schedule_id: row.get(6)?,
                    allowed_fee_schedule_id: row.get(0)?,
                    effective_from: effective_from.0,
                    effective_to: effective_to.map(|date| date.0),
                })
            },
        )
        .optional()
}

fn claimed_procedure(db: &Db, procedure_id: &str) -> rusqlite::Result<Option<ClaimedProcedure>> {
    db.conn()
        .query_row(
            "SELECT id, chart_id, procedure_code_id, office_id, provider_id, service_date, \
                    status, fee_cents \
             FROM procedure WHERE id = ?1",
            [procedure_id],
            |row| {
                let service_date: SqlDate = row.get(5)?;
                Ok(ClaimedProcedure {
                    id: row.get(0)?,
                    chart_id: row.get(1)?,
                    procedure_code_id: row.get(2)?,
                    office_id: row.get(3)?,
                    provider_id: row.get(4)?,
                    service_date: service_date.0,
                    status: row.get(6)?,
                    fee_cents: row.get(7)?,
                })
            },
        )
        .optional()
}

fn claimable_procedure(
    db: &Db,
    chart_id: &str,
    procedure_id: &str,
) -> Result<ClaimedProcedure, ClaimError> {
    let procedure = claimed_procedure(db, procedure_id)?.ok_or(ClaimError::UnknownProcedure)?;
    if procedure.chart_id != chart_id {
        return Err(ClaimError::ProcedureOnAnotherChart);
    }
    if !counts(&procedure.status) {
        return Err(ClaimError::ProcedureEnteredInError);
    }
    if procedure.status != COMPLETED_STATUS {
        return Err(ClaimError::ProcedureNotCompleted);
    }
    Ok(procedure)
}

fn frozen_line(
    db: &Db,
    claim: &NewClaim,
    coverage: &CoverageOnChart,
    procedure_id: &str,
) -> Result<FrozenLine, ClaimError> {
    let procedure = claimable_procedure(db, claim.chart_id, procedure_id)?;
    if procedure_on_active_claim(db, &procedure.id)? {
        return Err(ClaimError::ProcedureOnActiveClaim);
    }
    freeze(db, coverage, &procedure)
}

fn freeze(
    db: &Db,
    coverage: &CoverageOnChart,
    procedure: &ClaimedProcedure,
) -> Result<FrozenLine, ClaimError> {
    let fee_cents = procedure.fee_cents.ok_or(ClaimError::ProcedureHasNoFee)?;
    if !coverage_in_force(coverage, procedure.service_date) {
        return Err(ClaimError::CoverageNotInForce);
    }
    let allowed_cents = allowed_cents(db, coverage, procedure, fee_cents)?;
    let effective_allowed_schedule = resolve_plan_allowed_fee_schedule_id(
        db,
        &coverage.insurance_plan_id,
        &procedure.office_id,
        coverage.allowed_fee_schedule_id.as_deref(),
    )?;
    let in_network = if coverage.is_dhmo() {
        true
    } else {
        provider_is_in_network(
            db,
            &procedure.provider_id,
            &coverage.insurance_plan_id,
            effective_allowed_schedule.as_deref(),
        )?
    };
    let description = revision_as_of(db, &procedure.procedure_code_id, procedure.service_date)?
        .map(|revision| revision.description);
    let clinical_warning = perio::d4910_claim_line_warning(
        db,
        &procedure.chart_id,
        &coverage.insurance_plan_id,
        &procedure.procedure_code_id,
        procedure.service_date,
    )?;
    Ok(FrozenLine {
        procedure_id: procedure.id.clone(),
        procedure_code_id: procedure.procedure_code_id.clone(),
        service_date: procedure.service_date,
        fee_cents,
        allowed_cents,
        in_network,
        description,
        clinical_warning,
    })
}

fn frozen_attachment(db: &Db, claim: &NewClaim, document_id: &str) -> Result<String, ClaimError> {
    frozen_attachment_on_chart(db, claim.chart_id, document_id)
}

fn frozen_attachment_on_chart(
    db: &Db,
    chart_id: &str,
    document_id: &str,
) -> Result<String, ClaimError> {
    let document = load_document(db, document_id)?.ok_or(ClaimError::UnknownDocument)?;
    if document.chart_id != chart_id {
        return Err(ClaimError::DocumentOnAnotherChart);
    }
    if document.status != REGISTERED_STATUS {
        return Err(ClaimError::DocumentNotRegistered);
    }
    #[derive(serde::Serialize)]
    struct AttachmentPayload<'a> {
        document_id: &'a str,
        relative_path: &'a str,
        checksum: &'a str,
    }
    Ok(crate::db::to_json(&AttachmentPayload {
        document_id: &document.id,
        relative_path: &document.relative_path,
        checksum: &document.checksum,
    })?)
}

pub(super) fn attach_documents(
    db: &Db,
    request: &CommandRequest,
    claim_id: &str,
    document_ids: &[&str],
    command_id: &Command,
) -> Result<String, ClaimError> {
    let claim = load_claim(db, claim_id)?.ok_or(ClaimError::UnknownClaim)?;
    let owner = writable_chart(db, &claim.chart_id).map_err(ClaimError::Chart)?;
    require_transition(&claim, ClaimEvent::Revised)?;
    if document_ids.is_empty() {
        return Err(ClaimError::NoDocuments);
    }
    let current = current_payload(db, claim_id)?;
    let existing = existing_attachments(db, &current)?;
    let mut seen_ids: Vec<String> = existing.iter().map(|(id, _)| id.clone()).collect();
    let mut attachments: Vec<String> = existing.into_iter().map(|(_, json)| json).collect();
    for document_id in document_ids {
        let frozen = frozen_attachment_on_chart(db, &claim.chart_id, document_id)?;
        if !seen_ids
            .iter()
            .any(|existing_id| existing_id == document_id)
        {
            seen_ids.push((*document_id).to_string());
            attachments.push(frozen);
        }
    }
    let attachments_json = format!("[{}]", attachments.join(","));
    let payload: String = db.conn().query_row(
        "SELECT json_object('attachments', json(?1))",
        [attachments_json],
        |row| row.get(0),
    )?;
    let event_id = chart_events::append_event(
        db,
        command_id,
        db.now_utc(),
        &NewEvent {
            chart_id: &claim.chart_id,
            stream_type: StreamType::Claim,
            stream_id: claim_id,
            event_type: REVISED_EVENT,
            schema_version: SCHEMA_VERSION,
            payload: &payload,
        },
    )?;
    commands::audit_success(
        db,
        request,
        ATTACH_CLAIM_DOCUMENTS,
        CLAIM_TABLE,
        claim_id,
        Some(&owner.patient_id),
        command_id,
    )?;
    Ok(event_id)
}

fn latest_srp_service_date(db: &Db, lines: &[FrozenLine]) -> rusqlite::Result<Option<NaiveDate>> {
    let mut latest: Option<NaiveDate> = None;
    for line in lines {
        let code_row: Option<(String, Option<String>)> = db
            .conn()
            .query_row(
                "SELECT code, history_kind FROM procedurecode WHERE id = ?1",
                [&line.procedure_code_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        if let Some((code, history_kind)) = code_row
            && perio_rules::is_srp_code(&code, history_kind.as_deref())
        {
            latest =
                Some(latest.map_or(line.service_date, |current| current.max(line.service_date)));
        }
    }
    Ok(latest)
}

fn has_perio_chart_document(db: &Db, document_ids: &[&str]) -> rusqlite::Result<bool> {
    for document_id in document_ids {
        if let Some(doc) = load_document(db, document_id)?
            && doc.status == REGISTERED_STATUS
            && doc.kind == DocumentKind::PerioChart.as_str()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn auto_attach_perio_chart(
    db: &Db,
    chart_id: &str,
    service_date: NaiveDate,
    command_id: &Command,
) -> Result<Option<String>, ClaimError> {
    perio::auto_attach_perio_chart_document(db, chart_id, service_date, command_id).map_err(
        |failure| match failure {
            crate::documents::DocumentError::Database(err) => ClaimError::Database(err),
            crate::documents::DocumentError::Chart(err) => ClaimError::Chart(err),
            _ => ClaimError::UnknownDocument,
        },
    )
}

pub(super) fn auto_attach_perio_chart_before_submit(
    db: &Db,
    claim: &ClaimProjection,
    command_id: &Command,
) -> Result<(), ClaimError> {
    let current = current_payload(db, &claim.id)?;
    let existing = existing_attachments(db, &current)?;
    let existing_ids: Vec<&str> = existing.iter().map(|(id, _)| id.as_str()).collect();
    if has_perio_chart_document(db, &existing_ids)? {
        return Ok(());
    }
    let mut srp_date: Option<NaiveDate> = None;
    for line in &claim.lines {
        let row: Option<(String, Option<String>, SqlDate)> = db
            .conn()
            .query_row(
                "SELECT code.code, code.history_kind, procedure.service_date \
                 FROM procedure JOIN procedurecode code ON code.id = procedure.procedure_code_id \
                 WHERE procedure.id = ?1",
                [&line.procedure_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        if let Some((code, history_kind, service_date)) = row
            && perio_rules::is_srp_code(&code, history_kind.as_deref())
        {
            srp_date = Some(srp_date.map_or(service_date.0, |current| current.max(service_date.0)));
        }
    }
    let Some(srp_date) = srp_date else {
        return Ok(());
    };
    let Some(document_id) = auto_attach_perio_chart(db, &claim.chart_id, srp_date, command_id)?
    else {
        return Ok(());
    };
    let frozen = frozen_attachment_on_chart(db, &claim.chart_id, &document_id)?;
    let mut attachments: Vec<String> = existing.into_iter().map(|(_, json)| json).collect();
    attachments.push(frozen);
    let attachments_json = format!("[{}]", attachments.join(","));
    let payload: String = db.conn().query_row(
        "SELECT json_object('attachments', json(?1))",
        [attachments_json],
        |row| row.get(0),
    )?;
    chart_events::append_event(
        db,
        command_id,
        db.now_utc(),
        &NewEvent {
            chart_id: &claim.chart_id,
            stream_type: StreamType::Claim,
            stream_id: &claim.id,
            event_type: REVISED_EVENT,
            schema_version: SCHEMA_VERSION,
            payload: &payload,
        },
    )?;
    Ok(())
}

fn existing_attachments(db: &Db, payload: &str) -> rusqlite::Result<Vec<(String, String)>> {
    let mut statement = db.conn().prepare(
        "SELECT json_extract(value, '$.document_id'), value \
         FROM json_each(?1, '$.attachments') \
         WHERE json_extract(value, '$.document_id') IS NOT NULL \
         ORDER BY CAST(key AS INTEGER)",
    )?;
    statement
        .query_map([payload], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect()
}

fn coverage_in_force(coverage: &CoverageOnChart, service_date: NaiveDate) -> bool {
    coverage.effective_from <= service_date
        && coverage
            .effective_to
            .is_none_or(|effective_to| service_date < effective_to)
}

fn allowed_cents(
    db: &Db,
    coverage: &CoverageOnChart,
    procedure: &ClaimedProcedure,
    fee_cents: i64,
) -> Result<i64, ClaimError> {
    if coverage.is_dhmo() {
        let Some(schedule_id) = coverage.dhmo_schedule_id() else {
            return Ok(fee_cents);
        };
        return Ok(find_fee_cents(
            db,
            schedule_id,
            &procedure.procedure_code_id,
            &procedure.office_id,
            &procedure.provider_id,
            procedure.service_date,
        )?
        .unwrap_or(fee_cents));
    }
    let Some(allowed_fee_schedule_id) = resolve_plan_allowed_fee_schedule_id(
        db,
        &coverage.insurance_plan_id,
        &procedure.office_id,
        coverage.allowed_fee_schedule_id.as_deref(),
    )?
    else {
        return Ok(fee_cents);
    };
    find_fee_cents(
        db,
        &allowed_fee_schedule_id,
        &procedure.procedure_code_id,
        &procedure.office_id,
        &procedure.provider_id,
        procedure.service_date,
    )?
    .ok_or(ClaimError::NoAllowedFee)
}

fn procedure_tooth(db: &Db, procedure_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT tooth FROM anatomical_target WHERE procedure_id = ?1 ORDER BY id LIMIT 1",
            [procedure_id],
            |row| row.get(0),
        )
        .optional()
        .map(Option::flatten)
}

fn linked_predetermination(
    db: &Db,
    chart_id: &str,
    coverage: &CoverageOnChart,
    lines: &[FrozenLine],
) -> rusqlite::Result<Option<(String, String)>> {
    for line in lines {
        if let Some(plan_item_id) =
            chart_events::plan::procedure_plan_item_id(db, &line.procedure_id)?
            && let Some(target) = predeterminations::latest_for_plan_item(
                db,
                chart_id,
                &coverage.id,
                &coverage.insurance_plan_id,
                &plan_item_id,
            )?
        {
            return Ok(Some((target.predetermination_id, target.number)));
        }
    }
    for line in lines {
        let tooth = procedure_tooth(db, &line.procedure_id)?;
        if let Some(target) = predeterminations::latest_for_code_and_tooth(
            db,
            chart_id,
            &coverage.id,
            &coverage.insurance_plan_id,
            &line.procedure_code_id,
            tooth.as_deref(),
        )? {
            return Ok(Some((target.predetermination_id, target.number)));
        }
    }
    Ok(None)
}

fn created_payload(
    db: &Db,
    claim: &NewClaim,
    claim_kind: ClaimKind,
    lines: &[String],
    attachments: &[String],
    fee_cents: i64,
    predetermination: Option<&(String, String)>,
) -> rusqlite::Result<String> {
    let service_office_id: Option<String> = match claim.procedure_ids.first() {
        Some(procedure_id) => db
            .conn()
            .query_row(
                "SELECT office_id FROM procedure WHERE id = ?1",
                [procedure_id],
                |row| row.get(0),
            )
            .optional()?,
        None => None,
    };
    let identity: String = db
        .conn()
        .query_row(IDENTITY_JSON, [claim.chart_id], |row| row.get(0))?;
    let coverage: String = db.conn().query_row(
        COVERAGE_JSON,
        params![claim.coverage_id, service_office_id],
        |row| row.get(0),
    )?;
    let lines_json = format!("[{}]", lines.join(","));
    let attachments_json = format!("[{}]", attachments.join(","));
    let billing: String = db.conn().query_row(
        BILLING_JSON,
        params![claim.chart_id, PLACE_OF_SERVICE, service_office_id],
        |row| row.get(0),
    )?;
    let payload: String = db.conn().query_row(
        "SELECT json_object('identity', json(?1), 'coverage', json(?2), 'billing', json(?6), \
                            'lines', json(?3), 'fee_cents', ?4, 'attachments', json(?5), \
                            'claim_kind', ?7)",
        params![
            identity,
            coverage,
            lines_json,
            fee_cents,
            attachments_json,
            billing,
            claim_kind.as_str()
        ],
        |row| row.get(0),
    )?;
    match predetermination {
        Some((predetermination_id, predetermination_number)) => db.conn().query_row(
            "SELECT json_insert(?1, '$.predetermination_id', ?2, '$.predetermination_number', ?3)",
            params![payload, predetermination_id, predetermination_number],
            |row| row.get(0),
        ),
        None => Ok(payload),
    }
}

pub(crate) fn refreeze_line(
    db: &Db,
    command_id: &Command,
    procedure_id: &str,
) -> Result<(), ClaimError> {
    let Some(claim) = draft_claim_of(db, procedure_id)? else {
        return Ok(());
    };
    if claim.follows_claim_id.is_some() {
        return refreeze_follow_line(db, command_id, procedure_id, &claim);
    }
    let coverage = coverage_on_chart(
        db,
        &NewClaim {
            chart_id: &claim.chart_id,
            coverage_id: &claim.coverage_id,
            procedure_ids: &[],
        },
    )?
    .ok_or(ClaimError::UnknownCoverage)?;
    let procedure = claimable_procedure(db, &claim.chart_id, procedure_id)?;
    let line = freeze(db, &coverage, &procedure)?;
    let shared: Vec<(String, String, NaiveDate, Line)> = claim
        .lines
        .iter()
        .map(|claimed| {
            if claimed.procedure_id == procedure_id {
                Ok((
                    line.procedure_id.clone(),
                    line.procedure_code_id.clone(),
                    line.service_date,
                    line.as_line(),
                ))
            } else {
                let other = claimed_procedure(db, &claimed.procedure_id)?
                    .ok_or(ClaimError::UnknownProcedure)?;
                let in_network = provider_is_in_network(
                    db,
                    &other.provider_id,
                    &coverage.insurance_plan_id,
                    coverage.allowed_fee_schedule_id.as_deref(),
                )?;
                Ok((
                    claimed.procedure_id.clone(),
                    claimed.procedure_code_id.clone(),
                    other.service_date,
                    Line {
                        fee_cents: claimed.fee_cents,
                        allowed_cents: claimed.allowed_cents,
                        in_network,
                    },
                ))
            }
        })
        .collect::<Result<Vec<_>, ClaimError>>()?;
    let shared_expectations: Vec<ClaimLineExpectation<'_>> = shared
        .iter()
        .map(|(id, code_id, service_date, line)| ClaimLineExpectation {
            procedure_id: id,
            procedure_code_id: code_id,
            service_date: *service_date,
            line: *line,
        })
        .collect();
    let expected = expectations(db, &claim.chart_id, &coverage, &shared_expectations)?;
    let fee_cents: i64 = shared.iter().map(|(_, _, _, line)| line.fee_cents).sum();
    let mut line_json = None;
    let mut shared_expected = Vec::new();
    for (claimed, expected_line) in claim.lines.iter().zip(&expected) {
        if claimed.procedure_id == procedure_id {
            line_json = Some(line.json(db, *expected_line)?);
        } else {
            #[derive(serde::Serialize)]
            struct SharedExpectedPayload<'a> {
                procedure_id: &'a str,
                expected_cents: Option<i64>,
                expected_deductible_cents: Option<i64>,
            }
            shared_expected.push(crate::db::to_json(&SharedExpectedPayload {
                procedure_id: &claimed.procedure_id,
                expected_cents: expected_line.expected_cents,
                expected_deductible_cents: expected_line.expected_deductible_cents,
            })?);
        }
    }
    let payload: String = db.conn().query_row(
        "SELECT CASE WHEN ?4 IS NULL THEN base.payload \
                ELSE json_insert(base.payload, '$.shared_expected', json(?4)) END \
         FROM (SELECT json_object('procedure_id', ?1, 'line', json(?2), 'fee_cents', ?3) \
               AS payload) base",
        params![
            procedure_id,
            line_json,
            fee_cents,
            (!shared_expected.is_empty()).then(|| format!("[{}]", shared_expected.join(",")))
        ],
        |row| row.get(0),
    )?;
    chart_events::append_event(
        db,
        command_id,
        db.now_utc(),
        &NewEvent {
            chart_id: &claim.chart_id,
            stream_type: StreamType::Claim,
            stream_id: &claim.id,
            event_type: REVISED_EVENT,
            schema_version: SCHEMA_VERSION,
            payload: &payload,
        },
    )?;
    Ok(())
}

fn refreeze_follow_line(
    db: &Db,
    command_id: &Command,
    procedure_id: &str,
    claim: &ClaimProjection,
) -> Result<(), ClaimError> {
    let followed_id = claim
        .follows_claim_id
        .as_deref()
        .ok_or(ClaimError::UnknownClaim)?;
    require_follow_line_unchanged(db, followed_id, procedure_id)?;
    let coverage = coverage_on_chart(
        db,
        &NewClaim {
            chart_id: &claim.chart_id,
            coverage_id: &claim.coverage_id,
            procedure_ids: &[],
        },
    )?
    .ok_or(ClaimError::UnknownCoverage)?;
    let procedure = claimed_procedure(db, procedure_id)?.ok_or(ClaimError::UnknownProcedure)?;
    if !coverage_in_force(&coverage, procedure.service_date) {
        return Err(ClaimError::FollowClaimLineChanged);
    }
    let stored = claim
        .lines
        .iter()
        .find(|line| line.procedure_id == procedure_id)
        .ok_or(ClaimError::ProcedureNotOnClaim)?;
    let description = revision_as_of(db, &procedure.procedure_code_id, procedure.service_date)?
        .map(|revision| revision.description);
    let in_network = if coverage.is_dhmo() {
        true
    } else {
        provider_is_in_network(
            db,
            &procedure.provider_id,
            &coverage.insurance_plan_id,
            coverage.allowed_fee_schedule_id.as_deref(),
        )?
    };
    let line = FrozenLine {
        procedure_id: procedure.id,
        procedure_code_id: procedure.procedure_code_id,
        service_date: procedure.service_date,
        fee_cents: stored.fee_cents,
        allowed_cents: stored.allowed_cents,
        in_network,
        description,
        clinical_warning: stored.clinical_warning.clone(),
    };
    let fresh = line.json(
        db,
        ExpectedLine {
            expected_cents: stored.expected_cents,
            expected_deductible_cents: stored.expected_deductible_cents,
        },
    )?;
    let created =
        chart_events::first_payload_of_type(db, StreamType::Claim, &claim.id, CREATED_EVENT)?;
    let line_json: String = db.conn().query_row(
        "SELECT json_insert(?1, '$.billed_cents', json_extract(kept.value, '$.billed_cents'), \
                '$.procedure_fee_cents', json_extract(kept.value, '$.procedure_fee_cents'), \
                '$.prior', json(json_extract(kept.value, '$.prior'))) \
         FROM json_each(?2, '$.lines') kept \
         WHERE json_extract(kept.value, '$.procedure_id') = ?3",
        params![fresh, created, procedure_id],
        |row| row.get(0),
    )?;
    let payload: String = db.conn().query_row(
        "SELECT json_object('procedure_id', ?1, 'line', json(?2), 'fee_cents', ?3)",
        params![procedure_id, line_json, claim.fee_cents],
        |row| row.get(0),
    )?;
    chart_events::append_event(
        db,
        command_id,
        db.now_utc(),
        &NewEvent {
            chart_id: &claim.chart_id,
            stream_type: StreamType::Claim,
            stream_id: &claim.id,
            event_type: REVISED_EVENT,
            schema_version: SCHEMA_VERSION,
            payload: &payload,
        },
    )?;
    Ok(())
}

fn require_follow_line_unchanged(
    db: &Db,
    followed_id: &str,
    procedure_id: &str,
) -> Result<(), ClaimError> {
    let followed = load_claim(db, followed_id)?.ok_or(ClaimError::UnknownClaim)?;
    let earlier = followed
        .lines
        .iter()
        .find(|line| line.procedure_id == procedure_id)
        .ok_or(ClaimError::ProcedureNotOnClaim)?;
    let procedure = claimed_procedure(db, procedure_id)?.ok_or(ClaimError::UnknownProcedure)?;
    if procedure.fee_cents == Some(earlier.fee_cents)
        && procedure.procedure_code_id == earlier.procedure_code_id
    {
        Ok(())
    } else {
        Err(ClaimError::FollowClaimLineChanged)
    }
}

fn draft_claim_of(db: &Db, procedure_id: &str) -> rusqlite::Result<Option<ClaimProjection>> {
    let claim_id: Option<String> = db
        .conn()
        .query_row(
            &format!(
                "SELECT claim.id FROM claim \
                 JOIN claim_line line ON line.claim_id = claim.id \
                 WHERE line.procedure_id = ?1 AND claim.status IN ({})",
                ClaimState::sql_list(ClaimState::is_draft)
            ),
            params![procedure_id],
            |row| row.get(0),
        )
        .optional()?;
    claim_id
        .map(|claim_id| load_claim(db, &claim_id))
        .transpose()
        .map(Option::flatten)
}
