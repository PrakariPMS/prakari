use super::ACCOUNTS_RECEIVABLE;
use super::ADJUDICATE_CLAIM;
use super::ADJUDICATE_STEP;
use super::ADJUDICATED_EVENT;
use super::CLAIM_TABLE;
use super::CLOSE_STEP;
use super::CONTRACTUAL_WRITE_OFF;
use super::ClaimAllocation;
use super::ClaimError;
use super::ClaimEvent;
use super::ClaimProjection;
use super::ClaimState;
use super::EobLine;
use super::EobPayment;
use super::EobPosted;
use super::MANUAL_SOURCE;
use super::NewCarrierApplication;
use super::NewEob;
use super::NewInsuranceReceipt;
use super::OVERRIDE_BALANCE_BILLING;
use super::RECEIPT_STEP;
use super::SCHEMA_VERSION;
use super::adjudicate_claim_with_override;
use super::apply_carrier_payment;
use super::claim_offices;
use super::close_claim;
use super::creation::later_coverage_in_force;
use super::displace;
use super::post_insurance_receipt;
use super::stored::created_event_payload;
use super::stored::load_claim;
use super::stored::read_state;
use super::stored::require_transition;
use crate::chart_events;
use crate::chart_events::NewEvent;
use crate::chart_events::StreamType;
use crate::clinical::writable_chart;
use crate::commands;
use crate::commands::Command;
use crate::commands::CommandError;
use crate::commands::CommandRequest;
use crate::db::Db;
use crate::fee_catalog::provider_is_in_network;
use crate::journal;
use crate::journal::NewEntry;
use crate::journal::NewLine;
use crate::local_time;
use crate::permissions::{self, Permission};
use crate::receipts::AllocatedCharge;
use crate::receipts::NewAllocation;
use crate::receipts::ReceiptError;
use crate::receipts::account_id;
use crate::receipts::allocated_charge;
use crate::receipts::office_practice;
use rusqlite::params;

pub(super) fn step_key(request: &CommandRequest, step: &str) -> String {
    format!("{}:{step}", request.idempotency_key)
}

pub(super) fn post_eob_steps(
    db: &Db,
    request: &CommandRequest,
    eob: &NewEob,
    confirmed_displaced_cents: Option<i64>,
    balance_billing_override: Option<&str>,
) -> Result<EobPosted, CommandError> {
    displace::make_room(
        db,
        request,
        eob,
        confirmed_displaced_cents,
        balance_billing_override,
    )?;
    let adjudicate_key = step_key(request, ADJUDICATE_STEP);
    adjudicate_claim_with_override(
        db,
        &CommandRequest {
            idempotency_key: &adjudicate_key,
            ..*request
        },
        eob.claim_id,
        eob.lines,
        balance_billing_override,
    )?;
    let paid_cents: i64 = eob.lines.iter().map(|line| line.insurer_cents).sum();
    let receipt_id = if paid_cents > 0 {
        let receipt_key = step_key(request, RECEIPT_STEP);
        Some(post_eob_payment(
            db,
            &CommandRequest {
                idempotency_key: &receipt_key,
                ..*request
            },
            eob,
            paid_cents,
        )?)
    } else if matches!(eob.payment, EobPayment::HeldReceipt(_)) {
        return Err(ClaimError::HeldPaymentNeedsAnAmount.into());
    } else {
        None
    };
    let adjudicated = load_claim(db, eob.claim_id)?.ok_or(ClaimError::UnknownClaim)?;
    if !has_open_amount(&adjudicated) {
        let close_key = step_key(request, CLOSE_STEP);
        close_claim(
            db,
            &CommandRequest {
                idempotency_key: &close_key,
                ..*request
            },
            eob.claim_id,
        )?;
    }
    Ok(EobPosted {
        receipt_id,
        write_off_cents: eob.lines.iter().map(|line| line.write_off_cents).sum(),
        paid_cents,
        patient_cents: eob.lines.iter().map(|line| line.patient_cents).sum(),
        displaced_cents: displace::displaced_cents(db, request)?,
    })
}

fn post_eob_payment(
    db: &Db,
    request: &CommandRequest,
    eob: &NewEob,
    paid_cents: i64,
) -> Result<String, CommandError> {
    let claim = load_claim(db, eob.claim_id)?.ok_or(ClaimError::UnknownClaim)?;
    let allocations: Vec<ClaimAllocation> = eob
        .lines
        .iter()
        .filter(|line| line.insurer_cents > 0)
        .map(|line| ClaimAllocation {
            claim_id: eob.claim_id,
            procedure_id: line.procedure_id,
            amount_cents: line.insurer_cents,
        })
        .collect();
    match eob.payment {
        EobPayment::NewReceipt(method) => post_insurance_receipt(
            db,
            request,
            &NewInsuranceReceipt {
                office_id: eob.office_id,
                carrier_id: &claim.carrier_id,
                method,
                amount_cents: paid_cents,
                allocations: &allocations,
            },
        ),
        EobPayment::HeldReceipt(receipt_id) => apply_carrier_payment(
            db,
            request,
            &NewCarrierApplication {
                receipt_id,
                office_id: eob.office_id,
                allocations: &allocations,
            },
        ),
    }
}

struct BalanceBillingExcess {
    procedure_id: String,
    code: String,
    contracted_allowed_cents: i64,
    attempted_cents: i64,
}

pub(super) fn adjudicate(
    db: &Db,
    request: &CommandRequest,
    claim_id: &str,
    eob: &[EobLine],
    balance_billing_override: Option<&str>,
    command_id: &Command,
) -> Result<String, ClaimError> {
    let claim = load_claim(db, claim_id)?.ok_or(ClaimError::UnknownClaim)?;
    let owner = writable_chart(db, &claim.chart_id).map_err(ClaimError::Chart)?;
    let overridden =
        refuse_an_invalid_eob(db, request.user_id, &claim, eob, balance_billing_override)?;
    let next_coverage_id = first_adjudication_next_coverage(db, &claim)?;
    if !holds_the_write_off(&claim, next_coverage_id.as_deref()) {
        let write_offs: Vec<NewAllocation> = eob
            .iter()
            .map(|line| NewAllocation {
                procedure_id: line.procedure_id,
                amount_cents: line.write_off_cents,
            })
            .collect();
        let charges = write_offs
            .iter()
            .map(|write_off| allocated_charge(db, write_off))
            .collect::<Result<Vec<_>, _>>()?;
        post_write_off(db, &claim, &charges, command_id)?;
    }
    let override_reason = (!overridden.is_empty())
        .then(|| balance_billing_override.map(str::trim))
        .flatten();
    let payload = adjudicated_payload(
        db,
        eob,
        next_coverage_id.as_deref(),
        override_reason,
        &overridden,
    )?;
    let event_id = chart_events::append_event(
        db,
        command_id,
        db.now_utc(),
        &NewEvent {
            chart_id: &claim.chart_id,
            stream_type: StreamType::Claim,
            stream_id: claim_id,
            event_type: ADJUDICATED_EVENT,
            schema_version: SCHEMA_VERSION,
            payload: &payload,
        },
    )?;
    commands::audit_success(
        db,
        request,
        ADJUDICATE_CLAIM,
        CLAIM_TABLE,
        claim_id,
        Some(&owner.patient_id),
        command_id,
    )?;
    if !overridden.is_empty() {
        commands::audit_success(
            db,
            request,
            OVERRIDE_BALANCE_BILLING,
            CLAIM_TABLE,
            claim_id,
            Some(&owner.patient_id),
            command_id,
        )?;
    }
    let offices = claim_offices(db, claim_id)?;
    let paid_cents: i64 = eob.iter().map(|line| line.insurer_cents).sum();
    let patient_cents: i64 = eob.iter().map(|line| line.patient_cents).sum();
    let write_off_cents: i64 = eob.iter().map(|line| line.write_off_cents).sum();
    crate::domain_events::append_domain_event(
        db,
        command_id,
        &crate::domain_events::NewDomainEvent {
            event_type: crate::domain_events::DomainEventType::ClaimAdjudicated,
            entity_kind: CLAIM_TABLE,
            entity_id: claim_id,
            office_id: offices.first().map(String::as_str),
            patient_id: Some(&owner.patient_id),
            payload_json: serde_json::json!({
                "chart_id": claim.chart_id,
                "coverage_id": claim.coverage_id,
                "paid_cents": paid_cents,
                "patient_cents": patient_cents,
                "write_off_cents": write_off_cents,
            })
            .to_string(),
        },
    )?;
    Ok(event_id)
}

pub(super) fn validated_claim(
    db: &Db,
    user_id: &str,
    claim_id: &str,
    eob: &[EobLine],
    balance_billing_override: Option<&str>,
) -> Result<ClaimProjection, ClaimError> {
    let claim = load_claim(db, claim_id)?.ok_or(ClaimError::UnknownClaim)?;
    writable_chart(db, &claim.chart_id).map_err(ClaimError::Chart)?;
    refuse_an_invalid_eob(db, user_id, &claim, eob, balance_billing_override)?;
    Ok(claim)
}

fn refuse_an_invalid_eob(
    db: &Db,
    user_id: &str,
    claim: &ClaimProjection,
    eob: &[EobLine],
    balance_billing_override: Option<&str>,
) -> Result<Vec<BalanceBillingExcess>, ClaimError> {
    refuse_an_eob_with_nothing_open(claim)?;
    require_transition(claim, ClaimEvent::Adjudicated)?;
    check_eob(db, claim, eob)?;
    refuse_an_eob_that_changes_nothing(claim, eob)?;
    check_balance_billing(db, user_id, claim, eob, balance_billing_override)
}

struct ClaimNetworkContext {
    created: String,
    plan_id: Option<String>,
    allowed_fee_schedule_id: Option<String>,
}

fn claim_network_context(
    db: &Db,
    claim: &ClaimProjection,
) -> rusqlite::Result<Option<ClaimNetworkContext>> {
    if claim.follows_claim_id.is_some() {
        return Ok(None);
    }
    let created = created_event_payload(db, &claim.id)?;
    let (plan_id, allowed_fee_schedule_id): (Option<String>, Option<String>) =
        db.conn().query_row(
            "SELECT json_extract(?1, '$.coverage.plan_id'), \
                    json_extract(?1, '$.coverage.allowed_fee_schedule_id')",
            [&created],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
    if allowed_fee_schedule_id.is_none() {
        return Ok(None);
    }
    Ok(Some(ClaimNetworkContext {
        created,
        plan_id,
        allowed_fee_schedule_id,
    }))
}

fn line_is_in_network(
    db: &Db,
    context: &ClaimNetworkContext,
    procedure_id: &str,
) -> rusqlite::Result<bool> {
    let provider_id: Option<String> = db.conn().query_row(
        "SELECT json_extract(line.value, '$.provider_id') \
         FROM json_each(?1, '$.lines') line \
         WHERE json_extract(line.value, '$.procedure_id') = ?2 \
         LIMIT 1",
        params![&context.created, procedure_id],
        |row| row.get(0),
    )?;
    match (context.plan_id.as_deref(), provider_id.as_deref()) {
        (Some(plan_id), Some(provider_id)) => provider_is_in_network(
            db,
            provider_id,
            plan_id,
            context.allowed_fee_schedule_id.as_deref(),
        ),
        _ => Ok(context.allowed_fee_schedule_id.is_some()),
    }
}

fn balance_billing_excesses(
    db: &Db,
    claim: &ClaimProjection,
    eob: &[EobLine],
) -> Result<Vec<BalanceBillingExcess>, ClaimError> {
    let Some(context) = claim_network_context(db, claim)? else {
        return Ok(Vec::new());
    };
    let mut excesses = Vec::new();
    for claimed in &claim.lines {
        if !line_is_in_network(db, &context, &claimed.procedure_id)? {
            continue;
        }
        if let Some(line) = eob
            .iter()
            .find(|line| line.procedure_id == claimed.procedure_id)
        {
            let total_patient_cents = claimed.patient_cents + line.patient_cents;
            let attempted_cents = claimed.paid_cents + line.insurer_cents + total_patient_cents;
            if total_patient_cents > 0 && attempted_cents > claimed.allowed_cents {
                excesses.push(BalanceBillingExcess {
                    procedure_id: claimed.procedure_id.clone(),
                    code: procedure_code(db, &claimed.procedure_code_id)?,
                    contracted_allowed_cents: claimed.allowed_cents,
                    attempted_cents,
                });
            }
        }
    }
    Ok(excesses)
}

fn may_override_balance_billing(db: &Db, user_id: &str, claim_id: &str) -> rusqlite::Result<bool> {
    let office_ids = claim_offices(db, claim_id)?;
    for access in commands::accesses_at(Permission::MoneyReverseAny, &office_ids) {
        if !permissions::permits(db, user_id, &access)? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn check_balance_billing(
    db: &Db,
    user_id: &str,
    claim: &ClaimProjection,
    eob: &[EobLine],
    balance_billing_override: Option<&str>,
) -> Result<Vec<BalanceBillingExcess>, ClaimError> {
    let excesses = balance_billing_excesses(db, claim, eob)?;
    if excesses.is_empty() {
        return Ok(Vec::new());
    }
    match balance_billing_override {
        None => {
            let overridable = may_override_balance_billing(db, user_id, &claim.id)?;
            let first = excesses
                .into_iter()
                .next()
                .ok_or(ClaimError::UnknownClaim)?;
            Err(ClaimError::BalanceBillingBlocked {
                procedure_id: first.procedure_id,
                code: first.code,
                contracted_allowed_cents: first.contracted_allowed_cents,
                attempted_cents: first.attempted_cents,
                overridable,
            })
        }
        Some(reason) if reason.trim().is_empty() => {
            Err(ClaimError::BalanceBillingOverrideReasonRequired)
        }
        Some(_) => Ok(excesses),
    }
}

pub(super) fn holds_the_write_off(claim: &ClaimProjection, next_coverage_id: Option<&str>) -> bool {
    claim.follows_claim_id.is_some()
        || claim.next_coverage_id.is_some()
        || next_coverage_id.is_some()
}

fn refuse_an_eob_with_nothing_open(claim: &ClaimProjection) -> Result<(), ClaimError> {
    match read_state(&claim.status)? {
        ClaimState::Adjudicated if !has_open_amount(claim) => Err(ClaimError::AlreadyAdjudicated),
        _ => Ok(()),
    }
}

fn refuse_an_eob_that_changes_nothing(
    claim: &ClaimProjection,
    eob: &[EobLine],
) -> Result<(), ClaimError> {
    let moves_money =
        |line: &EobLine| line.write_off_cents + line.insurer_cents + line.patient_cents > 0;
    match read_state(&claim.status)? {
        ClaimState::Adjudicated if !eob.iter().any(moves_money) => {
            Err(ClaimError::EobChangesNothing)
        }
        _ => Ok(()),
    }
}

pub(super) fn first_adjudication_next_coverage(
    db: &Db,
    claim: &ClaimProjection,
) -> rusqlite::Result<Option<String>> {
    if claim
        .lines
        .iter()
        .any(|line| line.payer_allowed_cents.is_some())
    {
        return Ok(None);
    }
    later_coverage_in_force(db, claim)
}

pub(super) fn has_open_amount(claim: &ClaimProjection) -> bool {
    claim.lines.iter().any(|line| line.open_cents > 0)
}

fn check_eob(db: &Db, claim: &ClaimProjection, eob: &[EobLine]) -> Result<(), ClaimError> {
    if eob.iter().any(|line| {
        [
            line.allowed_cents,
            line.write_off_cents,
            line.insurer_cents,
            line.patient_cents,
            line.open_cents,
        ]
        .iter()
        .any(|cents| *cents < 0)
    }) {
        return Err(ClaimError::EobAmountNegative);
    }
    let covers_every_claim_line = claim.lines.iter().all(|claimed| {
        eob.iter()
            .any(|line| line.procedure_id == claimed.procedure_id)
    });
    if eob.len() != claim.lines.len() || !covers_every_claim_line {
        return Err(ClaimError::EobLinesDoNotMatchClaim);
    }
    for claimed in &claim.lines {
        let accounted_cents = eob
            .iter()
            .filter(|line| line.procedure_id == claimed.procedure_id)
            .map(|line| {
                line.write_off_cents + line.insurer_cents + line.patient_cents + line.open_cents
            })
            .sum();
        if accounted_cents != claimed.owed_to_payer_cents() {
            return Err(ClaimError::EobDoesNotBalance {
                procedure_id: claimed.procedure_id.clone(),
                code: procedure_code(db, &claimed.procedure_code_id)?,
                fee_cents: claimed.owed_to_payer_cents(),
                accounted_cents,
            });
        }
    }
    for claimed in &claim.lines {
        if let Some(line) = eob
            .iter()
            .find(|line| line.procedure_id == claimed.procedure_id)
            && line.allowed_cents < line.insurer_cents
        {
            return Err(ClaimError::EobAllowedBelowPaid {
                procedure_id: claimed.procedure_id.clone(),
                code: procedure_code(db, &claimed.procedure_code_id)?,
                allowed_cents: line.allowed_cents,
                paid_cents: line.insurer_cents,
            });
        }
    }
    Ok(())
}

pub(super) fn procedure_code(db: &Db, procedure_code_id: &str) -> rusqlite::Result<String> {
    db.conn().query_row(
        "SELECT code FROM procedurecode WHERE id = ?1",
        [procedure_code_id],
        |row| row.get(0),
    )
}

fn post_write_off(
    db: &Db,
    claim: &ClaimProjection,
    charges: &[AllocatedCharge],
    command_id: &str,
) -> Result<(), ClaimError> {
    let written_off: Vec<&AllocatedCharge> = charges
        .iter()
        .filter(|charge| charge.allocation.amount_cents > 0)
        .collect();
    let Some(first) = written_off.first() else {
        return Ok(());
    };
    let practice_id = office_practice(db, &first.office_id)?;
    let occurred_on = local_time::local_today(db, &first.office_id).map_err(ReceiptError::Zone)?;
    let write_off = account_id(db, &practice_id, CONTRACTUAL_WRITE_OFF)?;
    let receivable = account_id(db, &practice_id, ACCOUNTS_RECEIVABLE)?;
    let mut lines = Vec::new();
    for charge in written_off {
        let on_charge = tied_to_claim(claim, charge);
        lines.push(NewLine {
            account_id: &write_off,
            debit_cents: charge.allocation.amount_cents,
            ..on_charge
        });
        lines.push(NewLine {
            account_id: &receivable,
            credit_cents: charge.allocation.amount_cents,
            ..on_charge
        });
    }
    journal::post_entry(
        db,
        &NewEntry {
            practice_id: &practice_id,
            occurred_on,
            command_id,
            lines: &lines,
        },
    )?;
    Ok(())
}

pub(super) struct WriteOffShare {
    pub(super) procedure_id: String,
    pub(super) claim_id: String,
    pub(super) amount_cents: i64,
}

struct PlacedCharge {
    procedure_id: String,
    chart_id: String,
    office_id: String,
    responsible_person_id: String,
}

pub(super) fn post_split_write_off(
    db: &Db,
    shares: &[WriteOffShare],
    command_id: &str,
) -> Result<(), ClaimError> {
    let mut totals: Vec<(&str, i64)> = Vec::new();
    for share in shares.iter().filter(|share| share.amount_cents > 0) {
        match totals
            .iter_mut()
            .find(|(procedure_id, _)| *procedure_id == share.procedure_id)
        {
            Some((_, amount_cents)) => *amount_cents += share.amount_cents,
            None => totals.push((share.procedure_id.as_str(), share.amount_cents)),
        }
    }
    if totals.is_empty() {
        return Ok(());
    }
    let mut placed = Vec::new();
    for (procedure_id, amount_cents) in &totals {
        let allocation = NewAllocation {
            procedure_id,
            amount_cents: *amount_cents,
        };
        let charge = allocated_charge(db, &allocation)?;
        placed.push(PlacedCharge {
            procedure_id: (*procedure_id).to_string(),
            chart_id: charge.chart_id,
            office_id: charge.office_id,
            responsible_person_id: charge.responsible_person_id,
        });
    }
    let Some(office_id) = placed.first().map(|place| place.office_id.clone()) else {
        return Ok(());
    };
    let practice_id = office_practice(db, &office_id)?;
    let occurred_on = local_time::local_today(db, &office_id).map_err(ReceiptError::Zone)?;
    let write_off = account_id(db, &practice_id, CONTRACTUAL_WRITE_OFF)?;
    let receivable = account_id(db, &practice_id, ACCOUNTS_RECEIVABLE)?;
    let mut lines = Vec::new();
    for share in shares.iter().filter(|share| share.amount_cents > 0) {
        let place = placed
            .iter()
            .find(|place| place.procedure_id == share.procedure_id)
            .ok_or(ClaimError::UnknownProcedure)?;
        let on_charge = NewLine {
            office_id: &place.office_id,
            chart_id: Some(&place.chart_id),
            procedure_id: Some(&share.procedure_id),
            claim_id: Some(&share.claim_id),
            responsible_person_id: Some(&place.responsible_person_id),
            ..NewLine::default()
        };
        lines.push(NewLine {
            account_id: &write_off,
            debit_cents: share.amount_cents,
            ..on_charge
        });
        lines.push(NewLine {
            account_id: &receivable,
            credit_cents: share.amount_cents,
            ..on_charge
        });
    }
    journal::post_entry(
        db,
        &NewEntry {
            practice_id: &practice_id,
            occurred_on,
            command_id,
            lines: &lines,
        },
    )?;
    Ok(())
}

fn tied_to_claim<'a>(claim: &'a ClaimProjection, charge: &'a AllocatedCharge) -> NewLine<'a> {
    NewLine {
        office_id: &charge.office_id,
        chart_id: Some(&charge.chart_id),
        procedure_id: Some(charge.allocation.procedure_id),
        claim_id: Some(&claim.id),
        responsible_person_id: Some(&charge.responsible_person_id),
        ..NewLine::default()
    }
}

fn adjudicated_payload(
    db: &Db,
    eob: &[EobLine],
    next_coverage_id: Option<&str>,
    override_reason: Option<&str>,
    overridden: &[BalanceBillingExcess],
) -> rusqlite::Result<String> {
    let lines_json = format!(
        "[{}]",
        eob.iter()
            .map(|line| eob_line_json(db, line))
            .collect::<rusqlite::Result<Vec<_>>>()?
            .join(",")
    );
    let base: String = db.conn().query_row(
        "SELECT CASE WHEN ?3 IS NULL \
                THEN json_object('source', ?1, 'inbox_message_id', NULL, 'lines', json(?2)) \
                ELSE json_object('source', ?1, 'inbox_message_id', NULL, 'lines', json(?2), \
                                 'next_coverage_id', ?3) END",
        params![MANUAL_SOURCE, lines_json, next_coverage_id],
        |row| row.get(0),
    )?;
    let Some(reason) = override_reason else {
        return Ok(base);
    };
    let overridden_json = format!(
        "[{}]",
        overridden
            .iter()
            .map(|excess| excess_json(db, excess))
            .collect::<rusqlite::Result<Vec<_>>>()?
            .join(",")
    );
    db.conn().query_row(
        "SELECT json_insert(?1, '$.balance_billing_override', \
                            json_object('reason', ?2, 'lines', json(?3)))",
        params![base, reason, overridden_json],
        |row| row.get(0),
    )
}

fn excess_json(db: &Db, excess: &BalanceBillingExcess) -> rusqlite::Result<String> {
    db.conn().query_row(
        "SELECT json_object('procedure_id', ?1, 'contracted_allowed_cents', ?2, \
                            'attempted_cents', ?3)",
        params![
            excess.procedure_id,
            excess.contracted_allowed_cents,
            excess.attempted_cents,
        ],
        |row| row.get(0),
    )
}

fn eob_line_json(db: &Db, line: &EobLine) -> rusqlite::Result<String> {
    let mut reason_codes = String::from("[]");
    for code in line.reason_codes {
        reason_codes = db.conn().query_row(
            "SELECT json_insert(?1, '$[#]', ?2)",
            params![reason_codes, code],
            |row| row.get(0),
        )?;
    }
    db.conn().query_row(
        "SELECT json_object('procedure_id', ?1, 'allowed_cents', ?2, 'write_off_cents', ?3, \
                            'paid_cents', ?4, 'patient_cents', ?5, 'open_cents', ?7, \
                            'reason_codes', json(?6))",
        params![
            line.procedure_id,
            line.allowed_cents,
            line.write_off_cents,
            line.insurer_cents,
            line.patient_cents,
            reason_codes,
            line.open_cents,
        ],
        |row| row.get(0),
    )
}
