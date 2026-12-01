use super::ACCOUNTS_RECEIVABLE;
use super::CARRIER_PAYER;
use super::ClaimAllocation;
use super::ClaimError;
use super::NewInsuranceReceipt;
use super::POST_INSURANCE_RECEIPT;
use super::UNAPPLIED_PAYER_FUNDS;
use super::stored::load_claim;
use crate::commands::CommandRequest;
use crate::dates::SqlInstant;
use crate::db::Db;
use crate::ids::new_ulid;
use crate::journal;
use crate::journal::NewEntry;
use crate::journal::NewLine;
use crate::local_time;
use crate::receipts;
use crate::receipts::AllocatedCharge;
use crate::receipts::NewAllocation;
use crate::receipts::ReceiptError;
use crate::receipts::account_id;
use crate::receipts::allocated_charge;
use crate::receipts::checked_allocated_cents;
use crate::receipts::insert_allocation;
use crate::receipts::office_practice;
use rusqlite::OptionalExtension;
use rusqlite::params;

pub(super) fn post_insurance(
    db: &Db,
    request: &CommandRequest,
    receipt: &NewInsuranceReceipt,
    command_id: &str,
) -> Result<String, ClaimError> {
    let applied: Vec<NewAllocation> = receipt
        .allocations
        .iter()
        .map(|allocation| NewAllocation {
            procedure_id: allocation.procedure_id,
            amount_cents: allocation.amount_cents,
        })
        .collect();
    let allocated_cents = checked_allocated_cents(receipt.amount_cents, &applied)?;
    let practice_id = office_practice(db, receipt.office_id)?;
    require_carrier_in_practice(db, receipt.carrier_id, &practice_id)?;
    let occurred_on = local_time::local_today(db, receipt.office_id).map_err(ReceiptError::Zone)?;
    for allocation in receipt.allocations {
        check_allocation_belongs_to_carrier(db, receipt.carrier_id, allocation)?;
    }
    let charges = applied
        .iter()
        .map(|allocation| allocated_charge(db, allocation))
        .collect::<Result<Vec<_>, _>>()?;
    let receipt_id = insert_carrier_receipt(db, receipt, command_id)?;
    for charge in &charges {
        insert_allocation(db, &receipt_id, charge.allocation, command_id)?;
    }
    let receiving = account_id(db, &practice_id, receipt.method.receiving_account_role())?;
    let receivable = account_id(db, &practice_id, ACCOUNTS_RECEIVABLE)?;
    let mut lines = vec![NewLine::debit(
        &receiving,
        receipt.office_id,
        receipt.amount_cents,
    )];
    for (charge, allocation) in charges.iter().zip(receipt.allocations) {
        lines.push(NewLine {
            claim_id: Some(allocation.claim_id),
            credit_cents: allocation.amount_cents,
            account_id: &receivable,
            ..receipt_line_on(charge)
        });
    }
    let remainder_cents = receipt.amount_cents - allocated_cents;
    let unapplied = if remainder_cents > 0 {
        Some(account_id(db, &practice_id, UNAPPLIED_PAYER_FUNDS)?)
    } else {
        None
    };
    if let Some(unapplied) = &unapplied {
        lines.push(NewLine::credit(
            unapplied,
            receipt.office_id,
            remainder_cents,
        ));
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
    receipts::audit_patients(
        db,
        request,
        POST_INSURANCE_RECEIPT,
        &receipt_id,
        &charges,
        command_id,
    )?;
    Ok(receipt_id)
}

pub(super) fn receipt_line_on<'a>(charge: &'a AllocatedCharge) -> NewLine<'a> {
    NewLine {
        office_id: &charge.office_id,
        chart_id: Some(&charge.chart_id),
        procedure_id: Some(charge.allocation.procedure_id),
        responsible_person_id: Some(&charge.responsible_person_id),
        ..NewLine::default()
    }
}

fn require_carrier_in_practice(
    db: &Db,
    carrier_id: &str,
    practice_id: &str,
) -> Result<(), ClaimError> {
    db.conn()
        .query_row(
            "SELECT 1 FROM carrier WHERE id = ?1 AND practice_id = ?2",
            [carrier_id, practice_id],
            |_| Ok(()),
        )
        .optional()?
        .ok_or(ClaimError::UnknownCarrier)
}

pub(super) fn check_allocation_belongs_to_carrier(
    db: &Db,
    carrier_id: &str,
    allocation: &ClaimAllocation,
) -> Result<(), ClaimError> {
    let claim = load_claim(db, allocation.claim_id)?.ok_or(ClaimError::UnknownClaim)?;
    if claim.carrier_id != carrier_id {
        return Err(ClaimError::ClaimCarrierMismatch);
    }
    if !claim
        .lines
        .iter()
        .any(|line| line.procedure_id == allocation.procedure_id)
    {
        return Err(ClaimError::ProcedureNotOnClaim);
    }
    Ok(())
}

fn insert_carrier_receipt(
    db: &Db,
    receipt: &NewInsuranceReceipt,
    command_id: &str,
) -> Result<String, ClaimError> {
    let receipt_id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO receipt \
         (id, office_id, payer_kind, payer_carrier_id, method, amount_cents, received_at, command_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            receipt_id,
            receipt.office_id,
            CARRIER_PAYER,
            receipt.carrier_id,
            receipt.method.stored(),
            receipt.amount_cents,
            SqlInstant(db.now_utc()),
            command_id,
        ],
    )?;
    Ok(receipt_id)
}
