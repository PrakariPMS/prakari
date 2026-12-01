use rusqlite::params;

use super::ACCOUNTS_RECEIVABLE;
use super::CARRIER_PAYER;
use super::CLAIM_TABLE;
use super::ClaimError;
use super::UNAPPLIED_PAYER_FUNDS;
use super::UNPOST_CARRIER_PAYMENT;
use super::stored::load_claim;
use crate::commands::{self, CommandRequest};
use crate::db::Db;
use crate::journal::{self, EntryState, NewEntry, NewLine};
use crate::local_time;
use crate::receipts::{self, ReceiptError, account_id, office_practice};

struct StandingPayment {
    allocation_id: String,
    procedure_id: String,
    amount_cents: i64,
    receipt_office_id: String,
}

fn standing_payments(db: &Db, claim_id: &str) -> rusqlite::Result<Vec<StandingPayment>> {
    let mut statement = db.conn().prepare(
        "SELECT allocation.id, allocation.procedure_id, allocation.amount_cents, receipt.office_id \
         FROM allocation \
         JOIN receipt ON receipt.id = allocation.receipt_id AND receipt.payer_kind = ?1 \
         WHERE allocation.reversed_by_command_id IS NULL \
           AND EXISTS (SELECT 1 FROM journal_line line \
                       JOIN journal_entry entry ON entry.id = line.entry_id AND entry.state = ?2 \
                       JOIN account ON account.id = line.account_id AND account.role = ?3 \
                       WHERE entry.command_id = allocation.command_id \
                         AND line.procedure_id = allocation.procedure_id \
                         AND line.claim_id = ?4 \
                         AND line.credit_cents > 0) \
         ORDER BY allocation.position",
    )?;
    statement
        .query_map(
            params![
                CARRIER_PAYER,
                EntryState::Standing.as_str(),
                ACCOUNTS_RECEIVABLE,
                claim_id
            ],
            |row| {
                Ok(StandingPayment {
                    allocation_id: row.get(0)?,
                    procedure_id: row.get(1)?,
                    amount_cents: row.get(2)?,
                    receipt_office_id: row.get(3)?,
                })
            },
        )?
        .collect()
}

fn has_recoupment(db: &Db, claim_id: &str) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM recoupment WHERE claim_id = ?1)",
        [claim_id],
        |row| row.get(0),
    )
}

fn unpostable(db: &Db, claim_id: &str) -> Result<Vec<StandingPayment>, ClaimError> {
    let payments = standing_payments(db, claim_id)?;
    if payments.is_empty() {
        return Err(ClaimError::NoPayerPaymentStands);
    }
    if has_recoupment(db, claim_id)? {
        return Err(ClaimError::PaymentAlreadyRecouped);
    }
    Ok(payments)
}

pub(super) fn offered(db: &Db, claim_id: &str) -> Result<bool, ClaimError> {
    match unpostable(db, claim_id) {
        Ok(_) => Ok(true),
        Err(ClaimError::NoPayerPaymentStands | ClaimError::PaymentAlreadyRecouped) => Ok(false),
        Err(other) => Err(other),
    }
}

pub(super) fn unpost(
    db: &Db,
    request: &CommandRequest,
    claim_id: &str,
    reason: &str,
    command_id: &str,
) -> Result<String, ClaimError> {
    let claim = load_claim(db, claim_id)?.ok_or(ClaimError::UnknownClaim)?;
    let reason = reason.trim();
    if reason.is_empty() {
        return Err(ClaimError::UnpostReasonRequired);
    }
    let payments = unpostable(db, &claim.id)?;
    let mut lines = Vec::new();
    let mut charges = Vec::new();
    for payment in &payments {
        charges.push(receipts::posted_charge(db, &payment.procedure_id)?);
    }
    let first = &charges[0];
    let practice_id = office_practice(db, &first.office_id)?;
    let occurred_on = local_time::local_today(db, &first.office_id).map_err(ReceiptError::Zone)?;
    let receivable = account_id(db, &practice_id, ACCOUNTS_RECEIVABLE)?;
    let unapplied = account_id(db, &practice_id, UNAPPLIED_PAYER_FUNDS)?;
    for (payment, charge) in payments.iter().zip(&charges) {
        db.conn().execute(
            "UPDATE allocation SET reversed_by_command_id = ?1, reversal_reason = ?2 WHERE id = ?3",
            params![command_id, reason, payment.allocation_id],
        )?;
        lines.push(NewLine {
            chart_id: Some(&charge.chart_id),
            procedure_id: Some(&payment.procedure_id),
            claim_id: Some(&claim.id),
            responsible_person_id: Some(&charge.responsible_person_id),
            ..NewLine::debit(&receivable, &charge.office_id, payment.amount_cents)
        });
        lines.push(NewLine::credit(
            &unapplied,
            &payment.receipt_office_id,
            payment.amount_cents,
        ));
    }
    let entry_id = journal::post_entry(
        db,
        &NewEntry {
            practice_id: &practice_id,
            occurred_on,
            command_id,
            lines: &lines,
        },
    )?;
    commands::audit_success(
        db,
        request,
        UNPOST_CARRIER_PAYMENT,
        CLAIM_TABLE,
        &claim.id,
        Some(&first.patient_id),
        command_id,
    )?;
    Ok(entry_id)
}
