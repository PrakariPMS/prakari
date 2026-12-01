use rusqlite::{OptionalExtension, params};

use super::ACCOUNTS_RECEIVABLE;
use super::CARRIER_PAYER;
use super::ClaimError;
use super::NewRecoupment;
use super::POST_RECOUPMENT;
use super::RECOUPMENT_TABLE;
use super::stored::load_claim;
use crate::commands::{self, CommandRequest};
use crate::db::Db;
use crate::ids::new_ulid;
use crate::journal::{self, EntryState, NewEntry, NewLine};
use crate::local_time;
use crate::receipts::{self, ReceiptError, account_id, office_practice};

pub(super) fn recoupable_cents(
    db: &Db,
    claim_id: &str,
    procedure_id: &str,
) -> rusqlite::Result<i64> {
    Ok(standing_carrier_allocations(db, claim_id, procedure_id)?
        - earlier_recoupments(db, claim_id, procedure_id)?)
}

fn standing_carrier_allocations(
    db: &Db,
    claim_id: &str,
    procedure_id: &str,
) -> rusqlite::Result<i64> {
    db.conn().query_row(
        "SELECT COALESCE(SUM(line.credit_cents), 0) \
         FROM journal_line line \
         JOIN journal_entry entry ON entry.id = line.entry_id AND entry.state = ?1 \
         JOIN account ON account.id = line.account_id AND account.role = ?2 \
         JOIN allocation \
           ON allocation.command_id = entry.command_id \
          AND allocation.procedure_id = line.procedure_id \
          AND allocation.reversed_by_command_id IS NULL \
         JOIN receipt ON receipt.id = allocation.receipt_id AND receipt.payer_kind = ?3 \
         WHERE line.claim_id = ?4 \
           AND line.procedure_id = ?5 \
           AND line.credit_cents > 0",
        params![
            EntryState::Standing.as_str(),
            ACCOUNTS_RECEIVABLE,
            CARRIER_PAYER,
            claim_id,
            procedure_id,
        ],
        |row| row.get(0),
    )
}

fn earlier_recoupments(db: &Db, claim_id: &str, procedure_id: &str) -> rusqlite::Result<i64> {
    db.conn().query_row(
        "SELECT COALESCE(SUM(amount_cents), 0) \
         FROM recoupment \
         WHERE claim_id = ?1 AND procedure_id = ?2",
        params![claim_id, procedure_id],
        |row| row.get(0),
    )
}

pub(super) fn procedure_office(db: &Db, procedure_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT office_id FROM procedure WHERE id = ?1",
            [procedure_id],
            |row| row.get(0),
        )
        .optional()
}

pub(super) fn recoupment_entry_id(db: &Db, recoupment_id: &str) -> rusqlite::Result<String> {
    db.conn().query_row(
        "SELECT entry.id FROM recoupment \
         JOIN journal_entry entry ON entry.command_id = recoupment.command_id \
         WHERE recoupment.id = ?1",
        [recoupment_id],
        |row| row.get(0),
    )
}

fn checked_reason_code(reason_code: Option<&str>) -> Result<Option<&str>, ClaimError> {
    match reason_code {
        Some(code) => {
            let trimmed = code.trim();
            if trimmed.is_empty() {
                return Err(ClaimError::RecoupmentReasonCodeEmpty);
            }
            Ok(Some(trimmed))
        }
        None => Ok(None),
    }
}

pub(super) fn recoup(
    db: &Db,
    request: &CommandRequest,
    recoupment: &NewRecoupment,
    command_id: &str,
) -> Result<String, ClaimError> {
    let claim = load_claim(db, recoupment.claim_id)?.ok_or(ClaimError::UnknownClaim)?;
    if !claim
        .lines
        .iter()
        .any(|line| line.procedure_id == recoupment.procedure_id)
    {
        return Err(ClaimError::ProcedureNotOnClaim);
    }
    if recoupment.amount_cents <= 0 {
        return Err(ClaimError::Receipt(ReceiptError::AmountNotPositive));
    }
    let reason = recoupment.reason.trim();
    if reason.is_empty() {
        return Err(ClaimError::Receipt(ReceiptError::ReasonRequired));
    }
    let reason_code = checked_reason_code(recoupment.reason_code)?;
    let recoupable = recoupable_cents(db, &claim.id, recoupment.procedure_id)?;
    if recoupment.amount_cents > recoupable {
        return Err(ClaimError::RecoupmentExceedsPaid {
            recoupable_cents: recoupable,
            requested_cents: recoupment.amount_cents,
        });
    }
    let charge = receipts::posted_charge(db, recoupment.procedure_id)?;
    let practice_id = office_practice(db, &charge.office_id)?;
    let occurred_on = local_time::local_today(db, &charge.office_id).map_err(ReceiptError::Zone)?;
    let receivable = account_id(db, &practice_id, ACCOUNTS_RECEIVABLE)?;
    let credit_account = account_id(db, &practice_id, recoupment.method.receiving_account_role())?;
    let lines = [
        NewLine {
            account_id: &receivable,
            office_id: &charge.office_id,
            chart_id: Some(&charge.chart_id),
            procedure_id: Some(recoupment.procedure_id),
            claim_id: Some(&claim.id),
            responsible_person_id: Some(&charge.responsible_person_id),
            debit_cents: recoupment.amount_cents,
            ..NewLine::default()
        },
        NewLine::credit(&credit_account, &charge.office_id, recoupment.amount_cents),
    ];
    journal::post_entry(
        db,
        &NewEntry {
            practice_id: &practice_id,
            occurred_on,
            command_id,
            lines: &lines,
        },
    )?;
    let recoupment_id = insert_recoupment(
        db,
        recoupment,
        &charge.office_id,
        reason_code,
        reason,
        command_id,
    )?;
    commands::audit_success(
        db,
        request,
        POST_RECOUPMENT,
        RECOUPMENT_TABLE,
        &recoupment_id,
        Some(&charge.patient_id),
        command_id,
    )?;
    Ok(recoupment_id)
}

fn insert_recoupment(
    db: &Db,
    recoupment: &NewRecoupment,
    office_id: &str,
    reason_code: Option<&str>,
    reason: &str,
    command_id: &str,
) -> Result<String, ClaimError> {
    let recoupment_id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO recoupment \
         (id, position, claim_id, procedure_id, office_id, method, amount_cents, reason_code, \
          reason, command_id) \
         VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM recoupment), \
                 ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            recoupment_id,
            recoupment.claim_id,
            recoupment.procedure_id,
            office_id,
            recoupment.method.stored(),
            recoupment.amount_cents,
            reason_code,
            reason,
            command_id,
        ],
    )?;
    Ok(recoupment_id)
}
