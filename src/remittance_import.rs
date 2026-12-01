use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{OptionalExtension, params};

use crate::claims::{
    ClaimEvent, ClaimProjection, ClaimState, InsurerPaymentMethod, load_claim, read_state,
    transition,
};
use crate::commands::{self, CommandError, ReadOutcome, ReadTarget, Reader};
use crate::db::Db;
use crate::messaging::{NewInboxMessage, store_inbox};
use crate::permissions::{self, Access, Permission};
use crate::remittance::{
    self, Adjustment, PaymentMethod, ProviderAdjustment, Remittance, RemittanceClaim,
    RemittanceError, RemittanceLine,
};

const IMPORT_REMITTANCE: &str = "import_remittance";
const INBOX_SOURCE: &str = "file";
const INBOX_KIND: &str = "835";
const INBOX_TABLE: &str = "inbox_message";
const KEY_PREFIX: &str = "835";
const CONTRACTUAL_GROUP: &str = "CO";
const PATIENT_GROUP: &str = "PR";
const PREDETERMINATION_AMOUNT_REASON: &str = "101";
const STATUS_DENIED: &str = "4";
const STATUS_REVERSAL: &str = "22";
const STATUS_FORWARDED: &str = "23";
const STATUS_PREDETERMINATION: &str = "25";
const PAID_STATUSES: [&str; 6] = ["1", "2", "3", "19", "20", "21"];
const ADJUDICATE: Access = Access {
    permission: Permission::ClaimAdjudicate,
    office_id: None,
};
const POST_PAYMENT: Access = Access {
    permission: Permission::ClaimPostPayment,
    office_id: None,
};

#[derive(Debug)]
pub enum ImportError {
    Remittance(RemittanceError),
    Command(CommandError),
}

impl From<CommandError> for ImportError {
    fn from(failure: CommandError) -> Self {
        ImportError::Command(failure)
    }
}

impl From<rusqlite::Error> for ImportError {
    fn from(failure: rusqlite::Error) -> Self {
        ImportError::Command(CommandError::Database(failure))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Imported {
    pub remittances: Vec<ImportedRemittance>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedRemittance {
    pub inbox_message_id: String,
    pub trace: String,
    pub payer_name: String,
    pub payer_id: String,
    pub method: PaymentMethod,
    pub total_cents: i64,
    pub paid_on: chrono::NaiveDate,
    pub provider_adjustments: Vec<ProviderAdjustment>,
    pub proposals: Vec<Proposal>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposal {
    pub control_number: String,
    pub idempotency_key: String,
    pub patient_id: Option<String>,
    pub patient_name: String,
    pub outcome: Outcome,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Eob(EobProposal),
    Denial(DenialProposal),
    Predetermination(PredeterminationProposal),
    ByHand { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EobProposal {
    pub claim_id: String,
    pub carrier: String,
    pub office_id: String,
    pub method: InsurerPaymentMethod,
    pub lines: Vec<EobLineProposal>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EobLineProposal {
    pub procedure_id: String,
    pub code: String,
    pub allowed_cents: i64,
    pub write_off_cents: i64,
    pub paid_cents: i64,
    pub patient_cents: i64,
    pub open_cents: i64,
    pub reason_codes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DenialProposal {
    pub claim_id: String,
    pub carrier: String,
    pub code: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PredeterminationProposal {
    pub request_id: String,
    pub coverage_id: String,
    pub plan_item_ids: Vec<String>,
    pub number: String,
    pub approved_cents: i64,
}

struct Patient {
    id: String,
    name: String,
}

struct LineFacts {
    procedure_id: String,
    code: String,
    owed_cents: i64,
}

struct RequestFacts {
    chart_id: String,
    office_id: String,
    coverage_id: String,
    plan_item_ids: Vec<String>,
    answered: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LineOutcome {
    paid_cents: i64,
    write_off_cents: i64,
    patient_cents: i64,
    allowed_cents: Option<i64>,
    reason_codes: Vec<String>,
}

enum Kind {
    Payment,
    Denial,
    Reversal,
    Forwarded,
    Other,
}

pub fn import_remittance(db: &Db, reader: &Reader, text: &str) -> Result<Imported, ImportError> {
    commands::authorize_read(db, reader, IMPORT_REMITTANCE, ADJUDICATE, ReadTarget::Query)?;
    commands::authorize_read(
        db,
        reader,
        IMPORT_REMITTANCE,
        POST_PAYMENT,
        ReadTarget::Query,
    )?;
    let parsed = remittance::parse(text).map_err(ImportError::Remittance)?;
    Ok(commands::read(
        db,
        reader,
        IMPORT_REMITTANCE,
        POST_PAYMENT,
        ReadTarget::Query,
        |db| import(db, reader, text, &parsed),
    )?)
}

fn import(
    db: &Db,
    reader: &Reader,
    text: &str,
    parsed: &[Remittance],
) -> rusqlite::Result<Imported> {
    let mut remittances = Vec::new();
    let mut named: BTreeSet<String> = BTreeSet::new();
    let mut numbered: BTreeMap<String, usize> = BTreeMap::new();
    for remittance in parsed {
        let external_id = format!("{}:{}", remittance.payer_id, remittance.trace);
        let stored = store_inbox(
            db,
            &NewInboxMessage {
                source: INBOX_SOURCE,
                external_id: &external_id,
                kind: INBOX_KIND,
                body: text,
            },
        )?;
        let first_index = numbered.entry(external_id.clone()).or_insert(0);
        let proposals = propose(db, reader.user_id, remittance, *first_index)?;
        *first_index += remittance.claims.len();
        for patient_id in proposals
            .iter()
            .filter_map(|proposal| proposal.patient_id.as_deref())
        {
            if named.insert(patient_id.to_string()) {
                commands::audit_read(
                    db,
                    reader.user_id,
                    IMPORT_REMITTANCE,
                    INBOX_TABLE,
                    &stored.id,
                    Some(patient_id),
                    ReadOutcome::Success,
                )?;
            }
        }
        remittances.push(ImportedRemittance {
            inbox_message_id: stored.id,
            trace: remittance.trace.clone(),
            payer_name: remittance.payer_name.clone(),
            payer_id: remittance.payer_id.clone(),
            method: remittance.method,
            total_cents: remittance.total_cents,
            paid_on: remittance.paid_on,
            provider_adjustments: remittance.provider_adjustments.clone(),
            proposals,
        });
    }
    Ok(Imported { remittances })
}

fn propose(
    db: &Db,
    user_id: &str,
    remittance: &Remittance,
    first_index: usize,
) -> rusqlite::Result<Vec<Proposal>> {
    let netted = is_netted(remittance);
    let mut proposals = Vec::new();
    for (index, claim) in remittance.claims.iter().enumerate() {
        let (patient, outcome) = outcome_for(db, user_id, remittance, claim, netted)?;
        proposals.push(Proposal {
            control_number: claim.control_number.clone(),
            idempotency_key: format!(
                "{KEY_PREFIX}:{}:{}:{}",
                remittance.payer_id,
                remittance.trace,
                first_index + index + 1
            ),
            patient_name: match &patient {
                Some(patient) => patient.name.clone(),
                None => format!("{} {}", claim.patient_first_name, claim.patient_last_name),
            },
            patient_id: patient.map(|patient| patient.id),
            outcome,
        });
    }
    Ok(proposals)
}

fn is_netted(remittance: &Remittance) -> bool {
    !remittance.provider_adjustments.is_empty()
        || remittance
            .claims
            .iter()
            .any(|claim| claim.status == STATUS_REVERSAL)
}

fn held_at(db: &Db, user_id: &str, office_ids: &[String]) -> rusqlite::Result<bool> {
    for permission in [Permission::ClaimAdjudicate, Permission::ClaimPostPayment] {
        for access in commands::accesses_at(permission, office_ids) {
            if !permissions::permits(db, user_id, &access)? {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

fn claim_offices(db: &Db, claim_id: &str) -> rusqlite::Result<Vec<String>> {
    db.conn()
        .prepare(
            "SELECT DISTINCT procedure.office_id FROM claim_line \
             JOIN procedure ON procedure.id = claim_line.procedure_id \
             WHERE claim_line.claim_id = ?1 ORDER BY procedure.office_id",
        )?
        .query_map([claim_id], |row| row.get(0))?
        .collect()
}

fn by_hand(reason: String) -> Outcome {
    Outcome::ByHand { reason }
}

fn unmatched(claim: &RemittanceClaim) -> Outcome {
    by_hand(format!(
        "No claim matches {}. Post it by hand.",
        claim.control_number
    ))
}

fn outcome_for(
    db: &Db,
    user_id: &str,
    remittance: &Remittance,
    claim: &RemittanceClaim,
    netted: bool,
) -> rusqlite::Result<(Option<Patient>, Outcome)> {
    if claim.status == STATUS_PREDETERMINATION {
        return predetermination_outcome(db, user_id, claim);
    }
    let Some(stored) = load_claim(db, &claim.control_number)? else {
        return Ok((None, unmatched(claim)));
    };
    if !held_at(db, user_id, &claim_offices(db, &stored.id)?)? {
        return Ok((None, unmatched(claim)));
    }
    let patient = patient_of_chart(db, &stored.chart_id)?;
    let outcome = match kind_of(claim) {
        Kind::Reversal => by_hand(format!(
            "The payer reversed its earlier payment of {} on this claim. Post it by hand.",
            dollars(claim.paid_cents.abs())
        )),
        Kind::Forwarded => {
            by_hand("The payer forwarded this claim to another payer. Post it by hand.".to_string())
        }
        Kind::Other => by_hand(format!(
            "The payer sent claim status {}. Post it by hand.",
            claim.status
        )),
        Kind::Payment if netted => by_hand(format!(
            "This payment was netted against a reversal or provider adjustment; the deposit is {}.",
            dollars(remittance.total_cents)
        )),
        Kind::Payment => eob_outcome(db, remittance, claim, &stored)?,
        Kind::Denial => denial_outcome(db, claim, &stored)?,
    };
    Ok((patient, outcome))
}

fn kind_of(claim: &RemittanceClaim) -> Kind {
    match claim.status.as_str() {
        STATUS_DENIED => Kind::Denial,
        STATUS_REVERSAL => Kind::Reversal,
        STATUS_FORWARDED => Kind::Forwarded,
        status if PAID_STATUSES.contains(&status) => {
            if claim.paid_cents == 0 && group_cents(claim, PATIENT_GROUP) == 0 {
                Kind::Denial
            } else {
                Kind::Payment
            }
        }
        _ => Kind::Other,
    }
}

fn all_adjustments(claim: &RemittanceClaim) -> impl Iterator<Item = &Adjustment> {
    claim
        .adjustments
        .iter()
        .chain(claim.lines.iter().flat_map(|line| line.adjustments.iter()))
}

fn group_cents(claim: &RemittanceClaim, group: &str) -> i64 {
    all_adjustments(claim)
        .filter(|adjustment| adjustment.group == group)
        .map(|adjustment| adjustment.amount_cents)
        .sum()
}

fn patient_of_chart(db: &Db, chart_id: &str) -> rusqlite::Result<Option<Patient>> {
    db.conn()
        .query_row(
            "SELECT patient.id, person.first_name, person.last_name FROM chart \
             JOIN patient ON patient.id = chart.patient_id \
             JOIN person ON person.id = patient.person_id WHERE chart.id = ?1",
            [chart_id],
            |row| {
                let first: String = row.get(1)?;
                let last: String = row.get(2)?;
                Ok(Patient {
                    id: row.get(0)?,
                    name: format!("{first} {last}"),
                })
            },
        )
        .optional()
}

fn dollars(cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    let magnitude = cents.unsigned_abs();
    format!("{sign}${}.{:02}", magnitude / 100, magnitude % 100)
}

fn not_waiting(claim: &ClaimProjection, event: ClaimEvent) -> rusqlite::Result<Option<Outcome>> {
    let state = read_state(&claim.status)?;
    let first_adjudication = event != ClaimEvent::Adjudicated || state != ClaimState::Adjudicated;
    if first_adjudication && transition(Some(state), event, &claim.context()).is_ok() {
        return Ok(None);
    }
    Ok(Some(by_hand(format!(
        "This claim is {}, so it is not waiting for the payer. Post it by hand.",
        claim.status
    ))))
}

fn carrier_name(db: &Db, carrier_id: &str) -> rusqlite::Result<String> {
    db.conn().query_row(
        "SELECT name FROM carrier WHERE id = ?1",
        [carrier_id],
        |row| row.get(0),
    )
}

fn claim_office(db: &Db, claim_id: &str) -> rusqlite::Result<String> {
    db.conn().query_row(
        "SELECT MIN(procedure.office_id) FROM claim_line \
         JOIN procedure ON procedure.id = claim_line.procedure_id WHERE claim_line.claim_id = ?1",
        [claim_id],
        |row| row.get(0),
    )
}

fn line_facts(db: &Db, claim: &ClaimProjection) -> rusqlite::Result<Vec<LineFacts>> {
    claim
        .lines
        .iter()
        .map(|line| {
            Ok(LineFacts {
                procedure_id: line.procedure_id.clone(),
                code: db.conn().query_row(
                    "SELECT code FROM procedurecode WHERE id = ?1",
                    [&line.procedure_code_id],
                    |row| row.get(0),
                )?,
                owed_cents: line.owed_to_payer_cents(),
            })
        })
        .collect()
}

fn eob_outcome(
    db: &Db,
    remittance: &Remittance,
    claim: &RemittanceClaim,
    stored: &ClaimProjection,
) -> rusqlite::Result<Outcome> {
    if let Some(refusal) = not_waiting(stored, ClaimEvent::Adjudicated)? {
        return Ok(refusal);
    }
    let facts = line_facts(db, stored)?;
    Ok(match map_lines(claim, &facts) {
        Ok(lines) => Outcome::Eob(EobProposal {
            claim_id: stored.id.clone(),
            carrier: carrier_name(db, &stored.carrier_id)?,
            office_id: claim_office(db, &stored.id)?,
            method: match remittance.method {
                PaymentMethod::Eft => InsurerPaymentMethod::Eft,
                PaymentMethod::Check | PaymentMethod::NoPayment => InsurerPaymentMethod::Check,
            },
            lines,
        }),
        Err(reason) => by_hand(reason),
    })
}

fn refuse_unmappable(claim: &RemittanceClaim, facts: &[LineFacts]) -> Result<(), String> {
    if claim.lines.is_empty() {
        return Err(
            "The remittance lists no services for this claim. Post it by hand.".to_string(),
        );
    }
    if let Some(first) = claim.adjustments.first() {
        return Err(format!(
            "The payer adjusted this claim as a whole ({} {}). Post it by hand.",
            first.code(),
            dollars(first.amount_cents)
        ));
    }
    let negative = claim.charge_cents < 0
        || claim.paid_cents < 0
        || claim
            .lines
            .iter()
            .any(|line| line.charge_cents < 0 || line.paid_cents < 0)
        || all_adjustments(claim).any(|adjustment| adjustment.amount_cents < 0);
    if negative {
        return Err(
            "The remittance has a negative amount on this claim. Post it by hand.".to_string(),
        );
    }
    match claim
        .lines
        .iter()
        .find(|line| !facts.iter().any(|fact| fact.code == line.submitted_code))
    {
        Some(line) => Err(format!(
            "The remittance pays {}, which is not on this claim. Post it by hand.",
            line.submitted_code
        )),
        None => Ok(()),
    }
}

fn services_for<'a>(claim: &'a RemittanceClaim, code: &str) -> Vec<&'a RemittanceLine> {
    claim
        .lines
        .iter()
        .filter(|line| line.submitted_code == code)
        .collect()
}

fn adjusted(services: &[&RemittanceLine], group: &str) -> i64 {
    services
        .iter()
        .flat_map(|line| line.adjustments.iter())
        .filter(|adjustment| adjustment.group == group)
        .map(|adjustment| adjustment.amount_cents)
        .sum()
}

fn combine(services: &[&RemittanceLine]) -> LineOutcome {
    let paid_cents = services.iter().map(|line| line.paid_cents).sum();
    let patient_cents = adjusted(services, PATIENT_GROUP);
    let denied = paid_cents == 0 && patient_cents == 0;
    let mut reason_codes: Vec<String> = Vec::new();
    for adjustment in services.iter().flat_map(|line| line.adjustments.iter()) {
        if !reason_codes.contains(&adjustment.code()) {
            reason_codes.push(adjustment.code());
        }
    }
    LineOutcome {
        paid_cents,
        write_off_cents: if denied {
            0
        } else {
            adjusted(services, CONTRACTUAL_GROUP)
        },
        patient_cents,
        allowed_cents: services.iter().map(|line| line.allowed_cents).sum(),
        reason_codes,
    }
}

fn outcome_of_code(
    claim: &RemittanceClaim,
    fact: &LineFacts,
    claim_lines_with_code: usize,
) -> Result<LineOutcome, String> {
    let services = services_for(claim, &fact.code);
    if services.is_empty() {
        return Err(format!(
            "{} is not on the remittance, so the payer may have bundled it. Post it by hand.",
            fact.code
        ));
    }
    if claim_lines_with_code == 1 {
        return Ok(combine(&services));
    }
    let outcomes: Vec<LineOutcome> = services.iter().map(|line| combine(&[line])).collect();
    if outcomes.len() == claim_lines_with_code
        && outcomes.iter().all(|outcome| *outcome == outcomes[0])
    {
        return Ok(outcomes[0].clone());
    }
    Err(format!(
        "The claim has {claim_lines_with_code} lines coded {} and the remittance does not say which is which. Post it by hand.",
        fact.code
    ))
}

fn map_lines(claim: &RemittanceClaim, facts: &[LineFacts]) -> Result<Vec<EobLineProposal>, String> {
    refuse_unmappable(claim, facts)?;
    let mut lines = Vec::new();
    for fact in facts {
        let same_code = facts.iter().filter(|other| other.code == fact.code).count();
        let outcome = outcome_of_code(claim, fact, same_code)?;
        let open_cents = fact.owed_cents
            - (outcome.write_off_cents + outcome.paid_cents + outcome.patient_cents);
        if open_cents < 0 {
            return Err(format!(
                "{}: the payer's amounts add up to more than the {} fee. Post it by hand.",
                fact.code,
                dollars(fact.owed_cents)
            ));
        }
        lines.push(EobLineProposal {
            procedure_id: fact.procedure_id.clone(),
            code: fact.code.clone(),
            allowed_cents: outcome
                .allowed_cents
                .unwrap_or(outcome.paid_cents + outcome.patient_cents),
            write_off_cents: outcome.write_off_cents,
            paid_cents: outcome.paid_cents,
            patient_cents: outcome.patient_cents,
            open_cents,
            reason_codes: outcome.reason_codes,
        });
    }
    Ok(lines)
}

fn denial_outcome(
    db: &Db,
    claim: &RemittanceClaim,
    stored: &ClaimProjection,
) -> rusqlite::Result<Outcome> {
    if let Some(refusal) = not_waiting(stored, ClaimEvent::Denied)? {
        return Ok(refusal);
    }
    let largest = all_adjustments(claim).reduce(|best, adjustment| {
        if adjustment.amount_cents > best.amount_cents {
            adjustment
        } else {
            best
        }
    });
    Ok(Outcome::Denial(DenialProposal {
        claim_id: stored.id.clone(),
        carrier: carrier_name(db, &stored.carrier_id)?,
        code: largest.map(Adjustment::code).unwrap_or_default(),
        text: denial_text(claim),
    }))
}

fn denial_text(claim: &RemittanceClaim) -> String {
    let mut parts: Vec<String> = all_adjustments(claim)
        .map(|adjustment| format!("{} {}", adjustment.code(), dollars(adjustment.amount_cents)))
        .collect();
    for remark in claim.lines.iter().flat_map(|line| line.remarks.iter()) {
        parts.push(format!("remark {remark}"));
    }
    parts.join("; ")
}

fn request_facts(db: &Db, request_id: &str) -> rusqlite::Result<Option<RequestFacts>> {
    let found = db
        .conn()
        .query_row(
            "SELECT request.chart_id, request.coverage_id, patient.home_office_id, \
                    EXISTS(SELECT 1 FROM predetermination WHERE request_id = request.id) \
             FROM predetermination_request request \
             JOIN chart ON chart.id = request.chart_id \
             JOIN patient ON patient.id = chart.patient_id WHERE request.id = ?1",
            [request_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()?;
    let Some((chart_id, coverage_id, office_id, answered)) = found else {
        return Ok(None);
    };
    let mut statement = db.conn().prepare(
        "SELECT plan_item_id FROM predetermination_request_item \
         WHERE request_id = ?1 ORDER BY position",
    )?;
    let plan_item_ids = statement
        .query_map(params![request_id], |row| row.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    Ok(Some(RequestFacts {
        chart_id,
        office_id,
        coverage_id,
        plan_item_ids,
        answered,
    }))
}

fn predetermination_outcome(
    db: &Db,
    user_id: &str,
    claim: &RemittanceClaim,
) -> rusqlite::Result<(Option<Patient>, Outcome)> {
    let Some(request) = request_facts(db, &claim.control_number)? else {
        return Ok((None, unmatched(claim)));
    };
    if !held_at(db, user_id, std::slice::from_ref(&request.office_id))? {
        return Ok((None, unmatched(claim)));
    }
    let patient = patient_of_chart(db, &request.chart_id)?;
    if request.answered {
        return Ok((
            patient,
            by_hand("This predetermination request already has its answer recorded.".to_string()),
        ));
    }
    let approved_cents = all_adjustments(claim)
        .filter(|adjustment| adjustment.reason == PREDETERMINATION_AMOUNT_REASON)
        .map(|adjustment| adjustment.amount_cents)
        .sum();
    Ok((
        patient,
        Outcome::Predetermination(PredeterminationProposal {
            request_id: claim.control_number.clone(),
            coverage_id: request.coverage_id,
            plan_item_ids: request.plan_item_ids,
            number: claim.payer_control_number.clone(),
            approved_cents,
        }),
    ))
}
