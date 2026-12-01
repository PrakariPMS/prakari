use chrono::NaiveDate;
use rusqlite::params;

use super::ACCOUNTS_RECEIVABLE;
use super::APPLY_CARRIER_PAYMENT;
use super::CARRIER_PAYER;
use super::ClaimAllocation;
use super::ClaimError;
use super::NewCarrierApplication;
use super::UNAPPLIED_PAYER_FUNDS;
use super::carrier_receipt::check_allocation_belongs_to_carrier;
use super::carrier_receipt::receipt_line_on;
use crate::commands::CommandRequest;
use crate::dates::SqlDate;
use crate::db::Db;
use crate::journal::{self, EntryState, NewEntry, NewLine};
use crate::local_time;
use crate::permissions::{self, Access, Permission};
use crate::receipts::{
    self, NewAllocation, ReceiptError, account_id, allocated_charge, checked_allocated_cents,
    insert_allocation, office_practice,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldPayment {
    pub receipt_id: String,
    pub received_on: NaiveDate,
    pub method: String,
    pub remainder_cents: i64,
}

struct CarrierReceipt {
    id: String,
    office_id: String,
    carrier_id: String,
    method: String,
    amount_cents: i64,
    received_on: NaiveDate,
    remainder_cents: i64,
    reversed: bool,
}

fn carrier_receipts(
    db: &Db,
    receipt_id: Option<&str>,
    carrier_id: Option<&str>,
) -> rusqlite::Result<Vec<CarrierReceipt>> {
    let mut statement = db.conn().prepare(
        "SELECT receipt.id, receipt.office_id, receipt.payer_carrier_id, receipt.method, \
                receipt.amount_cents, entry.occurred_on, entry.state, \
                receipt.amount_cents \
                - COALESCE((SELECT SUM(amount_cents) FROM allocation \
                            WHERE receipt_id = receipt.id AND reversed_by_command_id IS NULL), 0) \
                - COALESCE((SELECT SUM(amount_cents) FROM refund WHERE receipt_id = receipt.id), 0) \
         FROM receipt JOIN journal_entry entry ON entry.command_id = receipt.command_id \
         WHERE receipt.payer_kind = ?1 \
           AND (?2 IS NULL OR receipt.id = ?2) \
           AND (?3 IS NULL OR receipt.payer_carrier_id = ?3) \
         ORDER BY entry.occurred_on, receipt.received_at, receipt.id",
    )?;
    statement
        .query_map(params![CARRIER_PAYER, receipt_id, carrier_id], |row| {
            let received_on: SqlDate = row.get(5)?;
            let state: String = row.get(6)?;
            Ok(CarrierReceipt {
                id: row.get(0)?,
                office_id: row.get(1)?,
                carrier_id: row.get(2)?,
                method: row.get(3)?,
                amount_cents: row.get(4)?,
                received_on: received_on.0,
                reversed: state == EntryState::Reversed.as_str(),
                remainder_cents: row.get(7)?,
            })
        })?
        .collect()
}

fn may_post_at(db: &Db, user_id: &str, office_id: &str) -> rusqlite::Result<bool> {
    permissions::permits(
        db,
        user_id,
        &Access {
            permission: Permission::ClaimPostPayment,
            office_id: Some(office_id),
        },
    )
}

pub(super) fn held_payments(
    db: &Db,
    user_id: &str,
    carrier_id: &str,
) -> Result<Vec<HeldPayment>, ClaimError> {
    let mut held = Vec::new();
    for receipt in carrier_receipts(db, None, Some(carrier_id))? {
        if receipt.reversed
            || receipt.remainder_cents <= 0
            || !may_post_at(db, user_id, &receipt.office_id)?
        {
            continue;
        }
        held.push(HeldPayment {
            receipt_id: receipt.id,
            received_on: receipt.received_on,
            method: receipt.method,
            remainder_cents: receipt.remainder_cents,
        });
    }
    Ok(held)
}

fn refuse_if_not_drawable(receipt: &CarrierReceipt, paid_cents: i64) -> Result<(), ClaimError> {
    if receipt.reversed {
        return Err(ReceiptError::ReceiptReversed.into());
    }
    if paid_cents > receipt.remainder_cents {
        return Err(ClaimError::HeldPaymentTooSmall {
            remainder_cents: receipt.remainder_cents,
            paid_cents,
        });
    }
    Ok(())
}

pub(super) fn apply(
    db: &Db,
    request: &CommandRequest,
    application: &NewCarrierApplication,
    command_id: &str,
) -> Result<String, ClaimError> {
    let receipt = carrier_receipts(db, Some(application.receipt_id), None)?
        .pop()
        .ok_or(ClaimError::UnknownHeldPayment)?;
    if !may_post_at(db, request.user_id, &receipt.office_id)? {
        return Err(ClaimError::UnknownHeldPayment);
    }
    let applied: Vec<NewAllocation> = application
        .allocations
        .iter()
        .map(|allocation: &ClaimAllocation| NewAllocation {
            procedure_id: allocation.procedure_id,
            amount_cents: allocation.amount_cents,
        })
        .collect();
    let applied_cents = checked_allocated_cents(receipt.amount_cents, &applied)?;
    refuse_if_not_drawable(&receipt, applied_cents)?;
    for allocation in application.allocations {
        check_allocation_belongs_to_carrier(db, &receipt.carrier_id, allocation).map_err(
            |failure| match failure {
                ClaimError::ClaimCarrierMismatch => ClaimError::HeldPaymentOfAnotherPayer,
                other => other,
            },
        )?;
    }
    let practice_id = office_practice(db, application.office_id)?;
    let occurred_on =
        local_time::local_today(db, application.office_id).map_err(ReceiptError::Zone)?;
    let charges = applied
        .iter()
        .map(|allocation| allocated_charge(db, allocation))
        .collect::<Result<Vec<_>, _>>()?;
    for charge in &charges {
        insert_allocation(db, &receipt.id, charge.allocation, command_id)?;
    }
    let unapplied = account_id(db, &practice_id, UNAPPLIED_PAYER_FUNDS)?;
    let receivable = account_id(db, &practice_id, ACCOUNTS_RECEIVABLE)?;
    let mut lines = vec![NewLine::debit(
        &unapplied,
        &receipt.office_id,
        applied_cents,
    )];
    for (charge, allocation) in charges.iter().zip(application.allocations) {
        lines.push(NewLine {
            claim_id: Some(allocation.claim_id),
            credit_cents: allocation.amount_cents,
            account_id: &receivable,
            ..receipt_line_on(charge)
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
    receipts::audit_patients(
        db,
        request,
        APPLY_CARRIER_PAYMENT,
        &receipt.id,
        &charges,
        command_id,
    )?;
    Ok(receipt.id)
}
