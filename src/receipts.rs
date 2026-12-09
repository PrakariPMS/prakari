use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};

use crate::charges::patient_of_procedure;
use crate::claims::{self, ClaimState};
use crate::clinical::procedure_lifecycle::COMPLETED_STATUS;
use crate::commands::{self, CommandError, CommandRequest, ReadTarget, Reader};
use crate::coverage::{self, Basis, UnknownReason};
use crate::dates::{SqlDate, SqlInstant};
use crate::db::Db;
use crate::ids::new_ulid;
use crate::journal::{self, EntryEvent, EntryState, JournalError, NewEntry, NewLine};
use crate::local_time::{self, ZoneError};
use crate::payment_plans::{self, PaymentPlan, PaymentPlanError};
use crate::permissions::{Access, Permission};

const POST_RECEIPT: &str = "post_receipt";
const APPLY_PATIENT_CREDIT: &str = "apply_patient_credit";
const APPLY_CREDIT: &str = "apply_credit";
const RECEIPT_TABLE: &str = "receipt";
const FAMILY_BALANCES: &str = "family_balances";
const PRACTICE_TABLE: &str = "practice";
const VIEW_LEDGER: Access = Access {
    permission: Permission::MoneyViewLedger,
    office_id: None,
};
const PERSON_PAYER: &str = "person";
const CARRIER_PAYER: &str = "carrier";
pub(crate) const OFFICE_CHART_ROLE: &str = "office";
pub(crate) const MERGED_CHART_ROLE: &str = "merged";

fn canonical_person_expr(column: &str) -> String {
    format!(
        "COALESCE(\
            (SELECT target_p.person_id \
             FROM patient src_p \
             JOIN patient target_p ON target_p.id = src_p.merged_into_patient_id \
             WHERE src_p.person_id = {column}), \
            {column})"
    )
}

fn canonical_person_source_ids(db: &Db, person_id: &str) -> rusqlite::Result<Vec<String>> {
    let mut patient_stmt = db
        .conn()
        .prepare_cached("SELECT id, merged_into_patient_id FROM patient WHERE person_id = ?1")?;
    let patient_row: Option<(String, Option<String>)> = patient_stmt
        .query_row([person_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    let Some((patient_id, merged_into_patient_id)) = patient_row else {
        return Ok(vec![person_id.to_string()]);
    };
    let mut source_ids = Vec::new();
    if merged_into_patient_id.is_none() {
        source_ids.push(person_id.to_string());
    }
    let mut merged_stmt = db
        .conn()
        .prepare_cached("SELECT person_id FROM patient WHERE merged_into_patient_id = ?1")?;
    let merged_rows = merged_stmt.query_map([&patient_id], |row| row.get::<_, String>(0))?;
    for merged_person_id in merged_rows {
        source_ids.push(merged_person_id?);
    }
    Ok(source_ids)
}

fn canonical_person_source_ids_json(db: &Db, person_id: &str) -> rusqlite::Result<Option<String>> {
    let source_ids = canonical_person_source_ids(db, person_id)?;
    if source_ids.is_empty() {
        return Ok(None);
    }
    Ok(Some(crate::db::to_json(&source_ids)?))
}

fn canonical_person_source_map(
    db: &Db,
    target_person_ids: &[&str],
) -> rusqlite::Result<HashMap<String, String>> {
    if target_person_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let targets_json = crate::db::to_json(target_person_ids)?;
    let rows = db.query_cached_all(
        "SELECT t.value AS target_person_id, t.value AS source_person_id \
         FROM json_each(?1) t \
         WHERE NOT EXISTS ( \
             SELECT 1 FROM patient p \
             WHERE p.person_id = t.value AND p.merged_into_patient_id IS NOT NULL \
         ) \
         UNION ALL \
         SELECT target_p.person_id AS target_person_id, src_p.person_id AS source_person_id \
         FROM json_each(?1) t \
         JOIN patient target_p ON target_p.person_id = t.value \
         JOIN patient src_p ON src_p.merged_into_patient_id = target_p.id",
        [targets_json],
        |row| Ok((row.get::<_, String>(1)?, row.get::<_, String>(0)?)),
    )?;
    Ok(rows.into_iter().collect())
}
pub(crate) const ACCOUNTS_RECEIVABLE: &str = "accounts_receivable";
const UNDEPOSITED_FUNDS: &str = "undeposited_funds";
const PATIENT_CREDIT: &str = "patient_credit";
const BANK: &str = "bank";
const PRODUCTION: &str = "production";
const CONTRACTUAL_WRITE_OFF: &str = "contractual_write_off";
const UNAPPLY_ALLOCATION: &str = "unapply_allocation";
const REFUND_RECEIPT: &str = "refund_receipt";
const ALLOCATION_TABLE: &str = "allocation";
const PATIENT_LEDGER: &str = "patient_ledger";
const FAMILY_STATEMENT: &str = "family_statement";
const PATIENT_TABLE: &str = "patient";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tender {
    Cash,
    Check,
    Card,
    Hsa,
    Eft,
    Other,
    Financing,
}

impl Tender {
    pub const ALL: [Tender; 7] = [
        Tender::Cash,
        Tender::Check,
        Tender::Card,
        Tender::Hsa,
        Tender::Eft,
        Tender::Other,
        Tender::Financing,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Tender::Cash => "cash",
            Tender::Check => "check",
            Tender::Card => "card",
            Tender::Hsa => "hsa",
            Tender::Eft => "eft",
            Tender::Other => "other",
            Tender::Financing => "financing",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Tender::ALL
            .into_iter()
            .find(|tender| tender.as_str() == text)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewAllocation<'a> {
    pub procedure_id: &'a str,
    pub amount_cents: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewReceipt<'a> {
    pub office_id: &'a str,
    pub payer_person_id: &'a str,
    pub method: &'a str,
    pub source: Option<&'a str>,
    pub amount_cents: i64,
    pub allocations: &'a [NewAllocation<'a>],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FamilyBalance {
    pub responsible_person_id: String,
    pub balance_cents: i64,
}

#[derive(Debug)]
pub enum ReceiptError {
    UnknownOffice,
    AmountNotPositive,
    FinancingSourceRequired,
    SourceNeedsFinancing,
    DuplicateAllocationTarget,
    UnknownCharge,
    ChargeNotPosted {
        code: String,
    },
    ImportedChartPostsNoMoney,
    AllocationExceedsOpenBalance {
        procedure_id: String,
        open_cents: i64,
        allocated_cents: i64,
    },
    UnknownReceipt,
    NotAPatientReceipt,
    NoAllocations,
    UnknownAllocation,
    ReceiptReversed,
    AllocationAlreadyReversed,
    ReasonRequired,
    UnknownPatient,
    NothingToApply,
    RefundExceedsCredit {
        refundable_cents: i64,
        requested_cents: i64,
    },
    AllocationExceedsAvailable {
        available_cents: i64,
        allocated_cents: i64,
    },
    AllocationsExceedReceipt {
        receipt_cents: i64,
        allocated_cents: i64,
    },
    MissingAccount {
        role: &'static str,
    },
    Zone(ZoneError),
    Journal(JournalError),
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for ReceiptError {
    fn from(failure: rusqlite::Error) -> Self {
        ReceiptError::Database(failure)
    }
}

impl From<ZoneError> for ReceiptError {
    fn from(failure: ZoneError) -> Self {
        ReceiptError::Zone(failure)
    }
}

impl From<ReceiptError> for CommandError {
    fn from(failure: ReceiptError) -> Self {
        match failure {
            ReceiptError::Database(failure) => CommandError::Database(failure),
            ReceiptError::Journal(failure) => failure.into(),
            other => CommandError::Receipt(other),
        }
    }
}

pub(crate) struct AllocatedCharge<'a> {
    pub(crate) allocation: &'a NewAllocation<'a>,
    pub(crate) patient_id: String,
    pub(crate) chart_id: String,
    pub(crate) office_id: String,
    pub(crate) responsible_person_id: String,
}

pub fn post_receipt(
    db: &Db,
    request: &CommandRequest,
    receipt: &NewReceipt,
) -> Result<String, CommandError> {
    let patient_id = match receipt.allocations.first() {
        Some(allocation) => patient_of_procedure(db, allocation.procedure_id)?,
        None => None,
    };
    post_receipt_for(db, request, receipt, patient_id.as_deref(), None)
}

fn post_receipt_for(
    db: &Db,
    request: &CommandRequest,
    receipt: &NewReceipt,
    patient_id: Option<&str>,
    required_patient_id: Option<&str>,
) -> Result<String, CommandError> {
    let office_ids = posting_offices(
        db,
        Some(receipt.office_id),
        receipt
            .allocations
            .iter()
            .map(|allocation| allocation.procedure_id),
    )?;
    commands::run_refusable_at_offices(
        db,
        POST_RECEIPT,
        request,
        Permission::MoneyReceive,
        &office_ids,
        patient_id,
        |db, command_id| post(db, request, receipt, required_patient_id, command_id),
    )
}

pub fn apply_patient_credit(
    db: &Db,
    request: &CommandRequest,
    receipt_id: &str,
    allocations: &[NewAllocation],
) -> Result<String, CommandError> {
    let patient_id = match allocations.first() {
        Some(allocation) => patient_of_procedure(db, allocation.procedure_id)?,
        None => None,
    };
    let office_ids = posting_offices(
        db,
        receipt_office(db, receipt_id)?.as_deref(),
        allocations.iter().map(|allocation| allocation.procedure_id),
    )?;
    commands::run_refusable_at_offices(
        db,
        APPLY_PATIENT_CREDIT,
        request,
        Permission::MoneyReceive,
        &office_ids,
        patient_id.as_deref(),
        |db, command_id| apply(db, request, receipt_id, allocations, command_id),
    )
}

pub fn apply_credit(
    db: &Db,
    request: &CommandRequest,
    patient_id: &str,
) -> Result<i64, CommandError> {
    let planned = credit_plan(db, patient_id)?;
    let office_ids = planned_offices(db, &planned)?;
    let applied = commands::run_refusable_at_offices(
        db,
        APPLY_CREDIT,
        request,
        Permission::MoneyReceive,
        &office_ids,
        Some(patient_id),
        |db, _command| apply_planned_credit(db, request, patient_id),
    )?;
    applied
        .parse()
        .map_err(|_| CommandError::Database(rusqlite::Error::InvalidQuery))
}

fn planned_offices(db: &Db, planned: &[CreditStep]) -> rusqlite::Result<Vec<String>> {
    let mut office_ids = BTreeSet::new();
    for step in planned {
        office_ids.extend(receipt_office(db, &step.receipt_id)?);
        for allocation in &step.allocations {
            office_ids.extend(charge_office(db, &allocation.procedure_id)?);
        }
    }
    Ok(office_ids.into_iter().collect())
}

fn apply_planned_credit(
    db: &Db,
    request: &CommandRequest,
    patient_id: &str,
) -> Result<String, CommandError> {
    responsible_person(db, patient_id)?.ok_or(ReceiptError::UnknownPatient)?;
    let planned = credit_plan(db, patient_id)?;
    if planned.is_empty() {
        return Err(ReceiptError::NothingToApply.into());
    }
    let mut applied_cents = 0;
    for step in &planned {
        let step_key = format!("{}:{}", request.idempotency_key, step.receipt_id);
        let allocations: Vec<NewAllocation> = step
            .allocations
            .iter()
            .map(PlannedAllocation::as_new)
            .collect();
        apply_patient_credit(
            db,
            &CommandRequest {
                idempotency_key: &step_key,
                ..*request
            },
            &step.receipt_id,
            &allocations,
        )?;
        applied_cents += allocations
            .iter()
            .map(|allocation| allocation.amount_cents)
            .sum::<i64>();
    }
    Ok(applied_cents.to_string())
}

pub fn unapply_allocation(
    db: &Db,
    request: &CommandRequest,
    allocation_id: &str,
    reason: &str,
) -> Result<String, CommandError> {
    let stored = stored_allocation(db, allocation_id)?;
    let (office_ids, patient_id) = match &stored {
        Some(allocation) => (
            posting_offices(
                db,
                receipt_office(db, &allocation.receipt_id)?.as_deref(),
                [allocation.procedure_id.as_str()],
            )?,
            patient_of_procedure(db, &allocation.procedure_id)?,
        ),
        None => (Vec::new(), None),
    };
    commands::run_refusable_at_offices(
        db,
        UNAPPLY_ALLOCATION,
        request,
        Permission::MoneyReceive,
        &office_ids,
        patient_id.as_deref(),
        |db, command_id| unapply(db, request, allocation_id, reason, command_id),
    )
}

pub fn refund_receipt(
    db: &Db,
    request: &CommandRequest,
    receipt_id: &str,
    amount_cents: i64,
    method: Tender,
    reason: &str,
) -> Result<String, CommandError> {
    let office_ids: Vec<String> = receipt_office(db, receipt_id)?.into_iter().collect();
    let patient_ids = receipt_patients(db, receipt_id)?;
    commands::run_refusable_at_offices(
        db,
        REFUND_RECEIPT,
        request,
        Permission::MoneyRefund,
        &office_ids,
        patient_ids.first().map(String::as_str),
        |db, command_id| {
            refund(
                db,
                request,
                receipt_id,
                amount_cents,
                method,
                reason,
                command_id,
            )
        },
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewPayment<'a> {
    pub patient_id: &'a str,
    pub tender: Tender,
    pub source: Option<&'a str>,
    pub amount_cents: i64,
    pub allocations: Option<&'a [NewAllocation<'a>]>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaymentTaken {
    pub receipt_id: String,
    pub allocated_cents: i64,
    pub credit_cents: i64,
    pub balance_after_cents: i64,
}

pub fn take_payment(
    db: &Db,
    request: &CommandRequest,
    payment: &NewPayment,
) -> Result<PaymentTaken, CommandError> {
    let (payer_person_id, office_id) = payer_and_office(db, payment.patient_id)?;
    let planned;
    let allocations = match payment.allocations {
        Some(allocations) => allocations.to_vec(),
        None => {
            planned = allocate_oldest_first(db, payment.patient_id, payment.amount_cents)?;
            planned.iter().map(PlannedAllocation::as_new).collect()
        }
    };
    let receipt_id = post_receipt_for(
        db,
        request,
        &NewReceipt {
            office_id: &office_id,
            payer_person_id: &payer_person_id,
            method: payment.tender.as_str(),
            source: payment.source,
            amount_cents: payment.amount_cents,
            allocations: &allocations,
        },
        Some(payment.patient_id),
        Some(payment.patient_id),
    )?;
    let stored = stored_receipt(db, &receipt_id)?;
    Ok(PaymentTaken {
        allocated_cents: stored.allocated_cents,
        credit_cents: stored.amount_cents - stored.allocated_cents,
        balance_after_cents: receivable_by_procedure(db, &payer_person_id)?
            .iter()
            .map(|(_, cents)| cents)
            .sum(),
        receipt_id,
    })
}

pub(crate) fn take_payment_in_tx(
    db: &Db,
    request: &CommandRequest,
    payment: &NewPayment,
    command_id: &str,
) -> Result<String, ReceiptError> {
    let (payer_person_id, office_id) = payer_and_office(db, payment.patient_id)?;
    let planned;
    let allocations = match payment.allocations {
        Some(allocations) => allocations.to_vec(),
        None => {
            planned = allocate_oldest_first(db, payment.patient_id, payment.amount_cents)?;
            planned.iter().map(PlannedAllocation::as_new).collect()
        }
    };
    post(
        db,
        request,
        &NewReceipt {
            office_id: &office_id,
            payer_person_id: &payer_person_id,
            method: payment.tender.as_str(),
            source: payment.source,
            amount_cents: payment.amount_cents,
            allocations: &allocations,
        },
        Some(payment.patient_id),
        command_id,
    )
}

pub(crate) fn payment_taken_summary(
    db: &Db,
    patient_id: &str,
    receipt_id: String,
) -> Result<PaymentTaken, CommandError> {
    let (payer_person_id, _) = payer_and_office(db, patient_id)?;
    let stored = stored_receipt(db, &receipt_id)?;
    Ok(PaymentTaken {
        allocated_cents: stored.allocated_cents,
        credit_cents: stored.amount_cents - stored.allocated_cents,
        balance_after_cents: receivable_by_procedure(db, &payer_person_id)?
            .iter()
            .map(|(_, cents)| cents)
            .sum(),
        receipt_id,
    })
}

pub(crate) fn payer_and_office(db: &Db, patient_id: &str) -> rusqlite::Result<(String, String)> {
    let office_id: Option<String> = db
        .conn()
        .query_row(
            "SELECT home_office_id FROM patient WHERE id = ?1",
            [patient_id],
            |row| row.get(0),
        )
        .optional()?;
    let person_id = responsible_person(db, patient_id)?;
    Ok((person_id.unwrap_or_default(), office_id.unwrap_or_default()))
}

pub fn family_balances(
    db: &Db,
    reader: &Reader,
    practice_id: &str,
) -> Result<Vec<FamilyBalance>, CommandError> {
    commands::read(
        db,
        reader,
        FAMILY_BALANCES,
        VIEW_LEDGER,
        ReadTarget::Scope {
            table: PRACTICE_TABLE,
            id: practice_id,
        },
        |db| balances_by_family(db, practice_id),
    )
}

fn balances_by_family(db: &Db, practice_id: &str) -> rusqlite::Result<Vec<FamilyBalance>> {
    let person = canonical_person_expr("line.responsible_person_id");
    let mut statement = db.conn().prepare_cached(&format!(
        "SELECT {person}, SUM(line.debit_cents) - SUM(line.credit_cents) \
         FROM journal_line line \
         JOIN account ON account.id = line.account_id \
                     AND account.role = ?1 AND account.practice_id = ?2 \
         JOIN chart ON chart.id = line.chart_id AND chart.role IN (?3, ?4) \
         GROUP BY {person} \
         ORDER BY {person}"
    ))?;
    statement
        .query_map(
            params![
                ACCOUNTS_RECEIVABLE,
                practice_id,
                OFFICE_CHART_ROLE,
                MERGED_CHART_ROLE,
            ],
            |row| {
                Ok(FamilyBalance {
                    responsible_person_id: row.get(0)?,
                    balance_cents: row.get(1)?,
                })
            },
        )?
        .collect()
}

fn post(
    db: &Db,
    request: &CommandRequest,
    receipt: &NewReceipt,
    required_patient_id: Option<&str>,
    command_id: &str,
) -> Result<String, ReceiptError> {
    if let Some(patient_id) = required_patient_id {
        if responsible_person(db, patient_id)?.is_none() {
            return Err(ReceiptError::UnknownPatient);
        }
        for allocation in receipt.allocations {
            if patient_of_procedure(db, allocation.procedure_id)?.as_deref() != Some(patient_id) {
                return Err(ReceiptError::UnknownCharge);
            }
        }
    }
    let allocated_cents = checked_allocated_cents(receipt.amount_cents, receipt.allocations)?;
    let source = checked_source(receipt.method, receipt.source)?;
    let practice_id = office_practice(db, receipt.office_id)?;
    let occurred_on = local_time::local_today(db, receipt.office_id)?;
    let charges = receipt
        .allocations
        .iter()
        .map(|allocation| allocated_charge(db, allocation))
        .collect::<Result<Vec<_>, _>>()?;
    let receipt_id = insert_receipt(db, receipt, source, command_id)?;
    for charge in &charges {
        insert_allocation(db, &receipt_id, charge.allocation, command_id)?;
    }
    let undeposited = account_id(db, &practice_id, UNDEPOSITED_FUNDS)?;
    let receivable = account_id(db, &practice_id, ACCOUNTS_RECEIVABLE)?;
    let mut lines = vec![NewLine::debit(
        &undeposited,
        receipt.office_id,
        receipt.amount_cents,
    )];
    for charge in &charges {
        lines.push(NewLine {
            chart_id: Some(&charge.chart_id),
            procedure_id: Some(charge.allocation.procedure_id),
            responsible_person_id: Some(&charge.responsible_person_id),
            ..NewLine::credit(
                &receivable,
                &charge.office_id,
                charge.allocation.amount_cents,
            )
        });
    }
    let remainder_cents = receipt.amount_cents - allocated_cents;
    let patient_credit = if remainder_cents > 0 {
        Some(account_id(db, &practice_id, PATIENT_CREDIT)?)
    } else {
        None
    };
    if let Some(patient_credit) = &patient_credit {
        lines.push(NewLine {
            responsible_person_id: Some(receipt.payer_person_id),
            ..NewLine::credit(patient_credit, receipt.office_id, remainder_cents)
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
    )
    .map_err(ReceiptError::Journal)?;
    audit_patients(db, request, POST_RECEIPT, &receipt_id, &charges, command_id)?;
    Ok(receipt_id)
}

struct StoredAllocation {
    receipt_id: String,
    procedure_id: String,
    amount_cents: i64,
    is_reversed: bool,
}

fn stored_allocation(db: &Db, allocation_id: &str) -> rusqlite::Result<Option<StoredAllocation>> {
    db.conn()
        .query_row(
            "SELECT receipt_id, procedure_id, amount_cents, reversed_by_command_id IS NOT NULL \
             FROM allocation WHERE id = ?1",
            [allocation_id],
            |row| {
                Ok(StoredAllocation {
                    receipt_id: row.get(0)?,
                    procedure_id: row.get(1)?,
                    amount_cents: row.get(2)?,
                    is_reversed: row.get(3)?,
                })
            },
        )
        .optional()
}

fn receipt_patients(db: &Db, receipt_id: &str) -> rusqlite::Result<Vec<String>> {
    let allocated = patients_in(
        db,
        "SELECT DISTINCT chart.patient_id FROM allocation \
         JOIN procedure ON procedure.id = allocation.procedure_id \
         JOIN chart ON chart.id = procedure.chart_id \
         WHERE allocation.receipt_id = ?1 ORDER BY chart.patient_id",
        receipt_id,
    )?;
    if !allocated.is_empty() {
        return Ok(allocated);
    }
    patients_in(
        db,
        "SELECT responsible_party.patient_id FROM receipt \
         JOIN responsible_party ON responsible_party.person_id = receipt.payer_person_id \
                               AND responsible_party.effective_to IS NULL \
         WHERE receipt.id = ?1 ORDER BY responsible_party.patient_id",
        receipt_id,
    )
}

fn patients_in(db: &Db, sql: &str, receipt_id: &str) -> rusqlite::Result<Vec<String>> {
    let mut statement = db.conn().prepare(sql)?;
    statement
        .query_map([receipt_id], |row| row.get(0))?
        .collect()
}

fn unapply(
    db: &Db,
    request: &CommandRequest,
    allocation_id: &str,
    reason: &str,
    command_id: &str,
) -> Result<String, ReceiptError> {
    if reason.trim().is_empty() {
        return Err(ReceiptError::ReasonRequired);
    }
    let allocation =
        stored_allocation(db, allocation_id)?.ok_or(ReceiptError::UnknownAllocation)?;
    if allocation.is_reversed {
        return Err(ReceiptError::AllocationAlreadyReversed);
    }
    let receipt = stored_receipt(db, &allocation.receipt_id)?;
    receipt.require_standing()?;
    let Some(payer_person_id) = receipt.payer_person_id.as_deref() else {
        return Err(ReceiptError::NotAPatientReceipt);
    };
    let charge = posted_charge(db, &allocation.procedure_id)?;
    let practice_id = office_practice(db, &receipt.office_id)?;
    let occurred_on = local_time::local_today(db, &receipt.office_id)?;
    db.conn().execute(
        "UPDATE allocation SET reversed_by_command_id = ?1, reversal_reason = ?2 WHERE id = ?3",
        params![command_id, reason, allocation_id],
    )?;
    let receivable = account_id(db, &practice_id, ACCOUNTS_RECEIVABLE)?;
    let patient_credit = account_id(db, &practice_id, PATIENT_CREDIT)?;
    let lines = [
        NewLine {
            chart_id: Some(&charge.chart_id),
            procedure_id: Some(&allocation.procedure_id),
            responsible_person_id: Some(&charge.responsible_person_id),
            ..NewLine::debit(&receivable, &charge.office_id, allocation.amount_cents)
        },
        NewLine {
            responsible_person_id: Some(payer_person_id),
            ..NewLine::credit(&patient_credit, &receipt.office_id, allocation.amount_cents)
        },
    ];
    let entry_id = journal::post_entry(
        db,
        &NewEntry {
            practice_id: &practice_id,
            occurred_on,
            command_id,
            lines: &lines,
        },
    )
    .map_err(ReceiptError::Journal)?;
    commands::audit_success(
        db,
        request,
        UNAPPLY_ALLOCATION,
        ALLOCATION_TABLE,
        allocation_id,
        Some(&charge.patient_id),
        command_id,
    )?;
    Ok(entry_id)
}

fn refund(
    db: &Db,
    request: &CommandRequest,
    receipt_id: &str,
    amount_cents: i64,
    method: Tender,
    reason: &str,
    command_id: &str,
) -> Result<String, ReceiptError> {
    if reason.trim().is_empty() {
        return Err(ReceiptError::ReasonRequired);
    }
    if amount_cents <= 0 {
        return Err(ReceiptError::AmountNotPositive);
    }
    let receipt = stored_receipt(db, receipt_id)?;
    receipt.require_standing()?;
    let Some(payer_person_id) = receipt.payer_person_id.as_deref() else {
        return Err(ReceiptError::NotAPatientReceipt);
    };
    let refundable_cents = receipt.available_cents();
    if amount_cents > refundable_cents {
        return Err(ReceiptError::RefundExceedsCredit {
            refundable_cents,
            requested_cents: amount_cents,
        });
    }
    let practice_id = office_practice(db, &receipt.office_id)?;
    let occurred_on = local_time::local_today(db, &receipt.office_id)?;
    let refund_id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO refund (id, receipt_id, amount_cents, method, reason, command_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            refund_id,
            receipt_id,
            amount_cents,
            method.as_str(),
            reason,
            command_id
        ],
    )?;
    let patient_credit = account_id(db, &practice_id, PATIENT_CREDIT)?;
    let bank = account_id(db, &practice_id, BANK)?;
    let lines = [
        NewLine {
            responsible_person_id: Some(payer_person_id),
            ..NewLine::debit(&patient_credit, &receipt.office_id, amount_cents)
        },
        NewLine::credit(&bank, &receipt.office_id, amount_cents),
    ];
    journal::post_entry(
        db,
        &NewEntry {
            practice_id: &practice_id,
            occurred_on,
            command_id,
            lines: &lines,
        },
    )
    .map_err(ReceiptError::Journal)?;
    crate::waitlist_policy::mark_deposit_refunded_for_receipt(db, receipt_id)?;
    let patient_ids = receipt_patients(db, receipt_id)?;
    let audited_patients: Vec<Option<&str>> = if patient_ids.is_empty() {
        vec![None]
    } else {
        patient_ids.iter().map(|id| Some(id.as_str())).collect()
    };
    for patient_id in audited_patients {
        commands::audit_success(
            db,
            request,
            REFUND_RECEIPT,
            RECEIPT_TABLE,
            receipt_id,
            patient_id,
            command_id,
        )?;
    }
    Ok(refund_id)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiptState {
    Standing,
    Voided,
}

impl ReceiptState {
    pub const ALL: [ReceiptState; 2] = [ReceiptState::Standing, ReceiptState::Voided];

    pub fn accepts_money_commands(self) -> bool {
        match self {
            ReceiptState::Standing => true,
            ReceiptState::Voided => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiptAction {
    Reverse,
    Apply,
    Refund,
    Unapply,
}

impl ReceiptAction {
    pub const ALL: [ReceiptAction; 4] = [
        ReceiptAction::Reverse,
        ReceiptAction::Apply,
        ReceiptAction::Refund,
        ReceiptAction::Unapply,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReverseBlock {
    Voided,
    Refunded,
    AppliedLater,
}

#[derive(Clone)]
struct StoredReceipt {
    office_id: String,
    payer_person_id: Option<String>,
    amount_cents: i64,
    allocated_cents: i64,
    refunded_cents: i64,
    later_live_applied_cents: i64,
    entry_reversed: bool,
}

impl StoredReceipt {
    fn state(&self) -> ReceiptState {
        if self.entry_reversed {
            ReceiptState::Voided
        } else {
            ReceiptState::Standing
        }
    }

    fn available_cents(&self) -> i64 {
        if !self.state().accepts_money_commands() {
            return 0;
        }
        self.amount_cents - self.allocated_cents - self.refunded_cents
    }

    fn reverse_block(&self) -> Option<ReverseBlock> {
        match self.state() {
            ReceiptState::Voided => Some(ReverseBlock::Voided),
            ReceiptState::Standing if self.refunded_cents > 0 => Some(ReverseBlock::Refunded),
            ReceiptState::Standing if self.later_live_applied_cents > 0 => {
                Some(ReverseBlock::AppliedLater)
            }
            ReceiptState::Standing => None,
        }
    }

    fn allows(&self, action: ReceiptAction) -> bool {
        if !self.state().accepts_money_commands() {
            return false;
        }
        match action {
            ReceiptAction::Reverse => self.reverse_block().is_none(),
            ReceiptAction::Apply | ReceiptAction::Refund => {
                self.payer_person_id.is_some() && self.available_cents() > 0
            }
            ReceiptAction::Unapply => self.payer_person_id.is_some(),
        }
    }

    fn allowed_actions(&self) -> Vec<ReceiptAction> {
        ReceiptAction::ALL
            .into_iter()
            .filter(|action| self.allows(*action))
            .collect()
    }

    fn require_standing(&self) -> Result<(), ReceiptError> {
        match self.state() {
            ReceiptState::Standing => Ok(()),
            ReceiptState::Voided => Err(ReceiptError::ReceiptReversed),
        }
    }
}

fn load_receipt(db: &Db, receipt_id: &str) -> rusqlite::Result<Option<StoredReceipt>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT office_id, payer_person_id, amount_cents, \
                (SELECT COALESCE(SUM(amount_cents), 0) FROM allocation \
                 WHERE receipt_id = receipt.id AND reversed_by_command_id IS NULL), \
                (SELECT COALESCE(SUM(amount_cents), 0) FROM refund WHERE receipt_id = receipt.id), \
                (SELECT COALESCE(SUM(amount_cents), 0) FROM allocation \
                 WHERE receipt_id = receipt.id AND reversed_by_command_id IS NULL \
                   AND command_id <> receipt.command_id), \
                EXISTS (SELECT 1 FROM journal_entry \
                        WHERE command_id = receipt.command_id AND state = ?2) \
         FROM receipt WHERE id = ?1",
    )?;
    statement
        .query_row(params![receipt_id, EntryState::Reversed.as_str()], |row| {
            Ok(StoredReceipt {
                office_id: row.get(0)?,
                payer_person_id: row.get(1)?,
                amount_cents: row.get(2)?,
                allocated_cents: row.get(3)?,
                refunded_cents: row.get(4)?,
                later_live_applied_cents: row.get(5)?,
                entry_reversed: row.get(6)?,
            })
        })
        .optional()
}

fn stored_receipt(db: &Db, receipt_id: &str) -> Result<StoredReceipt, ReceiptError> {
    load_receipt(db, receipt_id)?.ok_or(ReceiptError::UnknownReceipt)
}

pub(crate) fn receipt_state(db: &Db, receipt_id: &str) -> rusqlite::Result<ReceiptState> {
    load_receipt(db, receipt_id)?
        .map(|receipt| receipt.state())
        .ok_or(rusqlite::Error::QueryReturnedNoRows)
}

pub(crate) fn receipt_reverse_block(
    db: &Db,
    entry_id: &str,
) -> rusqlite::Result<Option<ReverseBlock>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT receipt.id FROM receipt \
         JOIN journal_entry entry ON entry.command_id = receipt.command_id \
         WHERE entry.id = ?1",
    )?;
    let receipt_id: Option<String> = statement
        .query_row([entry_id], |row| row.get(0))
        .optional()?;
    match receipt_id {
        Some(receipt_id) => {
            Ok(load_receipt(db, &receipt_id)?.and_then(|receipt| receipt.reverse_block()))
        }
        None => Ok(None),
    }
}

pub(crate) fn receipt_time_unapply_entries(
    db: &Db,
    receipt_entry_id: &str,
) -> rusqlite::Result<Vec<String>> {
    let mut statement = db.conn().prepare(
        "SELECT unapply_entry.id FROM journal_entry receipt_entry \
         JOIN receipt ON receipt.command_id = receipt_entry.command_id \
         JOIN allocation ON allocation.receipt_id = receipt.id \
                        AND allocation.command_id = receipt.command_id \
         JOIN journal_entry unapply_entry \
              ON unapply_entry.command_id = allocation.reversed_by_command_id \
         WHERE receipt_entry.id = ?1 \
         ORDER BY allocation.position",
    )?;
    statement
        .query_map([receipt_entry_id], |row| row.get(0))?
        .collect()
}

fn apply(
    db: &Db,
    request: &CommandRequest,
    receipt_id: &str,
    allocations: &[NewAllocation],
    command_id: &str,
) -> Result<String, ReceiptError> {
    let receipt = stored_receipt(db, receipt_id)?;
    receipt.require_standing()?;
    let Some(payer_person_id) = receipt.payer_person_id.as_deref() else {
        return Err(ReceiptError::NotAPatientReceipt);
    };
    if allocations.is_empty() {
        return Err(ReceiptError::NoAllocations);
    }
    let applied_cents = checked_allocated_cents(receipt.amount_cents, allocations)?;
    let available_cents = receipt.available_cents();
    if applied_cents > available_cents {
        return Err(ReceiptError::AllocationExceedsAvailable {
            available_cents,
            allocated_cents: applied_cents,
        });
    }
    let practice_id = office_practice(db, &receipt.office_id)?;
    let occurred_on = local_time::local_today(db, &receipt.office_id)?;
    let charges = allocations
        .iter()
        .map(|allocation| allocated_charge(db, allocation))
        .collect::<Result<Vec<_>, _>>()?;
    for charge in &charges {
        insert_allocation(db, receipt_id, charge.allocation, command_id)?;
    }
    let patient_credit = account_id(db, &practice_id, PATIENT_CREDIT)?;
    let receivable = account_id(db, &practice_id, ACCOUNTS_RECEIVABLE)?;
    let mut lines = vec![NewLine {
        responsible_person_id: Some(payer_person_id),
        ..NewLine::debit(&patient_credit, &receipt.office_id, applied_cents)
    }];
    for charge in &charges {
        lines.push(NewLine {
            chart_id: Some(&charge.chart_id),
            procedure_id: Some(charge.allocation.procedure_id),
            responsible_person_id: Some(&charge.responsible_person_id),
            ..NewLine::credit(
                &receivable,
                &charge.office_id,
                charge.allocation.amount_cents,
            )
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
    )
    .map_err(ReceiptError::Journal)?;
    crate::waitlist_policy::mark_deposit_applied_for_receipt(db, receipt_id)?;
    audit_patients(
        db,
        request,
        APPLY_PATIENT_CREDIT,
        receipt_id,
        &charges,
        command_id,
    )?;
    Ok(receipt_id.to_string())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn post_unallocated_deposit_receipt(
    db: &Db,
    _request: &CommandRequest,
    office_id: &str,
    patient_id: &str,
    amount_cents: i64,
    method: Tender,
    source: Option<&str>,
    command_id: &str,
) -> Result<String, ReceiptError> {
    if amount_cents <= 0 {
        return Err(ReceiptError::AmountNotPositive);
    }
    let payer_person_id =
        responsible_person(db, patient_id)?.ok_or(ReceiptError::UnknownPatient)?;
    let source = checked_source(method.as_str(), source)?;
    let practice_id = office_practice(db, office_id)?;
    let occurred_on = local_time::local_today(db, office_id)?;
    let receipt = NewReceipt {
        office_id,
        payer_person_id: &payer_person_id,
        method: method.as_str(),
        source,
        amount_cents,
        allocations: &[],
    };
    let receipt_id = insert_receipt(db, &receipt, source, command_id)?;
    let undeposited = account_id(db, &practice_id, UNDEPOSITED_FUNDS)?;
    let patient_credit = account_id(db, &practice_id, PATIENT_CREDIT)?;
    let lines = [
        NewLine::debit(&undeposited, office_id, amount_cents),
        NewLine {
            responsible_person_id: Some(&payer_person_id),
            ..NewLine::credit(&patient_credit, office_id, amount_cents)
        },
    ];
    journal::post_entry(
        db,
        &NewEntry {
            practice_id: &practice_id,
            occurred_on,
            command_id,
            lines: &lines,
        },
    )
    .map_err(ReceiptError::Journal)?;
    Ok(receipt_id)
}

pub(crate) fn apply_deposit_receipt_credit(
    db: &Db,
    _request: &CommandRequest,
    patient_id: &str,
    receipt_id: &str,
    command_id: &str,
) -> Result<i64, ReceiptError> {
    let receipt = stored_receipt(db, receipt_id)?;
    receipt.require_standing()?;
    let Some(payer_person_id) = receipt.payer_person_id.as_deref() else {
        return Err(ReceiptError::NotAPatientReceipt);
    };
    let available_cents = receipt.available_cents();
    if available_cents <= 0 {
        return Ok(0);
    }
    let planned = allocate_oldest_first(db, patient_id, available_cents)?;
    if planned.is_empty() {
        return Ok(0);
    }
    let allocations: Vec<NewAllocation> = planned.iter().map(PlannedAllocation::as_new).collect();
    let applied_cents = checked_allocated_cents(receipt.amount_cents, &allocations)?;
    let practice_id = office_practice(db, &receipt.office_id)?;
    let occurred_on = local_time::local_today(db, &receipt.office_id)?;
    let charges = allocations
        .iter()
        .map(|allocation| allocated_charge(db, allocation))
        .collect::<Result<Vec<_>, _>>()?;
    for charge in &charges {
        insert_allocation(db, receipt_id, charge.allocation, command_id)?;
    }
    let patient_credit = account_id(db, &practice_id, PATIENT_CREDIT)?;
    let receivable = account_id(db, &practice_id, ACCOUNTS_RECEIVABLE)?;
    let mut lines = vec![NewLine {
        responsible_person_id: Some(payer_person_id),
        ..NewLine::debit(&patient_credit, &receipt.office_id, applied_cents)
    }];
    for charge in &charges {
        lines.push(NewLine {
            chart_id: Some(&charge.chart_id),
            procedure_id: Some(charge.allocation.procedure_id),
            responsible_person_id: Some(&charge.responsible_person_id),
            ..NewLine::credit(
                &receivable,
                &charge.office_id,
                charge.allocation.amount_cents,
            )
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
    )
    .map_err(ReceiptError::Journal)?;
    Ok(applied_cents)
}

pub(crate) fn checked_allocated_cents(
    amount_cents: i64,
    allocations: &[NewAllocation],
) -> Result<i64, ReceiptError> {
    if amount_cents <= 0
        || allocations
            .iter()
            .any(|allocation| allocation.amount_cents <= 0)
    {
        return Err(ReceiptError::AmountNotPositive);
    }
    let targets: HashSet<&str> = allocations
        .iter()
        .map(|allocation| allocation.procedure_id)
        .collect();
    if targets.len() != allocations.len() {
        return Err(ReceiptError::DuplicateAllocationTarget);
    }
    let allocated_cents: i64 = allocations
        .iter()
        .map(|allocation| allocation.amount_cents)
        .sum();
    if allocated_cents > amount_cents {
        return Err(ReceiptError::AllocationsExceedReceipt {
            receipt_cents: amount_cents,
            allocated_cents,
        });
    }
    Ok(allocated_cents)
}

fn receipt_office(db: &Db, receipt_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT office_id FROM receipt WHERE id = ?1",
            [receipt_id],
            |row| row.get(0),
        )
        .optional()
}

pub(crate) fn posting_offices<'a>(
    db: &Db,
    receiving_office_id: Option<&str>,
    charged_procedure_ids: impl IntoIterator<Item = &'a str>,
) -> rusqlite::Result<Vec<String>> {
    let mut office_ids: BTreeSet<String> =
        receiving_office_id.map(String::from).into_iter().collect();
    for procedure_id in charged_procedure_ids {
        office_ids.extend(charge_office(db, procedure_id)?);
    }
    Ok(office_ids.into_iter().collect())
}

fn charge_office(db: &Db, procedure_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT line.office_id FROM journal_line line \
             JOIN account ON account.id = line.account_id AND account.role = ?1 \
             WHERE line.procedure_id = ?2 ORDER BY line.id LIMIT 1",
            params![ACCOUNTS_RECEIVABLE, procedure_id],
            |row| row.get(0),
        )
        .optional()
}

pub(crate) fn office_practice(db: &Db, office_id: &str) -> Result<String, ReceiptError> {
    db.conn()
        .query_row(
            "SELECT practice_id FROM office WHERE id = ?1",
            [office_id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(ReceiptError::UnknownOffice)
}

pub(crate) struct PostedCharge {
    pub(crate) patient_id: String,
    pub(crate) chart_id: String,
    pub(crate) office_id: String,
    pub(crate) responsible_person_id: String,
}

pub(crate) fn posted_charge(db: &Db, procedure_id: &str) -> Result<PostedCharge, ReceiptError> {
    let (chart_id, chart_role, patient_id): (String, String, String) = db
        .conn()
        .query_row(
            "SELECT chart.id, chart.role, chart.patient_id FROM procedure \
             JOIN chart ON chart.id = procedure.chart_id WHERE procedure.id = ?1",
            [procedure_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?
        .ok_or(ReceiptError::UnknownCharge)?;
    if chart_role != OFFICE_CHART_ROLE && chart_role != MERGED_CHART_ROLE {
        return Err(ReceiptError::ImportedChartPostsNoMoney);
    }
    let (office_id, responsible_person_id): (String, String) = db
        .conn()
        .query_row(
            "SELECT line.office_id, line.responsible_person_id FROM journal_line line \
             JOIN account ON account.id = line.account_id AND account.role = ?1 \
             WHERE line.procedure_id = ?2 ORDER BY line.id LIMIT 1",
            params![ACCOUNTS_RECEIVABLE, procedure_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| unposted_charge(db, procedure_id))?;
    Ok(PostedCharge {
        patient_id,
        chart_id,
        office_id,
        responsible_person_id,
    })
}

fn unposted_charge(db: &Db, procedure_id: &str) -> ReceiptError {
    match db.conn().query_row(
        "SELECT code.code FROM procedure JOIN procedurecode code \
         ON code.id = procedure.procedure_code_id WHERE procedure.id = ?1",
        [procedure_id],
        |row| row.get(0),
    ) {
        Ok(code) => ReceiptError::ChargeNotPosted { code },
        Err(failure) => ReceiptError::Database(failure),
    }
}

pub(crate) fn allocated_charge<'a>(
    db: &Db,
    allocation: &'a NewAllocation<'a>,
) -> Result<AllocatedCharge<'a>, ReceiptError> {
    let PostedCharge {
        patient_id,
        chart_id,
        office_id,
        responsible_person_id,
    } = posted_charge(db, allocation.procedure_id)?;
    let open_cents = open_cents(db, allocation.procedure_id)?;
    if allocation.amount_cents > open_cents {
        return Err(ReceiptError::AllocationExceedsOpenBalance {
            procedure_id: allocation.procedure_id.to_string(),
            open_cents,
            allocated_cents: allocation.amount_cents,
        });
    }
    Ok(AllocatedCharge {
        allocation,
        patient_id,
        chart_id,
        office_id,
        responsible_person_id,
    })
}

fn open_cents(db: &Db, procedure_id: &str) -> rusqlite::Result<i64> {
    Ok(journal::standing_money_on_procedure(db, procedure_id)?.receivable_cents)
}

fn checked_source<'a>(
    method: &str,
    source: Option<&'a str>,
) -> Result<Option<&'a str>, ReceiptError> {
    let is_financing = method == Tender::Financing.as_str();
    match (is_financing, source.map(str::trim)) {
        (true, Some(text)) if !text.is_empty() => Ok(Some(text)),
        (true, _) => Err(ReceiptError::FinancingSourceRequired),
        (false, None) => Ok(None),
        (false, Some(_)) => Err(ReceiptError::SourceNeedsFinancing),
    }
}

fn insert_receipt(
    db: &Db,
    receipt: &NewReceipt,
    source: Option<&str>,
    command_id: &str,
) -> Result<String, ReceiptError> {
    let receipt_id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO receipt \
         (id, office_id, payer_kind, payer_person_id, method, source, amount_cents, received_at, command_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            receipt_id,
            receipt.office_id,
            PERSON_PAYER,
            receipt.payer_person_id,
            receipt.method,
            source,
            receipt.amount_cents,
            SqlInstant(db.now_utc()),
            command_id,
        ],
    )?;
    Ok(receipt_id)
}

pub(crate) fn insert_allocation(
    db: &Db,
    receipt_id: &str,
    allocation: &NewAllocation,
    command_id: &str,
) -> rusqlite::Result<()> {
    db.conn().execute(
        "INSERT INTO allocation (id, position, receipt_id, procedure_id, amount_cents, command_id) \
         VALUES (?5, (SELECT COALESCE(MAX(position), 0) + 1 FROM allocation), ?1, ?2, ?3, ?4)",
        params![
            receipt_id,
            allocation.procedure_id,
            allocation.amount_cents,
            command_id,
            new_ulid(db)?,
        ],
    )?;
    Ok(())
}

pub(crate) fn account_id(
    db: &Db,
    practice_id: &str,
    role: &'static str,
) -> Result<String, ReceiptError> {
    db.conn()
        .query_row(
            "SELECT id FROM account WHERE practice_id = ?1 AND role = ?2",
            [practice_id, role],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(ReceiptError::MissingAccount { role })
}

pub(crate) fn audit_patients(
    db: &Db,
    request: &CommandRequest,
    action: &str,
    receipt_id: &str,
    charges: &[AllocatedCharge],
    command_id: &str,
) -> rusqlite::Result<()> {
    let mut patients: Vec<Option<&str>> = Vec::new();
    for charge in charges {
        let patient = Some(charge.patient_id.as_str());
        if !patients.contains(&patient) {
            patients.push(patient);
        }
    }
    if patients.is_empty() {
        patients.push(None);
    }
    for patient_id in patients {
        commands::audit_success(
            db,
            request,
            action,
            RECEIPT_TABLE,
            receipt_id,
            patient_id,
            command_id,
        )?;
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedAllocation {
    pub procedure_id: String,
    pub amount_cents: i64,
}

impl PlannedAllocation {
    pub fn as_new(&self) -> NewAllocation<'_> {
        NewAllocation {
            procedure_id: &self.procedure_id,
            amount_cents: self.amount_cents,
        }
    }
}

pub fn allocate_oldest_first(
    db: &Db,
    patient_id: &str,
    amount_cents: i64,
) -> rusqlite::Result<Vec<PlannedAllocation>> {
    let mut remaining_cents = amount_cents.max(0);
    if remaining_cents == 0 {
        return Ok(Vec::new());
    }
    let entries = open_charges_oldest_first(db, patient_id)?;
    if entries.is_empty() {
        return Ok(Vec::new());
    }
    let patient_caps = patient_portions(db, &entries)?;
    let mut taken = vec![0i64; entries.len()];
    for (index, patient_cap) in patient_caps.iter().enumerate() {
        if remaining_cents == 0 {
            break;
        }
        let take = (*patient_cap).min(remaining_cents);
        taken[index] = take;
        remaining_cents -= take;
    }
    if remaining_cents > 0 {
        for (index, (_, open)) in entries.iter().enumerate() {
            if remaining_cents == 0 {
                break;
            }
            let left_open = open.saturating_sub(taken[index]);
            let take = left_open.min(remaining_cents);
            taken[index] += take;
            remaining_cents -= take;
        }
    }
    Ok(entries
        .into_iter()
        .zip(taken)
        .filter_map(|((procedure_id, _), amount_cents)| {
            (amount_cents > 0).then_some(PlannedAllocation {
                procedure_id,
                amount_cents,
            })
        })
        .collect())
}

fn open_charges_oldest_first(db: &Db, patient_id: &str) -> rusqlite::Result<Vec<(String, i64)>> {
    let mut entries = Vec::new();
    for procedure_id in charged_procedures_oldest_first(db, patient_id)? {
        let open = open_cents(db, &procedure_id)?;
        if open > 0 {
            entries.push((procedure_id, open));
        }
    }
    Ok(entries)
}

fn patient_portions(db: &Db, entries: &[(String, i64)]) -> rusqlite::Result<Vec<i64>> {
    let mut owed: BTreeMap<String, i64> = BTreeMap::new();
    for person_id in responsible_persons_of_charges(db, entries)? {
        for item in owed_by(db, &person_id)?.1.items {
            if let Some(procedure_id) = item.procedure_id {
                *owed.entry(procedure_id).or_default() += item.split.patient_cents;
            }
        }
    }
    Ok(entries
        .iter()
        .map(|(procedure_id, _)| owed.get(procedure_id).copied().unwrap_or(0))
        .collect())
}

fn responsible_persons_of_charges(
    db: &Db,
    entries: &[(String, i64)],
) -> rusqlite::Result<BTreeSet<String>> {
    let mut statement = db.conn().prepare_cached(&format!(
        "SELECT DISTINCT line.responsible_person_id FROM journal_line line \
         JOIN account ON account.id = line.account_id AND account.role = '{ACCOUNTS_RECEIVABLE}' \
         WHERE line.procedure_id = ?1 AND line.responsible_person_id IS NOT NULL"
    ))?;
    let mut persons = BTreeSet::new();
    for (procedure_id, _) in entries {
        for person_id in statement.query_map([procedure_id], |row| row.get::<_, String>(0))? {
            persons.insert(person_id?);
        }
    }
    Ok(persons)
}

struct CreditStep {
    receipt_id: String,
    allocations: Vec<PlannedAllocation>,
}

fn credit_plan(db: &Db, patient_id: &str) -> rusqlite::Result<Vec<CreditStep>> {
    let Some(person_id) = responsible_person(db, patient_id)? else {
        return Ok(Vec::new());
    };
    let credits = receipts_with_credit_oldest_first(db, &person_id)?;
    if credits.is_empty() {
        return Ok(Vec::new());
    }
    let entries = open_charges_oldest_first(db, patient_id)?;
    let mut portions: Vec<(String, i64)> = entries
        .iter()
        .map(|(procedure_id, _)| procedure_id.clone())
        .zip(patient_portions(db, &entries)?)
        .collect();
    let mut steps = Vec::new();
    for (receipt_id, available_cents) in credits {
        let allocations = take_from_portions(&mut portions, available_cents);
        if !allocations.is_empty() {
            steps.push(CreditStep {
                receipt_id,
                allocations,
            });
        }
    }
    Ok(steps)
}

fn take_from_portions(
    portions: &mut [(String, i64)],
    mut remaining_cents: i64,
) -> Vec<PlannedAllocation> {
    let mut taken = Vec::new();
    for (procedure_id, portion_cents) in portions.iter_mut() {
        let take = (*portion_cents).min(remaining_cents);
        if take > 0 {
            *portion_cents -= take;
            remaining_cents -= take;
            taken.push(PlannedAllocation {
                procedure_id: procedure_id.clone(),
                amount_cents: take,
            });
        }
    }
    taken
}

fn receipts_with_credit_oldest_first(
    db: &Db,
    person_id: &str,
) -> rusqlite::Result<Vec<(String, i64)>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT receipt.id FROM receipt \
         JOIN journal_entry entry ON entry.command_id = receipt.command_id \
         WHERE receipt.payer_kind = ?1 AND receipt.payer_person_id = ?2 \
         ORDER BY receipt.received_at, \
                  (SELECT MIN(id) FROM journal_line WHERE entry_id = entry.id)",
    )?;
    let receipt_ids = statement
        .query_map(params![PERSON_PAYER, person_id], |row| {
            row.get::<_, String>(0)
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut credits = Vec::new();
    for receipt_id in receipt_ids {
        let available_cents =
            load_receipt(db, &receipt_id)?.map_or(0, |receipt| receipt.available_cents());
        if available_cents > 0 {
            credits.push((receipt_id, available_cents));
        }
    }
    Ok(credits)
}

struct PayerReserve {
    cents: i64,
    write_off_cents: i64,
    basis: Basis,
}

struct ReserveEntry<'a> {
    procedure_id: &'a str,
    open_cents: i64,
    line: Option<&'a ActiveClaimLine>,
}

fn payer_reserves_for_procedures(
    db: &Db,
    entries: &[ReserveEntry],
) -> rusqlite::Result<BTreeMap<String, PayerReserve>> {
    let mut reserves = BTreeMap::new();
    let mut unclaimed_days: BTreeSet<(String, NaiveDate)> = BTreeSet::new();
    let mut open_by_procedure: HashMap<&str, i64> = HashMap::with_capacity(entries.len());
    for entry in entries {
        open_by_procedure
            .entry(entry.procedure_id)
            .or_insert(entry.open_cents);
        if let Some(line) = entry.line {
            let reserve = claim_line_reserve(db, line, entry.open_cents)?;
            reserves.insert(entry.procedure_id.to_string(), reserve);
        } else if let Some((chart_id, service_date)) =
            procedure_chart_and_date(db, entry.procedure_id)?
        {
            unclaimed_days.insert((chart_id, service_date));
        }
    }
    let mut shared_days: BTreeSet<(String, NaiveDate)> = BTreeSet::new();
    for (chart_id, service_date) in unclaimed_days {
        if shared_days.contains(&(chart_id.clone(), service_date)) {
            continue;
        }
        for (claimable, computed) in claims::claimable_year_shares(db, &chart_id, service_date)? {
            shared_days.insert((chart_id.clone(), claimable.service_date));
            let procedure_id = &claimable.procedure.procedure_id;
            let Some(&open) = open_by_procedure.get(procedure_id.as_str()) else {
                continue;
            };
            let (amounts, basis) = coverage::computed_amounts_and_basis(&computed);
            let share_writeoff_cents = amounts.map_or(0, |amounts| amounts.writeoff_cents);
            let share_cents =
                amounts.map_or(0, |amounts| amounts.writeoff_cents + amounts.insurer_cents);
            let carrier_paid = standing_carrier_allocated_cents(db, procedure_id)?;
            let written_off = standing_write_off_on_procedure(db, procedure_id)?;
            let cents = (share_cents - carrier_paid - written_off).clamp(0, open);
            reserves.insert(
                procedure_id.clone(),
                PayerReserve {
                    cents,
                    write_off_cents: (share_writeoff_cents - written_off).max(0).min(cents),
                    basis,
                },
            );
        }
    }
    Ok(reserves)
}

fn claim_line_reserve(
    db: &Db,
    line: &ActiveClaimLine,
    open: i64,
) -> rusqlite::Result<PayerReserve> {
    let basis = if line.is_dhmo {
        Basis::Dhmo
    } else {
        match (line.expected_cents, line.out_of_network_basis) {
            (Some(_), false) => Basis::Estimate,
            (Some(_), true) => Basis::OutOfNetworkEstimate,
            (None, _) => Basis::Unknown(UnknownReason::TermsUnknown),
        }
    };
    let Some(expected_cents) = line.expected_cents else {
        return Ok(PayerReserve {
            cents: 0,
            write_off_cents: 0,
            basis,
        });
    };
    let expected_writeoff = if line.in_network {
        line.fee_cents
            .saturating_sub(line.allowed_cents.min(line.fee_cents))
    } else {
        0
    };
    let carrier_paid = standing_carrier_allocated_cents(db, &line.procedure_id)?;
    let written_off = standing_write_off_on_procedure(db, &line.procedure_id)?;
    let remaining_insurer = (expected_cents - carrier_paid).max(0);
    let remaining_writeoff = (expected_writeoff - written_off).max(0);
    let cents = (remaining_insurer + remaining_writeoff).min(open);
    Ok(PayerReserve {
        cents,
        write_off_cents: remaining_writeoff.min(cents),
        basis,
    })
}

fn procedure_chart_and_date(
    db: &Db,
    procedure_id: &str,
) -> rusqlite::Result<Option<(String, NaiveDate)>> {
    let mut statement = db
        .conn()
        .prepare_cached("SELECT chart_id, service_date FROM procedure WHERE id = ?1")?;
    statement
        .query_row([procedure_id], |row| {
            Ok((row.get(0)?, row.get::<_, SqlDate>(1)?.0))
        })
        .optional()
}

fn standing_carrier_allocated_cents(db: &Db, procedure_id: &str) -> rusqlite::Result<i64> {
    let mut statement = db.conn().prepare_cached(
        "SELECT COALESCE(SUM(allocation.amount_cents), 0) \
         FROM allocation \
         JOIN receipt ON receipt.id = allocation.receipt_id AND receipt.payer_kind = ?2 \
         JOIN journal_entry entry ON entry.command_id = allocation.command_id AND entry.state = ?3 \
         WHERE allocation.procedure_id = ?1 AND allocation.reversed_by_command_id IS NULL",
    )?;
    statement.query_row(
        params![procedure_id, CARRIER_PAYER, EntryState::Standing.as_str()],
        |row| row.get(0),
    )
}

fn standing_write_off_on_procedure(db: &Db, procedure_id: &str) -> rusqlite::Result<i64> {
    let mut statement = db.conn().prepare_cached(
        "SELECT COALESCE(SUM(line.debit_cents), 0) \
         FROM journal_line line \
         JOIN journal_entry entry ON entry.id = line.entry_id AND entry.state = ?2 \
         JOIN account ON account.id = line.account_id AND account.role = ?3 \
         WHERE line.procedure_id = ?1",
    )?;
    statement.query_row(
        params![
            procedure_id,
            EntryState::Standing.as_str(),
            CONTRACTUAL_WRITE_OFF,
        ],
        |row| row.get(0),
    )
}

fn charged_procedures_oldest_first(db: &Db, patient_id: &str) -> rusqlite::Result<Vec<String>> {
    let mut statement = db.conn().prepare_cached(&format!(
        "SELECT line.procedure_id FROM journal_line line \
         JOIN account ON account.id = line.account_id AND account.role = '{ACCOUNTS_RECEIVABLE}' \
         JOIN journal_entry entry ON entry.id = line.entry_id \
         JOIN procedure ON procedure.id = line.procedure_id \
         JOIN chart ON chart.id = procedure.chart_id \
                   AND chart.patient_id = ?1 AND chart.role IN ('{OFFICE_CHART_ROLE}', '{MERGED_CHART_ROLE}') \
         WHERE line.debit_cents > 0 AND entry.state = '{STANDING}' AND entry.reverses_id IS NULL \
         GROUP BY line.procedure_id \
         ORDER BY MIN(entry.occurred_on), MIN(line.id)",
        STANDING = EntryState::Standing.as_str(),
    ))?;
    statement
        .query_map([patient_id], |row| row.get(0))?
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LedgerRowKind {
    Charge,
    LateCancelFee,
    FeeWaiver,
    Payment,
    CreditApplied,
    Unapplied,
    Refund,
    WriteOff,
    InsurancePayment,
    InsuranceRecoupment,
    InsuranceUnposted,
    Reversal,
}

impl LedgerRowKind {
    pub fn as_str(self) -> &'static str {
        match self {
            LedgerRowKind::Charge => "charge",
            LedgerRowKind::LateCancelFee => "late_cancel_fee",
            LedgerRowKind::FeeWaiver => "fee_waiver",
            LedgerRowKind::Payment => "payment",
            LedgerRowKind::CreditApplied => "credit_applied",
            LedgerRowKind::Unapplied => "unapplied",
            LedgerRowKind::Refund => "refund",
            LedgerRowKind::WriteOff => "write_off",
            LedgerRowKind::InsurancePayment => "insurance_payment",
            LedgerRowKind::InsuranceRecoupment => "insurance_recoupment",
            LedgerRowKind::InsuranceUnposted => "insurance_unposted",
            LedgerRowKind::Reversal => "reversal",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowAction {
    Reverse,
    Refund,
    Unapply,
    Waive,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerRow {
    pub kind: LedgerRowKind,
    pub occurred_on: NaiveDate,
    pub code: Option<String>,
    pub tooth: Option<String>,
    pub surfaces: Option<String>,
    pub provider: Option<String>,
    pub tender: Option<String>,
    pub payer: Option<String>,
    pub amount_cents: i64,
    pub procedure_id: Option<String>,
    pub receipt_id: Option<String>,
    pub allocation_id: Option<String>,
    pub late_cancel_fee_id: Option<String>,
    pub entry_id: String,
    pub refundable_cents: Option<i64>,
    pub reason: Option<String>,
    pub entry_state: EntryState,
    pub reverses_id: Option<String>,
    pub allowed_actions: Vec<RowAction>,
    pub entry_total_cents: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingClaim {
    pub claim_id: String,
    pub submitted_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnchargedProcedure {
    pub procedure_id: String,
    pub code: String,
    pub tooth: Option<String>,
    pub surfaces: Option<String>,
    pub provider: String,
    pub fee_cents: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatientLedger {
    pub responsible_person_id: String,
    pub balance_cents: i64,
    pub patient_due_cents: i64,
    pub insurance_pending_cents: i64,
    pub write_off_pending_cents: i64,
    pub insurance_estimate_cents: i64,
    pub write_off_estimate_cents: i64,
    pub insurance_estimate_basis: Option<Basis>,
    pub pending_claims: Vec<PendingClaim>,
    pub credit_cents: i64,
    pub applicable_credit_cents: i64,
    pub uncharged: Vec<UnchargedProcedure>,
    pub rows: Vec<LedgerRow>,
    pub payment_plan: Option<PaymentPlan>,
}

#[derive(Clone)]
struct ProcedureDetail {
    code: String,
    tooth: Option<String>,
    surfaces: Option<String>,
    provider: String,
}

struct RawRow {
    entry_id: String,
    occurred_on: NaiveDate,
    sort_line: i64,
    procedure_id: Option<String>,
    receipt_id: Option<String>,
    allocation_id: Option<String>,
    late_cancel_fee_id: Option<String>,
    tender: Option<String>,
    amount_cents: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FamilyStatementMember {
    pub patient_id: String,
    pub patient_name: String,
    pub balance_cents: i64,
    pub awaiting_insurance_cents: i64,
    pub insurance_estimate_cents: i64,
    pub write_off_pending_cents: i64,
    pub write_off_estimate_cents: i64,
    pub patient_due_cents: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FamilyStatementRow {
    pub patient_id: Option<String>,
    pub patient_name: String,
    pub posted_on: NaiveDate,
    pub kind: LedgerRowKind,
    pub description: String,
    pub code: Option<String>,
    pub tooth: Option<String>,
    pub tender: Option<String>,
    pub payer: Option<String>,
    pub amount_cents: i64,
    pub entry_id: String,
    pub entry_state: EntryState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FamilyStatementPendingClaim {
    pub claim_id: String,
    pub patient_id: String,
    pub patient_name: String,
    pub submitted_at: Option<String>,
    pub awaiting_insurance_cents: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FamilyStatement {
    pub guarantor_person_id: String,
    pub guarantor_name: String,
    pub as_of: NaiveDate,
    pub members: Vec<FamilyStatementMember>,
    pub rows: Vec<FamilyStatementRow>,
    pub pending_claims: Vec<FamilyStatementPendingClaim>,
    pub total_balance_cents: i64,
    pub total_awaiting_insurance_cents: i64,
    pub total_insurance_estimate_cents: i64,
    pub total_write_off_pending_cents: i64,
    pub total_write_off_estimate_cents: i64,
    pub total_patient_due_cents: i64,
    pub credit_cents: i64,
}

pub fn family_statement(
    db: &Db,
    reader: &Reader,
    patient_id: &str,
    through: Option<NaiveDate>,
) -> Result<FamilyStatement, CommandError> {
    commands::read(
        db,
        reader,
        FAMILY_STATEMENT,
        VIEW_LEDGER,
        ReadTarget::Scope {
            table: PATIENT_TABLE,
            id: patient_id,
        },
        |db| {
            let statement = build_family_statement(db, patient_id, through)?;
            audit_family_statement_patients(db, reader.user_id, patient_id, &statement)?;
            Ok::<_, ReceiptError>(statement)
        },
    )
}

fn audit_family_statement_patients(
    db: &Db,
    user_id: &str,
    patient_id: &str,
    statement: &FamilyStatement,
) -> rusqlite::Result<()> {
    let mut shown = BTreeSet::new();
    shown.extend(
        statement
            .members
            .iter()
            .map(|member| member.patient_id.clone()),
    );
    shown.extend(
        statement
            .rows
            .iter()
            .filter_map(|row| row.patient_id.clone()),
    );
    shown.remove(patient_id);
    for other_patient_id in shown {
        commands::audit_read_once(
            db,
            user_id,
            FAMILY_STATEMENT,
            PATIENT_TABLE,
            &other_patient_id,
            &other_patient_id,
        )?;
    }
    Ok(())
}

fn build_family_statement(
    db: &Db,
    patient_id: &str,
    through: Option<NaiveDate>,
) -> Result<FamilyStatement, ReceiptError> {
    let guarantor_person_id =
        responsible_person(db, patient_id)?.ok_or(ReceiptError::UnknownPatient)?;
    let guarantor_name = person_display_name(db, &guarantor_person_id)?;
    let as_of = match through {
        Some(day) => day,
        None => local_time::the_practice_today(db)?,
    };
    let (totals, split) = owed_by_through(db, &guarantor_person_id, through)?;
    let active_members = crate::patients::active_patients_for_guarantor(
        db,
        &responsible_person_expr("patient"),
        &guarantor_person_id,
    )?;
    let names: BTreeMap<String, String> = active_members.iter().cloned().collect();
    let members = active_members
        .into_iter()
        .map(|(member_id, patient_name)| {
            let member_split = split
                .items
                .iter()
                .filter(|item| item.patient_id == member_id)
                .fold(ReceivableSplit::default(), |sum, item| {
                    sum.plus(&item.split)
                });
            FamilyStatementMember {
                patient_id: member_id,
                patient_name,
                balance_cents: member_split.balance_cents(),
                awaiting_insurance_cents: member_split.insurance_cents,
                insurance_estimate_cents: member_split.insurance_estimate_cents,
                write_off_pending_cents: member_split.write_off_pending_cents,
                write_off_estimate_cents: member_split.write_off_estimate_cents,
                patient_due_cents: member_split.patient_cents,
            }
        })
        .collect();
    let rows = ledger_rows_through(db, &guarantor_person_id, through)?
        .into_iter()
        .map(|row| family_statement_row(db, row, &names, &guarantor_name))
        .collect::<Result<Vec<_>, _>>()?;
    let pending_claims = family_pending_claims(db, &split, &names)?;
    Ok(FamilyStatement {
        credit_cents: patient_credit_cents_through(db, &guarantor_person_id, through)?,
        guarantor_person_id,
        guarantor_name,
        as_of,
        members,
        rows,
        pending_claims,
        total_balance_cents: totals.balance_cents(),
        total_awaiting_insurance_cents: totals.insurance_cents,
        total_insurance_estimate_cents: totals.insurance_estimate_cents,
        total_write_off_pending_cents: totals.write_off_pending_cents,
        total_write_off_estimate_cents: totals.write_off_estimate_cents,
        total_patient_due_cents: totals.patient_cents,
    })
}

fn person_display_name(db: &Db, person_id: &str) -> rusqlite::Result<String> {
    let mut statement = db
        .conn()
        .prepare_cached("SELECT first_name, last_name FROM person WHERE id = ?1")?;
    statement.query_row([person_id], |row| {
        Ok(crate::patients::display_name(
            &row.get::<_, String>(0)?,
            &row.get::<_, String>(1)?,
        ))
    })
}

fn patient_display_name(db: &Db, patient_id: &str) -> rusqlite::Result<String> {
    let mut statement = db.conn().prepare_cached(
        "SELECT person.first_name, person.last_name FROM patient \
         JOIN person ON person.id = patient.person_id \
         WHERE patient.id = ?1",
    )?;
    statement.query_row([patient_id], |row| {
        Ok(crate::patients::display_name(
            &row.get::<_, String>(0)?,
            &row.get::<_, String>(1)?,
        ))
    })
}

fn statement_row_description(row: &LedgerRow) -> String {
    if let Some(code) = &row.code {
        let mut parts = vec![code.clone()];
        if let Some(tooth) = &row.tooth {
            parts.push(format!("#{tooth}"));
        }
        if let Some(surfaces) = &row.surfaces {
            parts.push(surfaces.clone());
        }
        if let Some(provider) = &row.provider {
            parts.push(provider.clone());
        }
        let base = parts.join(" ");
        return match &row.payer {
            Some(payer) => format!("{base} · {payer}"),
            None => base,
        };
    }
    if let Some(tender) = &row.tender {
        return match &row.payer {
            Some(payer) => format!("{payer} · {tender}"),
            None => tender.clone(),
        };
    }
    row.reason.clone().unwrap_or_default()
}

fn family_statement_row(
    db: &Db,
    row: LedgerRow,
    names: &BTreeMap<String, String>,
    guarantor_name: &str,
) -> Result<FamilyStatementRow, ReceiptError> {
    let patient_id = match row.procedure_id.as_deref() {
        Some(procedure_id) => patient_of_procedure(db, procedure_id)?,
        None => None,
    };
    let patient_name = match patient_id.as_deref() {
        Some(id) => match names.get(id) {
            Some(name) => name.clone(),
            None => patient_display_name(db, id)?,
        },
        None => guarantor_name.to_string(),
    };
    let description = statement_row_description(&row);
    Ok(FamilyStatementRow {
        patient_id,
        patient_name,
        posted_on: row.occurred_on,
        kind: row.kind,
        description,
        code: row.code,
        tooth: row.tooth,
        tender: row.tender,
        payer: row.payer,
        amount_cents: row.amount_cents,
        entry_id: row.entry_id,
        entry_state: row.entry_state,
    })
}

fn family_pending_claims(
    db: &Db,
    split: &SplitReceivables,
    names: &BTreeMap<String, String>,
) -> rusqlite::Result<Vec<FamilyStatementPendingClaim>> {
    split
        .claims
        .iter()
        .map(|claim| {
            let patient_id: String = db.conn().query_row(
                "SELECT chart.patient_id FROM claim \
                 JOIN chart ON chart.id = claim.chart_id \
                 WHERE claim.id = ?1",
                [&claim.claim_id],
                |row| row.get(0),
            )?;
            let patient_name = match names.get(&patient_id) {
                Some(name) => name.clone(),
                None => patient_display_name(db, &patient_id)?,
            };
            let awaiting_insurance_cents: i64 = split
                .items
                .iter()
                .filter(|item| item.claim_id.as_deref() == Some(&claim.claim_id))
                .map(|item| item.split.insurance_cents)
                .sum();
            Ok(FamilyStatementPendingClaim {
                claim_id: claim.claim_id.clone(),
                patient_id,
                patient_name,
                submitted_at: claim.submitted_at.clone(),
                awaiting_insurance_cents,
            })
        })
        .collect()
}

pub fn patient_ledger(
    db: &Db,
    reader: &Reader,
    patient_id: &str,
) -> Result<PatientLedger, CommandError> {
    commands::read(
        db,
        reader,
        PATIENT_LEDGER,
        VIEW_LEDGER,
        ReadTarget::Scope {
            table: PATIENT_TABLE,
            id: patient_id,
        },
        |db| {
            let ledger = ledger_of(db, patient_id)?;
            audit_other_patients_shown(
                db,
                reader.user_id,
                patient_id,
                &ledger.rows,
                ledger
                    .payment_plan
                    .as_ref()
                    .map(|plan| plan.patient_id.as_str()),
            )?;
            Ok::<_, ReceiptError>(ledger)
        },
    )
}

fn audit_other_patients_shown(
    db: &Db,
    user_id: &str,
    patient_id: &str,
    rows: &[LedgerRow],
    plan_patient_id: Option<&str>,
) -> rusqlite::Result<()> {
    let mut shown = BTreeSet::new();
    for procedure_id in rows.iter().filter_map(|row| row.procedure_id.as_deref()) {
        shown.extend(patient_of_procedure(db, procedure_id)?);
    }
    if let Some(plan_patient) = plan_patient_id {
        shown.insert(plan_patient.to_string());
    }
    shown.remove(patient_id);
    for other_patient_id in shown {
        commands::audit_read_once(
            db,
            user_id,
            PATIENT_LEDGER,
            PATIENT_TABLE,
            &other_patient_id,
            &other_patient_id,
        )?;
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PatientMoney {
    pub balance_cents: i64,
    pub patient_due_cents: i64,
    pub insurance_estimate_cents: i64,
    pub write_off_estimate_cents: i64,
    pub insurance_pending_cents: i64,
    pub write_off_pending_cents: i64,
}

impl From<&ReceivableSplit> for PatientMoney {
    fn from(totals: &ReceivableSplit) -> PatientMoney {
        PatientMoney {
            balance_cents: totals.balance_cents(),
            patient_due_cents: totals.patient_cents,
            insurance_estimate_cents: totals.insurance_estimate_cents,
            write_off_estimate_cents: totals.write_off_estimate_cents,
            insurance_pending_cents: totals.insurance_cents,
            write_off_pending_cents: totals.write_off_pending_cents,
        }
    }
}

pub(crate) fn patient_money(db: &Db, patient_id: &str) -> Result<PatientMoney, ReceiptError> {
    let responsible_person_id =
        responsible_person(db, patient_id)?.ok_or(ReceiptError::UnknownPatient)?;
    Ok(PatientMoney::from(&owed_by(db, &responsible_person_id)?.0))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OpenReceivable {
    pub responsible_person_id: String,
    pub patient_id: String,
    pub procedure_id: Option<String>,
    pub office_id: String,
    pub aged_from: NaiveDate,
    pub insurance_aged_from: Option<NaiveDate>,
    pub claim_id: Option<String>,
    pub split: ReceivableSplit,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ReceivableSplit {
    pub patient_cents: i64,
    pub insurance_estimate_cents: i64,
    pub write_off_estimate_cents: i64,
    pub insurance_cents: i64,
    pub write_off_pending_cents: i64,
    pub basis: Option<Basis>,
}

impl ReceivableSplit {
    fn balance_cents(&self) -> i64 {
        self.patient_cents
            + self.insurance_estimate_cents
            + self.write_off_estimate_cents
            + self.insurance_cents
            + self.write_off_pending_cents
    }

    fn plus(self, other: &ReceivableSplit) -> ReceivableSplit {
        ReceivableSplit {
            patient_cents: self.patient_cents + other.patient_cents,
            insurance_estimate_cents: self.insurance_estimate_cents
                + other.insurance_estimate_cents,
            write_off_estimate_cents: self.write_off_estimate_cents
                + other.write_off_estimate_cents,
            insurance_cents: self.insurance_cents + other.insurance_cents,
            write_off_pending_cents: self.write_off_pending_cents + other.write_off_pending_cents,
            basis: match &other.basis {
                Some(next) => stronger_basis(self.basis, next.clone()),
                None => self.basis,
            },
        }
    }
}

pub(crate) fn open_receivables(db: &Db) -> rusqlite::Result<Vec<OpenReceivable>> {
    open_receivables_through(db, None)
}

pub(crate) fn open_receivables_through(
    db: &Db,
    through: Option<NaiveDate>,
) -> rusqlite::Result<Vec<OpenReceivable>> {
    Ok(split_receivables(db, None, through)?.items)
}

fn owed_by(
    db: &Db,
    responsible_person_id: &str,
) -> rusqlite::Result<(ReceivableSplit, SplitReceivables)> {
    owed_by_through(db, responsible_person_id, None)
}

fn owed_by_through(
    db: &Db,
    responsible_person_id: &str,
    through: Option<NaiveDate>,
) -> rusqlite::Result<(ReceivableSplit, SplitReceivables)> {
    let split = split_receivables(db, Some(responsible_person_id), through)?;
    let totals = split
        .items
        .iter()
        .fold(ReceivableSplit::default(), |sum, item| {
            sum.plus(&item.split)
        });
    Ok((totals, split))
}

fn map_plan_read_error(failure: PaymentPlanError) -> ReceiptError {
    match failure {
        PaymentPlanError::Zone(inner) => ReceiptError::Zone(inner),
        PaymentPlanError::Database(inner) => ReceiptError::Database(inner),
        _ => ReceiptError::Database(rusqlite::Error::InvalidQuery),
    }
}

fn ledger_of(db: &Db, patient_id: &str) -> Result<PatientLedger, ReceiptError> {
    let responsible_person_id =
        responsible_person(db, patient_id)?.ok_or(ReceiptError::UnknownPatient)?;
    let (totals, split) = owed_by(db, &responsible_person_id)?;
    let payment_plan =
        payment_plans::open_plan(db, &responsible_person_id).map_err(map_plan_read_error)?;
    Ok(PatientLedger {
        balance_cents: totals.balance_cents(),
        patient_due_cents: totals.patient_cents,
        insurance_pending_cents: totals.insurance_cents,
        write_off_pending_cents: totals.write_off_pending_cents,
        insurance_estimate_cents: totals.insurance_estimate_cents,
        write_off_estimate_cents: totals.write_off_estimate_cents,
        insurance_estimate_basis: totals.basis,
        pending_claims: split.claims,
        credit_cents: patient_credit_cents(db, &responsible_person_id)?,
        applicable_credit_cents: credit_plan(db, patient_id)?
            .iter()
            .flat_map(|step| &step.allocations)
            .map(|allocation| allocation.amount_cents)
            .sum(),
        uncharged: uncharged_procedures(db, patient_id)?,
        rows: ledger_rows(db, &responsible_person_id)?,
        payment_plan,
        responsible_person_id,
    })
}

fn stronger_basis(current: Option<Basis>, next: Basis) -> Option<Basis> {
    if matches!(
        current,
        Some(Basis::Estimate | Basis::OutOfNetworkEstimate | Basis::Dhmo)
    ) {
        return current;
    }
    if matches!(
        next,
        Basis::Estimate | Basis::OutOfNetworkEstimate | Basis::Dhmo
    ) || current.is_none()
    {
        return Some(next);
    }
    current
}

fn has_closed_claim(db: &Db, procedure_id: &str) -> rusqlite::Result<bool> {
    let mut statement = db.conn().prepare_cached(
        "SELECT EXISTS ( \
             SELECT 1 FROM claim_line line JOIN claim ON claim.id = line.claim_id \
             WHERE line.procedure_id = ?1 AND claim.status = ?2)",
    )?;
    statement.query_row(params![procedure_id, ClaimState::Closed.as_str()], |row| {
        row.get(0)
    })
}

pub(crate) fn responsible_person_expr(patient_alias: &str) -> String {
    format!(
        "COALESCE((SELECT person_id FROM responsible_party \
          WHERE patient_id = {patient_alias}.id AND effective_to IS NULL), \
          {patient_alias}.person_id)"
    )
}

fn responsible_person(db: &Db, patient_id: &str) -> rusqlite::Result<Option<String>> {
    let mut statement = db.conn().prepare_cached(&format!(
        "SELECT {} FROM patient WHERE id = ?1",
        responsible_person_expr("patient")
    ))?;
    statement
        .query_row([patient_id], |row| row.get(0))
        .optional()
}

pub(crate) fn balance_cents_by_patient(
    db: &Db,
    patient_ids: &[String],
) -> rusqlite::Result<BTreeMap<String, i64>> {
    if patient_ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let ids_json = crate::db::to_json(patient_ids)?;
    let patient_responsibles: Vec<(String, String)> = db.query_cached_all(
        &format!(
            "SELECT patient.id, {responsible} \
             FROM patient WHERE patient.id IN (SELECT value FROM json_each(?1))",
            responsible = responsible_person_expr("patient"),
        ),
        [ids_json],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
    )?;
    if patient_responsibles.is_empty() {
        return Ok(BTreeMap::new());
    }
    let distinct_targets: Vec<&str> = patient_responsibles
        .iter()
        .map(|(_, responsible)| responsible.as_str())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let source_to_target = canonical_person_source_map(db, &distinct_targets)?;
    let mut balance_by_target: HashMap<&str, i64> = HashMap::new();
    if !source_to_target.is_empty() {
        let source_ids: Vec<&str> = source_to_target.keys().map(String::as_str).collect();
        let source_ids_json = crate::db::to_json(&source_ids)?;
        let rows: Vec<(String, i64)> = db.query_cached_all(
            &format!(
                "SELECT line.responsible_person_id, SUM(line.debit_cents) - SUM(line.credit_cents) \
                 FROM journal_line line \
                 JOIN account ON account.id = line.account_id AND account.role = '{ACCOUNTS_RECEIVABLE}' \
                 JOIN chart ON chart.id = line.chart_id AND chart.role IN ('{OFFICE_CHART_ROLE}', '{MERGED_CHART_ROLE}') \
                 WHERE line.responsible_person_id IN (SELECT value FROM json_each(?1)) \
                 GROUP BY line.responsible_person_id"
            ),
            [source_ids_json],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
        )?;
        for (source_person_id, cents) in rows {
            if let Some(target_person_id) = source_to_target.get(&source_person_id) {
                *balance_by_target
                    .entry(target_person_id.as_str())
                    .or_default() += cents;
            }
        }
    }
    Ok(patient_responsibles
        .into_iter()
        .map(|(patient_id, responsible)| {
            let cents = balance_by_target
                .get(responsible.as_str())
                .copied()
                .unwrap_or(0);
            (patient_id, cents)
        })
        .collect())
}

fn receivable_by_procedure(
    db: &Db,
    person_id: &str,
) -> rusqlite::Result<Vec<(Option<String>, i64)>> {
    let Some(person_ids_json) = canonical_person_source_ids_json(db, person_id)? else {
        return Ok(Vec::new());
    };
    db.query_cached_all(
        &format!(
            "SELECT line.procedure_id, SUM(line.debit_cents) - SUM(line.credit_cents) \
             FROM journal_line line \
             JOIN account ON account.id = line.account_id AND account.role = '{ACCOUNTS_RECEIVABLE}' \
             JOIN chart ON chart.id = line.chart_id AND chart.role IN ('{OFFICE_CHART_ROLE}', '{MERGED_CHART_ROLE}') \
             WHERE line.responsible_person_id IN (SELECT value FROM json_each(?1)) \
             GROUP BY line.procedure_id"
        ),
        [person_ids_json],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
}

struct RawReceivable {
    responsible_person_id: String,
    patient_id: String,
    procedure_id: Option<String>,
    office_id: String,
    aged_from: NaiveDate,
    receivable_cents: i64,
}

struct SplitReceivables {
    items: Vec<OpenReceivable>,
    claims: Vec<PendingClaim>,
}

struct ActiveClaimLine {
    claim: PendingClaim,
    status: String,
    follows_claim_id: Option<String>,
    next_coverage_id: Option<String>,
    procedure_id: String,
    open_cents: i64,
    fee_cents: i64,
    allowed_cents: i64,
    expected_cents: Option<i64>,
    in_network: bool,
    out_of_network_basis: bool,
    is_dhmo: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reserving {
    BeforeSubmission,
    AfterSubmission,
}

struct Classified {
    raw: RawReceivable,
    claim_index: Option<usize>,
    reserving: Option<Reserving>,
}

fn raw_open_receivables(
    db: &Db,
    person_id: Option<&str>,
    through: Option<NaiveDate>,
) -> rusqlite::Result<Vec<RawReceivable>> {
    if let Some(target_person_id) = person_id {
        let Some(person_ids_json) = canonical_person_source_ids_json(db, target_person_id)? else {
            return Ok(Vec::new());
        };
        let mut statement = db.conn().prepare_cached(&format!(
            "SELECT chart.patient_id, line.procedure_id, line.office_id, \
                    COALESCE(procedure.service_date, MIN(entry.occurred_on)), \
                    SUM(line.debit_cents) - SUM(line.credit_cents) \
             FROM journal_line line \
             JOIN journal_entry entry ON entry.id = line.entry_id \
             JOIN account ON account.id = line.account_id AND account.role = '{ACCOUNTS_RECEIVABLE}' \
             JOIN chart ON chart.id = line.chart_id AND chart.role IN ('{OFFICE_CHART_ROLE}', '{MERGED_CHART_ROLE}') \
             LEFT JOIN procedure ON procedure.id = line.procedure_id \
             WHERE line.responsible_person_id IN (SELECT value FROM json_each(?1)) \
               AND (?2 IS NULL OR entry.occurred_on <= ?2) \
             GROUP BY chart.patient_id, line.procedure_id, line.office_id \
             HAVING SUM(line.debit_cents) - SUM(line.credit_cents) <> 0 \
             ORDER BY chart.patient_id, line.procedure_id, line.office_id"
        ))?;
        return statement
            .query_map(params![person_ids_json, through.map(SqlDate)], |row| {
                Ok(RawReceivable {
                    responsible_person_id: target_person_id.to_string(),
                    patient_id: row.get(0)?,
                    procedure_id: row.get(1)?,
                    office_id: row.get(2)?,
                    aged_from: row.get::<_, SqlDate>(3)?.0,
                    receivable_cents: row.get(4)?,
                })
            })?
            .collect();
    }
    let person = canonical_person_expr("line.responsible_person_id");
    let mut statement = db.conn().prepare_cached(&format!(
        "SELECT {person}, chart.patient_id, line.procedure_id, line.office_id, \
                COALESCE(procedure.service_date, MIN(entry.occurred_on)), \
                SUM(line.debit_cents) - SUM(line.credit_cents) \
         FROM journal_line line \
         JOIN journal_entry entry ON entry.id = line.entry_id \
         JOIN account ON account.id = line.account_id AND account.role = '{ACCOUNTS_RECEIVABLE}' \
         JOIN chart ON chart.id = line.chart_id AND chart.role IN ('{OFFICE_CHART_ROLE}', '{MERGED_CHART_ROLE}') \
         LEFT JOIN procedure ON procedure.id = line.procedure_id \
         WHERE line.responsible_person_id IS NOT NULL \
           AND (?1 IS NULL OR entry.occurred_on <= ?1) \
         GROUP BY {person}, chart.patient_id, line.procedure_id, line.office_id \
         HAVING SUM(line.debit_cents) - SUM(line.credit_cents) <> 0 \
         ORDER BY {person}, chart.patient_id, line.procedure_id, line.office_id"
    ))?;
    statement
        .query_map(params![through.map(SqlDate)], |row| {
            Ok(RawReceivable {
                responsible_person_id: row.get(0)?,
                patient_id: row.get(1)?,
                procedure_id: row.get(2)?,
                office_id: row.get(3)?,
                aged_from: row.get::<_, SqlDate>(4)?.0,
                receivable_cents: row.get(5)?,
            })
        })?
        .collect()
}

fn active_claim_lines(db: &Db, procedure_ids: &[&str]) -> rusqlite::Result<Vec<ActiveClaimLine>> {
    if procedure_ids.is_empty() {
        return Ok(Vec::new());
    }
    let procedure_ids_json = crate::db::to_json(procedure_ids)?;
    let mut statement = db.conn().prepare_cached(&format!(
        "SELECT claim.id, claim.submitted_at, claim.status, claim.follows_claim_id, \
                claim.next_coverage_id, line.procedure_id, line.open_cents, line.fee_cents, \
                line.allowed_cents, line.expected_cents, procedure.provider_id, \
                coverage.insurance_plan_id, \
                COALESCE((SELECT ipofs.allowed_fee_schedule_id \
                          FROM insurance_plan_office_fee_schedule ipofs \
                          WHERE ipofs.insurance_plan_id = plan.id \
                            AND ipofs.office_id = procedure.office_id), \
                         plan.allowed_fee_schedule_id), \
                plan.plan_kind = 'dhmo' \
         FROM claim_line line \
         JOIN claim ON claim.id = line.claim_id \
         JOIN procedure ON procedure.id = line.procedure_id \
         JOIN coverage ON coverage.id = claim.coverage_id \
         JOIN insurance_plan plan ON plan.id = coverage.insurance_plan_id \
         WHERE line.procedure_id IN (SELECT value FROM json_each(?1)) \
           AND claim.status IN ({active}) \
         ORDER BY claim.submitted_at, claim.id, line.line_number",
        active = ClaimState::sql_list(ClaimState::is_active)
    ))?;
    let rows = statement
        .query_map([procedure_ids_json], |row| {
            Ok((
                ActiveClaimLine {
                    claim: PendingClaim {
                        claim_id: row.get(0)?,
                        submitted_at: row.get(1)?,
                    },
                    status: row.get(2)?,
                    follows_claim_id: row.get(3)?,
                    next_coverage_id: row.get(4)?,
                    procedure_id: row.get(5)?,
                    open_cents: row.get(6)?,
                    fee_cents: row.get(7)?,
                    allowed_cents: row.get(8)?,
                    expected_cents: row.get(9)?,
                    in_network: true,
                    out_of_network_basis: false,
                    is_dhmo: row.get(13)?,
                },
                row.get::<_, String>(10)?,
                row.get::<_, String>(11)?,
                row.get::<_, Option<String>>(12)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut network_cache: HashMap<(String, String), bool> = HashMap::new();
    rows.into_iter()
        .map(|(mut line, provider_id, plan_id, allowed_schedule)| {
            if line.is_dhmo {
                line.in_network = true;
                line.out_of_network_basis = false;
            } else if allowed_schedule.is_none() {
                line.in_network = false;
                line.out_of_network_basis = false;
            } else {
                let key = (provider_id, plan_id);
                let in_network = if let Some(&cached) = network_cache.get(&key) {
                    cached
                } else {
                    let computed = crate::fee_catalog::provider_is_in_network(
                        db,
                        &key.0,
                        &key.1,
                        allowed_schedule.as_deref(),
                    )?;
                    *network_cache.entry(key).or_insert(computed)
                };
                line.in_network = in_network;
                line.out_of_network_basis = !in_network;
            }
            Ok(line)
        })
        .collect()
}

fn first_claim_by_procedure(lines: &[ActiveClaimLine]) -> BTreeMap<&str, usize> {
    let mut by_procedure = BTreeMap::new();
    for (index, line) in lines.iter().enumerate() {
        by_procedure
            .entry(line.procedure_id.as_str())
            .or_insert(index);
    }
    by_procedure
}

fn submitted_date(db: &Db, submitted_at: Option<&str>) -> rusqlite::Result<Option<NaiveDate>> {
    let Some(instant) = submitted_at.and_then(crate::dates::parse_instant) else {
        return Ok(None);
    };
    Ok(Some(local_time::the_practice_date_at(db, instant)?))
}

fn claim_index_of(raw: &RawReceivable, by_procedure: &BTreeMap<&str, usize>) -> Option<usize> {
    raw.procedure_id
        .as_deref()
        .filter(|_| raw.receivable_cents > 0)
        .and_then(|procedure_id| by_procedure.get(procedure_id).copied())
}

fn reserving_of(
    db: &Db,
    raw: &RawReceivable,
    claim: Option<&ActiveClaimLine>,
) -> rusqlite::Result<Option<Reserving>> {
    let Some(procedure_id) = raw
        .procedure_id
        .as_deref()
        .filter(|_| raw.receivable_cents > 0)
    else {
        return Ok(None);
    };
    let Some(line) = claim else {
        return Ok((!has_closed_claim(db, procedure_id)?).then_some(Reserving::BeforeSubmission));
    };
    let following = line.follows_claim_id.is_some();
    let Some(state) = ClaimState::parse(&line.status).filter(|_| !following) else {
        return Ok(None);
    };
    Ok(match state {
        ClaimState::Created => Some(Reserving::BeforeSubmission),
        _ if state.awaits_payer() && line.expected_cents.is_some() => {
            Some(Reserving::AfterSubmission)
        }
        _ => None,
    })
}

fn held_split(db: &Db, line: &ActiveClaimLine, receivable: i64) -> rusqlite::Result<(i64, i64)> {
    let Some(state) = ClaimState::parse(&line.status) else {
        return Ok((0, 0));
    };
    let following = line.follows_claim_id.is_some();
    procedure_split(db, line, state, following, receivable)
}

fn receivable_split(
    receivable: i64,
    held: (i64, i64),
    reserve: Option<(Reserving, &PayerReserve)>,
) -> ReceivableSplit {
    let Some((reserving, reserve)) = reserve else {
        let (pending, awaiting) = held;
        return ReceivableSplit {
            patient_cents: receivable - pending - awaiting,
            insurance_cents: awaiting,
            write_off_pending_cents: pending,
            ..ReceivableSplit::default()
        };
    };
    let insurer_cents = reserve.cents - reserve.write_off_cents;
    let (insurance_estimate_cents, insurance_cents) = match reserving {
        Reserving::BeforeSubmission => (insurer_cents, 0),
        Reserving::AfterSubmission => (0, insurer_cents),
    };
    ReceivableSplit {
        patient_cents: receivable - reserve.cents,
        insurance_estimate_cents,
        write_off_estimate_cents: reserve.write_off_cents,
        insurance_cents,
        write_off_pending_cents: 0,
        basis: Some(reserve.basis.clone()),
    }
}

fn split_one_receivable(
    db: &Db,
    row: Classified,
    claim_lines: &[ActiveClaimLine],
    reserve: Option<(Reserving, &PayerReserve)>,
) -> rusqlite::Result<(OpenReceivable, Option<usize>)> {
    let Classified {
        raw, claim_index, ..
    } = row;
    let held = match claim_index {
        Some(index) => held_split(db, &claim_lines[index], raw.receivable_cents)?,
        None => (0, 0),
    };
    let split = receivable_split(raw.receivable_cents, held, reserve);
    let attributed =
        claim_index.filter(|_| split.insurance_cents > 0 || split.write_off_pending_cents > 0);
    let insurance_aged_from = match attributed {
        Some(index) => submitted_date(db, claim_lines[index].claim.submitted_at.as_deref())?,
        None => None,
    };
    Ok((
        OpenReceivable {
            responsible_person_id: raw.responsible_person_id,
            patient_id: raw.patient_id,
            procedure_id: raw.procedure_id,
            office_id: raw.office_id,
            aged_from: raw.aged_from,
            insurance_aged_from,
            claim_id: attributed.map(|index| claim_lines[index].claim.claim_id.clone()),
            split,
        },
        attributed,
    ))
}

fn split_receivables(
    db: &Db,
    person_id: Option<&str>,
    through: Option<NaiveDate>,
) -> rusqlite::Result<SplitReceivables> {
    let raw_rows = raw_open_receivables(db, person_id, through)?;
    if raw_rows.is_empty() {
        return Ok(SplitReceivables {
            items: Vec::new(),
            claims: Vec::new(),
        });
    }
    let positive_procedure_ids: Vec<&str> = raw_rows
        .iter()
        .filter(|raw| raw.receivable_cents > 0)
        .filter_map(|raw| raw.procedure_id.as_deref())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let claim_lines = active_claim_lines(db, &positive_procedure_ids)?;
    let by_procedure = first_claim_by_procedure(&claim_lines);
    let mut rows = Vec::with_capacity(raw_rows.len());
    for raw in raw_rows {
        let claim_index = claim_index_of(&raw, &by_procedure);
        let reserving = reserving_of(db, &raw, claim_index.map(|index| &claim_lines[index]))?;
        rows.push(Classified {
            raw,
            claim_index,
            reserving,
        });
    }
    let entries: Vec<ReserveEntry> = rows
        .iter()
        .filter(|row| row.reserving.is_some())
        .filter_map(|row| {
            Some(ReserveEntry {
                procedure_id: row.raw.procedure_id.as_deref()?,
                open_cents: row.raw.receivable_cents,
                line: row.claim_index.map(|index| &claim_lines[index]),
            })
        })
        .collect();
    let reserves = payer_reserves_for_procedures(db, &entries)?;
    let mut items = Vec::with_capacity(rows.len());
    let mut claim_indices = BTreeSet::new();
    for row in rows {
        let reserve = row.reserving.zip(
            row.raw
                .procedure_id
                .as_ref()
                .and_then(|procedure_id| reserves.get(procedure_id)),
        );
        let (item, attributed) = split_one_receivable(db, row, &claim_lines, reserve)?;
        if let Some(index) = attributed {
            claim_indices.insert(index);
        }
        items.push(item);
    }
    let mut claims = Vec::new();
    for index in claim_indices {
        let claim = &claim_lines[index].claim;
        if !claims.contains(claim) {
            claims.push(claim.clone());
        }
    }
    Ok(SplitReceivables { items, claims })
}

fn procedure_split(
    db: &Db,
    line: &ActiveClaimLine,
    state: ClaimState,
    following: bool,
    receivable: i64,
) -> rusqlite::Result<(i64, i64)> {
    if state == ClaimState::Created && !following {
        return Ok((0, 0));
    }
    let held = state.awaits_payer()
        || (state == ClaimState::Created && following)
        || (state == ClaimState::Adjudicated && line.next_coverage_id.is_some());
    let adjudicated_open = state == ClaimState::Adjudicated && line.next_coverage_id.is_none();
    if !held && !adjudicated_open {
        return Ok((0, 0));
    }
    let pending = held_write_off(db, &line.claim.claim_id, &line.procedure_id, receivable)?;
    if held {
        return Ok((pending, receivable - pending));
    }
    let awaiting = line.open_cents.min(receivable - pending);
    Ok((pending, awaiting))
}

fn held_write_off(
    db: &Db,
    claim_id: &str,
    procedure_id: &str,
    receivable: i64,
) -> rusqlite::Result<i64> {
    let chain = claim_and_earlier(db, claim_id)?;
    for id in &chain {
        if standing_write_off_debit(db, procedure_id, id)? > 0 {
            return Ok(0);
        }
    }
    let mut settling = 0;
    for id in &chain {
        if let Some(write_off_cents) = stated_write_off(db, id, procedure_id)? {
            settling = write_off_cents;
            break;
        }
    }
    Ok(receivable.min(settling))
}

fn claim_and_earlier(db: &Db, claim_id: &str) -> rusqlite::Result<Vec<String>> {
    let mut tip = claim_id.to_string();
    let mut chain = vec![tip.clone()];
    while let Some(parent) = follows_claim(db, &tip)? {
        if chain.iter().any(|id| id == &parent) {
            break;
        }
        chain.push(parent.clone());
        tip = parent;
    }
    Ok(chain)
}

fn follows_claim(db: &Db, claim_id: &str) -> rusqlite::Result<Option<String>> {
    let mut statement = db
        .conn()
        .prepare_cached("SELECT follows_claim_id FROM claim WHERE id = ?1")?;
    statement
        .query_row([claim_id], |row| row.get(0))
        .optional()
        .map(Option::flatten)
}

fn stated_write_off(db: &Db, claim_id: &str, procedure_id: &str) -> rusqlite::Result<Option<i64>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT write_off_cents FROM claim_line \
         WHERE claim_id = ?1 AND procedure_id = ?2 AND payer_allowed_cents IS NOT NULL",
    )?;
    statement
        .query_row([claim_id, procedure_id], |row| row.get(0))
        .optional()
}

fn standing_write_off_debit(db: &Db, procedure_id: &str, claim_id: &str) -> rusqlite::Result<i64> {
    let mut statement = db.conn().prepare_cached(
        "SELECT COALESCE(SUM(line.debit_cents), 0) FROM journal_line line \
         JOIN journal_entry entry ON entry.id = line.entry_id AND entry.state = ?3 \
         JOIN account ON account.id = line.account_id AND account.role = ?4 \
         WHERE line.procedure_id = ?1 AND line.claim_id = ?2",
    )?;
    statement.query_row(
        params![
            procedure_id,
            claim_id,
            EntryState::Standing.as_str(),
            CONTRACTUAL_WRITE_OFF,
        ],
        |row| row.get(0),
    )
}

fn patient_credit_cents(db: &Db, person_id: &str) -> rusqlite::Result<i64> {
    patient_credit_cents_through(db, person_id, None)
}

pub(crate) fn patient_credit_for_patient(db: &Db, patient_id: &str) -> rusqlite::Result<i64> {
    let Some(person_id) = responsible_person(db, patient_id)? else {
        return Ok(0);
    };
    patient_credit_cents_through(db, &person_id, None)
}

fn patient_credit_cents_through(
    db: &Db,
    person_id: &str,
    through: Option<NaiveDate>,
) -> rusqlite::Result<i64> {
    let Some(person_ids_json) = canonical_person_source_ids_json(db, person_id)? else {
        return Ok(0);
    };
    let mut statement = db.conn().prepare_cached(
        "SELECT COALESCE(SUM(line.credit_cents) - SUM(line.debit_cents), 0) \
         FROM journal_line line \
         JOIN journal_entry entry ON entry.id = line.entry_id \
         JOIN account ON account.id = line.account_id AND account.role = ?1 \
         WHERE line.responsible_person_id IN (SELECT value FROM json_each(?2)) \
           AND (?3 IS NULL OR entry.occurred_on <= ?3)",
    )?;
    statement.query_row(
        params![PATIENT_CREDIT, person_ids_json, through.map(SqlDate)],
        |row| row.get(0),
    )
}

pub(crate) fn paid_by_person_since_cents(
    db: &Db,
    person_id: &str,
    since: NaiveDate,
) -> rusqlite::Result<i64> {
    let Some(person_ids_json) = canonical_person_source_ids_json(db, person_id)? else {
        return Ok(0);
    };
    let mut statement = db.conn().prepare_cached(&format!(
        "SELECT COALESCE(SUM( \
             receipt.amount_cents - COALESCE( \
                 (SELECT SUM(refund.amount_cents) FROM refund \
                  WHERE refund.receipt_id = receipt.id), 0)), 0) \
         FROM receipt \
         JOIN journal_entry entry ON entry.command_id = receipt.command_id \
         WHERE receipt.payer_kind = '{PERSON_PAYER}' \
           AND receipt.payer_person_id IN (SELECT value FROM json_each(?1)) \
           AND entry.state = '{STANDING}' \
           AND entry.occurred_on >= ?2",
        STANDING = EntryState::Standing.as_str(),
    ))?;
    statement.query_row(params![person_ids_json, SqlDate(since)], |row| row.get(0))
}

fn procedure_detail(db: &Db, procedure_id: &str) -> rusqlite::Result<ProcedureDetail> {
    let mut statement = db.conn().prepare_cached(
        "SELECT code.code, \
                (SELECT target.tooth FROM anatomical_target target \
                 WHERE target.procedure_id = procedure.id ORDER BY target.id LIMIT 1), \
                (SELECT target.surfaces FROM anatomical_target target \
                 WHERE target.procedure_id = procedure.id ORDER BY target.id LIMIT 1), \
                provider.name \
         FROM procedure \
         JOIN procedurecode code ON code.id = procedure.procedure_code_id \
         JOIN provider ON provider.id = procedure.provider_id \
         WHERE procedure.id = ?1",
    )?;
    statement.query_row([procedure_id], |row| {
        Ok(ProcedureDetail {
            code: row.get(0)?,
            tooth: row.get(1)?,
            surfaces: row.get(2)?,
            provider: row.get(3)?,
        })
    })
}

fn uncharged_procedures(db: &Db, patient_id: &str) -> rusqlite::Result<Vec<UnchargedProcedure>> {
    let mut statement = db.conn().prepare_cached(&format!(
        "SELECT procedure.id, procedure.fee_cents FROM procedure \
         JOIN chart ON chart.id = procedure.chart_id \
                   AND chart.patient_id = ?1 AND chart.role IN ('{OFFICE_CHART_ROLE}', '{MERGED_CHART_ROLE}') \
         WHERE procedure.status = ?2 \
         ORDER BY procedure.service_date, procedure.id"
    ))?;
    let completed = statement
        .query_map(params![patient_id, COMPLETED_STATUS], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<i64>>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut uncharged = Vec::new();
    for (procedure_id, fee_cents) in completed {
        if journal::standing_money_on_procedure(db, &procedure_id)?.production_credit_cents > 0 {
            continue;
        }
        let detail = procedure_detail(db, &procedure_id)?;
        uncharged.push(UnchargedProcedure {
            procedure_id,
            code: detail.code,
            tooth: detail.tooth,
            surfaces: detail.surfaces,
            provider: detail.provider,
            fee_cents,
        });
    }
    Ok(uncharged)
}

fn ledger_rows(db: &Db, person_id: &str) -> Result<Vec<LedgerRow>, ReceiptError> {
    ledger_rows_through(db, person_id, None)
}

fn ledger_rows_through(
    db: &Db,
    person_id: &str,
    through: Option<NaiveDate>,
) -> Result<Vec<LedgerRow>, ReceiptError> {
    let Some(person_ids_json) = canonical_person_source_ids_json(db, person_id)? else {
        return Ok(Vec::new());
    };
    let entry_line = "(SELECT MIN(id) FROM journal_line WHERE entry_id = entry.id)";
    let person_set = "(SELECT value FROM json_each(?1))";
    let charged_entries = format!(
        "(SELECT DISTINCT charged.entry_id FROM journal_line charged \
          JOIN account receivable ON receivable.id = charged.account_id \
                                 AND receivable.role = '{ACCOUNTS_RECEIVABLE}' \
          WHERE charged.responsible_person_id IN {person_set})"
    );
    let charged_procedures = format!(
        "(SELECT DISTINCT charged.procedure_id FROM journal_line charged \
          JOIN account receivable ON receivable.id = charged.account_id \
                                 AND receivable.role = '{ACCOUNTS_RECEIVABLE}' \
          WHERE charged.responsible_person_id IN {person_set} \
            AND charged.procedure_id IS NOT NULL)"
    );
    let standing = EntryState::Standing.as_str();
    let queries = [
        (
            LedgerRowKind::Charge,
            format!(
                "SELECT entry.id, entry.occurred_on, line.id, line.procedure_id, NULL, NULL, NULL, \
                        line.credit_cents \
                 FROM journal_line line \
                 JOIN account ON account.id = line.account_id AND account.role = '{PRODUCTION}' \
                 JOIN journal_entry entry ON entry.id = line.entry_id \
                 WHERE line.credit_cents > 0 AND line.procedure_id IS NOT NULL \
                   AND entry.reverses_id IS NULL AND entry.id IN {charged_entries} \
                 ORDER BY line.id"
            ),
        ),
        (
            LedgerRowKind::Reversal,
            format!(
                "SELECT entry.id, entry.occurred_on, {entry_line}, \
                        (SELECT MIN(procedure_id) FROM journal_line WHERE entry_id = entry.id), \
                        NULL, NULL, NULL, MAX(SUM(line.debit_cents), SUM(line.credit_cents)) \
                 FROM journal_entry entry \
                 JOIN journal_line line ON line.entry_id = entry.id \
                                       AND line.responsible_person_id IN {person_set} \
                 WHERE entry.reverses_id IS NOT NULL \
                 GROUP BY entry.id"
            ),
        ),
        (
            LedgerRowKind::Payment,
            format!(
                "SELECT entry.id, entry.occurred_on, {entry_line}, NULL, receipt.id, NULL, \
                        receipt.method, receipt.amount_cents \
                 FROM receipt \
                 JOIN journal_entry entry ON entry.command_id = receipt.command_id \
                 WHERE receipt.payer_person_id IN {person_set}"
            ),
        ),
        (
            LedgerRowKind::CreditApplied,
            format!(
                "SELECT entry.id, entry.occurred_on, {entry_line}, allocation.procedure_id, \
                        receipt.id, allocation.id, receipt.method, allocation.amount_cents \
                 FROM allocation \
                 JOIN receipt ON receipt.id = allocation.receipt_id \
                             AND receipt.payer_person_id IN {person_set} \
                 JOIN journal_entry entry ON entry.command_id = allocation.command_id \
                 WHERE allocation.reversed_by_command_id IS NULL \
                 ORDER BY allocation.position"
            ),
        ),
        (
            LedgerRowKind::Unapplied,
            format!(
                "SELECT entry.id, entry.occurred_on, {entry_line}, allocation.procedure_id, \
                        receipt.id, allocation.id, receipt.method, allocation.amount_cents \
                 FROM allocation \
                 JOIN receipt ON receipt.id = allocation.receipt_id \
                             AND receipt.payer_person_id IN {person_set} \
                 JOIN journal_entry entry ON entry.command_id = allocation.reversed_by_command_id \
                 ORDER BY allocation.position"
            ),
        ),
        (
            LedgerRowKind::Refund,
            format!(
                "SELECT entry.id, entry.occurred_on, {entry_line}, NULL, refund.receipt_id, NULL, \
                        refund.method, refund.amount_cents \
                 FROM refund \
                 JOIN receipt ON receipt.id = refund.receipt_id \
                             AND receipt.payer_person_id IN {person_set} \
                 JOIN journal_entry entry ON entry.command_id = refund.command_id"
            ),
        ),
        (
            LedgerRowKind::InsurancePayment,
            format!(
                "SELECT entry.id, entry.occurred_on, {entry_line}, allocation.procedure_id, \
                        receipt.id, NULL, receipt.method, allocation.amount_cents \
                 FROM allocation \
                 JOIN receipt ON receipt.id = allocation.receipt_id AND receipt.payer_kind = 'carrier' \
                 JOIN journal_entry entry ON entry.command_id = allocation.command_id \
                 WHERE allocation.procedure_id IN {charged_procedures} \
                 ORDER BY allocation.position"
            ),
        ),
        (
            LedgerRowKind::InsuranceUnposted,
            format!(
                "SELECT entry.id, entry.occurred_on, {entry_line}, allocation.procedure_id, \
                        receipt.id, allocation.id, receipt.method, allocation.amount_cents \
                 FROM allocation \
                 JOIN receipt ON receipt.id = allocation.receipt_id AND receipt.payer_kind = 'carrier' \
                 JOIN journal_entry entry ON entry.command_id = allocation.reversed_by_command_id \
                 WHERE allocation.procedure_id IN {charged_procedures} \
                 ORDER BY allocation.position"
            ),
        ),
        (
            LedgerRowKind::InsuranceRecoupment,
            format!(
                "SELECT entry.id, entry.occurred_on, {entry_line}, recoupment.procedure_id, \
                        NULL, NULL, recoupment.method, recoupment.amount_cents \
                 FROM recoupment \
                 JOIN journal_entry entry ON entry.command_id = recoupment.command_id \
                 WHERE entry.id IN {charged_entries} \
                 ORDER BY recoupment.position"
            ),
        ),
        (
            LedgerRowKind::WriteOff,
            format!(
                "SELECT entry.id, entry.occurred_on, line.id, line.procedure_id, NULL, NULL, NULL, \
                        line.debit_cents \
                 FROM journal_line line \
                 JOIN account ON account.id = line.account_id \
                             AND account.role = '{CONTRACTUAL_WRITE_OFF}' \
                 JOIN journal_entry entry ON entry.id = line.entry_id \
                 WHERE line.debit_cents > 0 AND entry.state = '{standing}' \
                   AND entry.id IN {charged_entries} \
                 ORDER BY line.id"
            ),
        ),
    ];
    let mut raw_rows = Vec::new();
    for (kind, sql) in &queries {
        let mut statement = db.conn().prepare_cached(sql)?;
        let found = statement
            .query_map([&person_ids_json], |row| {
                Ok(RawRow {
                    entry_id: row.get(0)?,
                    occurred_on: row.get::<_, SqlDate>(1)?.0,
                    sort_line: row.get(2)?,
                    procedure_id: row.get(3)?,
                    receipt_id: row.get(4)?,
                    allocation_id: row.get(5)?,
                    late_cancel_fee_id: None,
                    tender: row.get(6)?,
                    amount_cents: row.get(7)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        raw_rows.extend(found.into_iter().map(|raw| (*kind, raw)));
    }
    let fee_queries = [
        (
            LedgerRowKind::LateCancelFee,
            format!(
                "SELECT entry.id, entry.occurred_on, {entry_line}, fee.id, fee.amount_cents \
                 FROM late_cancel_fee fee \
                 JOIN journal_entry entry ON entry.id = fee.journal_entry_id \
                 WHERE fee.journal_entry_id IN {charged_entries}"
            ),
        ),
        (
            LedgerRowKind::FeeWaiver,
            format!(
                "SELECT entry.id, entry.occurred_on, {entry_line}, fee.id, fee.amount_cents \
                 FROM late_cancel_fee fee \
                 JOIN journal_entry entry ON entry.id = fee.waive_journal_entry_id \
                 WHERE fee.waive_journal_entry_id IN {charged_entries}"
            ),
        ),
    ];
    for (kind, sql) in &fee_queries {
        let mut statement = db.conn().prepare_cached(sql)?;
        let found = statement
            .query_map([&person_ids_json], |row| {
                Ok(RawRow {
                    entry_id: row.get(0)?,
                    occurred_on: row.get::<_, SqlDate>(1)?.0,
                    sort_line: row.get(2)?,
                    procedure_id: None,
                    receipt_id: None,
                    allocation_id: None,
                    late_cancel_fee_id: Some(row.get(3)?),
                    tender: None,
                    amount_cents: row.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        raw_rows.extend(found.into_iter().map(|raw| (*kind, raw)));
    }
    if let Some(cutoff) = through {
        raw_rows.retain(|(_, raw)| raw.occurred_on <= cutoff);
    }
    raw_rows.sort_by_key(|(_, raw)| (raw.occurred_on, raw.sort_line));
    let mut cache = LedgerBatchCache::load(db, &person_ids_json, &raw_rows)?;
    let mut charge_entries_seen = HashSet::new();
    raw_rows
        .into_iter()
        .map(|(kind, raw)| {
            let stands_for_entry = match kind {
                LedgerRowKind::Payment => true,
                LedgerRowKind::Charge => charge_entries_seen.insert(raw.entry_id.clone()),
                _ => false,
            };
            ledger_row(db, kind, raw, stands_for_entry, &mut cache)
        })
        .collect()
}

struct LedgerBatchCache {
    entries: BTreeMap<String, (Option<String>, EntryState)>,
    entry_totals: BTreeMap<String, i64>,
    procedures: BTreeMap<String, ProcedureDetail>,
    receipts: BTreeMap<String, StoredReceipt>,
}

impl LedgerBatchCache {
    fn load(
        db: &Db,
        person_ids_json: &str,
        raw_rows: &[(LedgerRowKind, RawRow)],
    ) -> Result<Self, ReceiptError> {
        let entry_ids: Vec<String> = raw_rows
            .iter()
            .map(|(_, raw)| raw.entry_id.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let entries =
            journal::entry_states_and_reversals(db, &entry_ids).map_err(ReceiptError::Journal)?;
        let entry_totals = entry_totals_by_entry(db, person_ids_json, &entry_ids)?;
        Ok(Self {
            entries,
            entry_totals,
            procedures: BTreeMap::new(),
            receipts: BTreeMap::new(),
        })
    }

    fn procedure_detail(
        &mut self,
        db: &Db,
        procedure_id: &str,
    ) -> rusqlite::Result<ProcedureDetail> {
        if let Some(cached) = self.procedures.get(procedure_id) {
            return Ok(cached.clone());
        }
        let loaded = procedure_detail(db, procedure_id)?;
        Ok(self
            .procedures
            .entry(procedure_id.to_string())
            .or_insert(loaded)
            .clone())
    }

    fn stored_receipt(&mut self, db: &Db, receipt_id: &str) -> Result<StoredReceipt, ReceiptError> {
        if let Some(cached) = self.receipts.get(receipt_id) {
            return Ok(cached.clone());
        }
        let loaded = stored_receipt(db, receipt_id)?;
        Ok(self
            .receipts
            .entry(receipt_id.to_string())
            .or_insert(loaded)
            .clone())
    }
}

fn entry_totals_by_entry(
    db: &Db,
    person_ids_json: &str,
    entry_ids: &[String],
) -> rusqlite::Result<BTreeMap<String, i64>> {
    if entry_ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let ids_json = crate::db::to_json(entry_ids)?;
    let rows = db.query_cached_all(
        "SELECT line.entry_id, ABS(COALESCE(SUM(line.debit_cents - line.credit_cents), 0)) \
         FROM journal_line line JOIN account ON account.id = line.account_id \
         WHERE line.responsible_person_id IN (SELECT value FROM json_each(?1)) \
           AND account.role IN (?2, ?3) \
           AND line.entry_id IN (SELECT value FROM json_each(?4)) \
         GROUP BY line.entry_id",
        params![
            person_ids_json,
            ACCOUNTS_RECEIVABLE,
            PATIENT_CREDIT,
            ids_json
        ],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
    )?;
    Ok(rows.into_iter().collect())
}

fn ledger_row(
    db: &Db,
    kind: LedgerRowKind,
    raw: RawRow,
    stands_for_entry: bool,
    cache: &mut LedgerBatchCache,
) -> Result<LedgerRow, ReceiptError> {
    let detail = match &raw.procedure_id {
        Some(procedure_id) => Some(cache.procedure_detail(db, procedure_id)?),
        None => None,
    };
    let receipt = raw
        .receipt_id
        .as_deref()
        .map(|receipt_id| cache.stored_receipt(db, receipt_id))
        .transpose()?;
    let offered = receipt.as_ref().map(StoredReceipt::allowed_actions);
    let offers = |action: ReceiptAction| offered.as_ref().is_some_and(|all| all.contains(&action));
    let refundable_cents = match (kind, &receipt) {
        (LedgerRowKind::Payment, Some(receipt)) if offers(ReceiptAction::Refund) => {
            Some(receipt.available_cents())
        }
        _ => None,
    };
    let (reverses_id, entry_state) = cache
        .entries
        .get(&raw.entry_id)
        .cloned()
        .ok_or(ReceiptError::Journal(JournalError::UnknownEntry))?;
    let mut allowed_actions = Vec::new();
    if stands_for_entry {
        for event in journal::entry_allowed_actions(db, &raw.entry_id, entry_state)
            .map_err(ReceiptError::Journal)?
        {
            match event {
                EntryEvent::Reverse => allowed_actions.push(RowAction::Reverse),
                EntryEvent::Post => {}
            }
        }
    }
    if refundable_cents.is_some() {
        allowed_actions.push(RowAction::Refund);
    }
    if kind == LedgerRowKind::CreditApplied
        && raw.allocation_id.is_some()
        && offers(ReceiptAction::Unapply)
    {
        allowed_actions.push(RowAction::Unapply);
    }
    let mut fee_code: Option<String> = None;
    let mut fee_reason: Option<String> = None;
    if let Some(fee_id) = raw.late_cancel_fee_id.as_deref() {
        let mut statement = db.conn().prepare_cached(
            "SELECT code, note, waived_at, waive_reason FROM late_cancel_fee WHERE id = ?1",
        )?;
        let (code, note, waived_at, waive_reason): (
            String,
            String,
            Option<String>,
            Option<String>,
        ) = statement.query_row([fee_id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?;
        fee_code = Some(code);
        if kind == LedgerRowKind::LateCancelFee {
            fee_reason = Some(note);
            if waived_at.is_none() {
                allowed_actions.push(RowAction::Waive);
            }
        } else if kind == LedgerRowKind::FeeWaiver {
            fee_reason = waive_reason;
        }
    }
    let reason = match (kind, &raw.allocation_id) {
        (LedgerRowKind::LateCancelFee | LedgerRowKind::FeeWaiver, _) => fee_reason,
        (LedgerRowKind::Unapplied | LedgerRowKind::InsuranceUnposted, Some(allocation_id)) => {
            let mut statement = db
                .conn()
                .prepare_cached("SELECT reversal_reason FROM allocation WHERE id = ?1")?;
            statement.query_row([allocation_id], |row| row.get(0))?
        }
        (LedgerRowKind::InsuranceRecoupment, _) => {
            let mut statement = db.conn().prepare_cached(
                "SELECT recoupment.reason FROM recoupment \
                 JOIN journal_entry entry ON entry.command_id = recoupment.command_id \
                 WHERE entry.id = ?1",
            )?;
            statement.query_row([&raw.entry_id], |row| row.get(0))?
        }
        _ => None,
    };
    let entry_total_cents = cache.entry_totals.get(&raw.entry_id).copied().unwrap_or(0);
    Ok(LedgerRow {
        reason,
        entry_state,
        allowed_actions,
        entry_total_cents,
        reverses_id,
        kind,
        occurred_on: raw.occurred_on,
        code: fee_code.or_else(|| detail.as_ref().map(|detail| detail.code.clone())),
        tooth: detail.as_ref().and_then(|detail| detail.tooth.clone()),
        surfaces: detail.as_ref().and_then(|detail| detail.surfaces.clone()),
        provider: detail.map(|detail| detail.provider),
        tender: raw.tender,
        payer: carrier_or_source_payer(db, kind, raw.receipt_id.as_deref(), &raw.entry_id)?,
        amount_cents: raw.amount_cents,
        procedure_id: raw.procedure_id,
        receipt_id: raw.receipt_id,
        allocation_id: raw.allocation_id,
        late_cancel_fee_id: raw.late_cancel_fee_id,
        entry_id: raw.entry_id,
        refundable_cents,
    })
}

fn carrier_or_source_payer(
    db: &Db,
    kind: LedgerRowKind,
    receipt_id: Option<&str>,
    entry_id: &str,
) -> Result<Option<String>, ReceiptError> {
    if kind == LedgerRowKind::InsuranceRecoupment {
        let mut statement = db.conn().prepare_cached(
            "SELECT carrier.name FROM recoupment \
             JOIN journal_entry entry ON entry.command_id = recoupment.command_id \
             JOIN claim ON claim.id = recoupment.claim_id \
             JOIN carrier ON carrier.id = claim.carrier_id \
             WHERE entry.id = ?1",
        )?;
        return statement
            .query_row([entry_id], |row| row.get(0))
            .map_err(Into::into);
    }
    let Some(receipt_id) = receipt_id else {
        return Ok(None);
    };
    match kind {
        LedgerRowKind::Payment => {
            let mut statement = db
                .conn()
                .prepare_cached("SELECT source FROM receipt WHERE id = ?1")?;
            statement
                .query_row([receipt_id], |row| row.get(0))
                .map_err(Into::into)
        }
        LedgerRowKind::InsurancePayment | LedgerRowKind::InsuranceUnposted => {
            let mut statement = db.conn().prepare_cached(
                "SELECT carrier.name FROM receipt \
                 LEFT JOIN carrier ON carrier.id = receipt.payer_carrier_id \
                 WHERE receipt.id = ?1",
            )?;
            statement
                .query_row([receipt_id], |row| row.get(0))
                .map_err(Into::into)
        }
        _ => Ok(None),
    }
}

#[cfg(test)]
mod canonical_person_tests {
    use std::collections::BTreeMap;

    use chrono::{FixedOffset, NaiveDate, TimeZone, Weekday};

    use super::*;
    use crate::charges;
    use crate::clinical::{self, AnatomicalTargetInput, CompletedProcedure};
    use crate::db::{Clock, Db};
    use crate::demo;
    use crate::patient_merge;
    use crate::patients::{self, NewPatient, NewPerson, NewResponsibleParty};

    fn seeded_context() -> (Db, String, String, String, String, String) {
        let now = FixedOffset::west_opt(7 * 3600)
            .unwrap()
            .with_ymd_and_hms(2026, 11, 15, 12, 0, 0)
            .unwrap();
        let db = Db::create_prakari_in_memory(Clock::Fixed(now)).unwrap();
        demo::seed_demo_today(
            &db,
            &[
                Weekday::Mon,
                Weekday::Tue,
                Weekday::Wed,
                Weekday::Thu,
                Weekday::Fri,
            ],
        )
        .unwrap();
        let (practice_id, schedule_id): (String, String) = db
            .conn()
            .query_row(
                "SELECT id, default_fee_schedule_id FROM practice LIMIT 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        let office_id: String = db
            .conn()
            .query_row("SELECT id FROM office LIMIT 1", [], |row| row.get(0))
            .unwrap();
        let provider_id: String = db
            .conn()
            .query_row("SELECT id FROM provider LIMIT 1", [], |row| row.get(0))
            .unwrap();
        let user_id: String = db
            .conn()
            .query_row(
                "SELECT id FROM user \
                 WHERE id <> '00000000000000000000000000' \
                 ORDER BY id LIMIT 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        // Give the test actor full permissions across clinical, patient merge, and money commands.
        let role_id = new_ulid(&db).unwrap();
        db.conn()
            .execute(
                "INSERT INTO role (id, name) VALUES (?1, 'Test Super')",
                params![&role_id],
            )
            .unwrap();
        for perm in Permission::ALL {
            db.conn()
                .execute(
                    "INSERT INTO role_permission (role_id, permission) VALUES (?1, ?2)",
                    params![&role_id, perm.as_str()],
                )
                .unwrap();
        }
        let assign_id = new_ulid(&db).unwrap();
        db.conn()
            .execute(
                "INSERT INTO user_role (id, user_id, role_id, office_id, effective_from) \
                 VALUES (?1, ?2, ?3, NULL, '2020-01-01')",
                params![&assign_id, &user_id, &role_id],
            )
            .unwrap();
        (
            db,
            practice_id,
            office_id,
            provider_id,
            user_id,
            schedule_id,
        )
    }

    fn cmd<'a>(user_id: &'a str, key: &'a str) -> CommandRequest<'a> {
        CommandRequest {
            user_id,
            idempotency_key: key,
            request_hash: key,
        }
    }

    fn add_code(db: &Db, practice_id: &str, schedule_id: &str, id: &str, code: &str, fee: i64) {
        db.conn()
            .execute(
                "INSERT INTO procedurecode (id, practice_id, code) VALUES (?1, ?2, ?3)",
                params![id, practice_id, code],
            )
            .unwrap();
        db.conn()
            .execute(
                "INSERT INTO procedurecode_revision \
                 (procedure_code_id, edition, effective_from, description) \
                 VALUES (?1, 2026, '2026-01-01', ?2)",
                params![id, code],
            )
            .unwrap();
        db.conn()
            .execute(
                "INSERT INTO fee \
                 (fee_schedule_id, procedure_code_id, provider_id, effective_from, amount_cents) \
                 VALUES (?1, ?2, NULL, '2020-01-01', ?3)",
                params![schedule_id, id, fee],
            )
            .unwrap();
    }

    fn make_patient(
        db: &Db,
        practice_id: &str,
        office_id: &str,
        user_id: &str,
        key: &str,
        first_name: &str,
        last_name: &str,
    ) -> (String, String, String) {
        let person_id = patients::create_person(
            db,
            &cmd(user_id, &format!("{key}-person")),
            &NewPerson {
                first_name,
                last_name,
                birth_date: None,
                mobile_phone: None,
                email: None,
            },
        )
        .unwrap();
        let patient_id = patients::create_patient(
            db,
            &cmd(user_id, &format!("{key}-patient")),
            &NewPatient {
                person_id: &person_id,
                practice_id,
                home_office_id: office_id,
            },
        )
        .unwrap();
        patients::set_responsible_party(
            db,
            &cmd(user_id, &format!("{key}-resp")),
            &NewResponsibleParty {
                patient_id: &patient_id,
                person_id: &person_id,
                effective_from: NaiveDate::from_ymd_opt(2020, 1, 1).unwrap(),
            },
        )
        .unwrap();
        let chart_id: String = db
            .conn()
            .query_row(
                "SELECT id FROM chart WHERE patient_id = ?1 AND role = 'office'",
                [&patient_id],
                |row| row.get(0),
            )
            .unwrap();
        (patient_id, person_id, chart_id)
    }

    #[allow(clippy::too_many_arguments)]
    fn charge(
        db: &Db,
        office_id: &str,
        provider_id: &str,
        user_id: &str,
        key: &str,
        chart_id: &str,
        code_id: &str,
    ) -> String {
        let completed = clinical::complete_procedure(
            db,
            &cmd(user_id, &format!("{key}-comp")),
            &CompletedProcedure {
                chart_id,
                procedure_code_id: code_id,
                service_date: NaiveDate::from_ymd_opt(2026, 11, 15).unwrap(),
                provider_id,
                office_id,
                target: AnatomicalTargetInput {
                    numbering_system: None,
                    tooth: None,
                    surfaces: None,
                    region_kind: Some("whole_mouth"),
                    region: None,
                },
                plan_item_id: None,
                material: None,
                alloy: None,
                missing_tooth_override: None,
                appointment_id: None,
            },
        )
        .unwrap();
        charges::post_charge(db, &cmd(user_id, key), &completed.procedure_id).unwrap();
        completed.procedure_id
    }

    #[test]
    fn balance_batch_and_person_queries_match_merged_and_guardian_uneven_cent_semantics() {
        let (db, practice_id, office_id, provider_id, user_id, schedule_id) = seeded_context();
        add_code(&db, &practice_id, &schedule_id, "ut-13743", "T9101", 13_743);
        add_code(&db, &practice_id, &schedule_id, "ut-8826", "T9102", 8_826);
        add_code(&db, &practice_id, &schedule_id, "ut-6189", "T9103", 6_189);
        add_code(&db, &practice_id, &schedule_id, "ut-4377", "T9104", 4_377);

        // 1. Merged pair: source ($137.43 charge, $49.17 paid / $31.11 applied, $5.13 refund)
        //    + target ($88.26 charge, $27.63 paid / $15.19 applied).
        let (src_pat, src_person, src_chart) = make_patient(
            &db,
            &practice_id,
            &office_id,
            &user_id,
            "m-src",
            "Aria",
            "Chen",
        );
        let (tgt_pat, tgt_person, tgt_chart) = make_patient(
            &db,
            &practice_id,
            &office_id,
            &user_id,
            "m-tgt",
            "Aria",
            "Chen",
        );
        let src_proc = charge(
            &db,
            &office_id,
            &provider_id,
            &user_id,
            "m-chg-src",
            &src_chart,
            "ut-13743",
        );
        let src_rcpt = post_receipt(
            &db,
            &cmd(&user_id, "m-rcpt-src"),
            &NewReceipt {
                office_id: &office_id,
                payer_person_id: &src_person,
                method: "cash",
                source: None,
                amount_cents: 4_917,
                allocations: &[NewAllocation {
                    procedure_id: &src_proc,
                    amount_cents: 3_111,
                }],
            },
        )
        .unwrap();
        refund_receipt(
            &db,
            &cmd(&user_id, "m-ref-src"),
            &src_rcpt,
            513,
            Tender::Cash,
            "Uneven refund",
        )
        .unwrap();
        let tgt_proc = charge(
            &db,
            &office_id,
            &provider_id,
            &user_id,
            "m-chg-tgt",
            &tgt_chart,
            "ut-8826",
        );
        post_receipt(
            &db,
            &cmd(&user_id, "m-rcpt-tgt"),
            &NewReceipt {
                office_id: &office_id,
                payer_person_id: &tgt_person,
                method: "card",
                source: None,
                amount_cents: 2_763,
                allocations: &[NewAllocation {
                    procedure_id: &tgt_proc,
                    amount_cents: 1_519,
                }],
            },
        )
        .unwrap();
        patient_merge::merge_patients(
            &db,
            &cmd(&user_id, "m-merge"),
            &src_pat,
            &tgt_pat,
            "Duplicate chart",
        )
        .unwrap();

        // 2. Standalone non-patient guardian paying for two children.
        let guardian_person = patients::create_person(
            &db,
            &cmd(&user_id, "g-person"),
            &NewPerson {
                first_name: "Nora",
                last_name: "Quinn",
                birth_date: None,
                mobile_phone: None,
                email: None,
            },
        )
        .unwrap();
        let (child_a, _, chart_a) = make_patient(
            &db,
            &practice_id,
            &office_id,
            &user_id,
            "g-ca",
            "Eli",
            "Quinn",
        );
        let (child_b, _, chart_b) = make_patient(
            &db,
            &practice_id,
            &office_id,
            &user_id,
            "g-cb",
            "Mae",
            "Quinn",
        );
        for (k, pat) in [("g-ra", &child_a), ("g-rb", &child_b)] {
            patients::set_responsible_party(
                &db,
                &cmd(&user_id, k),
                &NewResponsibleParty {
                    patient_id: pat,
                    person_id: &guardian_person,
                    effective_from: NaiveDate::from_ymd_opt(2020, 1, 2).unwrap(),
                },
            )
            .unwrap();
        }
        let proc_a = charge(
            &db,
            &office_id,
            &provider_id,
            &user_id,
            "g-chg-a",
            &chart_a,
            "ut-13743",
        );
        let proc_b = charge(
            &db,
            &office_id,
            &provider_id,
            &user_id,
            "g-chg-b",
            &chart_b,
            "ut-8826",
        );
        post_receipt(
            &db,
            &cmd(&user_id, "g-rcpt-a"),
            &NewReceipt {
                office_id: &office_id,
                payer_person_id: &guardian_person,
                method: "cash",
                source: None,
                amount_cents: 4_917,
                allocations: &[NewAllocation {
                    procedure_id: &proc_a,
                    amount_cents: 3_111,
                }],
            },
        )
        .unwrap();
        post_receipt(
            &db,
            &cmd(&user_id, "g-rcpt-b"),
            &NewReceipt {
                office_id: &office_id,
                payer_person_id: &guardian_person,
                method: "check",
                source: None,
                amount_cents: 2_235,
                allocations: &[NewAllocation {
                    procedure_id: &proc_b,
                    amount_cents: 2_235,
                }],
            },
        )
        .unwrap();

        // 3. Merged patient-guardian paying for a dependent.
        let (g_src_pat, g_src_person, _) = make_patient(
            &db,
            &practice_id,
            &office_id,
            &user_id,
            "mg-src",
            "Omar",
            "Diaz",
        );
        let (g_tgt_pat, g_tgt_person, g_tgt_chart) = make_patient(
            &db,
            &practice_id,
            &office_id,
            &user_id,
            "mg-tgt",
            "Omar",
            "Diaz",
        );
        let (dep_pat, _, dep_chart) = make_patient(
            &db,
            &practice_id,
            &office_id,
            &user_id,
            "mg-dep",
            "Luz",
            "Diaz",
        );
        patients::set_responsible_party(
            &db,
            &cmd(&user_id, "mg-resp-dep"),
            &NewResponsibleParty {
                patient_id: &dep_pat,
                person_id: &g_src_person,
                effective_from: NaiveDate::from_ymd_opt(2020, 1, 2).unwrap(),
            },
        )
        .unwrap();
        let dep_proc = charge(
            &db,
            &office_id,
            &provider_id,
            &user_id,
            "mg-chg-dep",
            &dep_chart,
            "ut-6189",
        );
        post_receipt(
            &db,
            &cmd(&user_id, "mg-rcpt-src"),
            &NewReceipt {
                office_id: &office_id,
                payer_person_id: &g_src_person,
                method: "cash",
                source: None,
                amount_cents: 1_947,
                allocations: &[NewAllocation {
                    procedure_id: &dep_proc,
                    amount_cents: 1_123,
                }],
            },
        )
        .unwrap();
        charge(
            &db,
            &office_id,
            &provider_id,
            &user_id,
            "mg-chg-tgt",
            &g_tgt_chart,
            "ut-4377",
        );
        patient_merge::merge_patients(
            &db,
            &cmd(&user_id, "mg-merge"),
            &g_src_pat,
            &g_tgt_pat,
            "Duplicate guardian",
        )
        .unwrap();

        // 4. Standalone zero-balance patient.
        let (zero_pat, _, _) = make_patient(
            &db,
            &practice_id,
            &office_id,
            &user_id,
            "zero-p",
            "Zoe",
            "Zero",
        );

        // Multi-patient batch balance_cents_by_patient across every case + unknown patient id.
        let batch = balance_cents_by_patient(
            &db,
            &[
                src_pat.clone(),
                tgt_pat.clone(),
                child_a.clone(),
                child_b.clone(),
                g_src_pat.clone(),
                g_tgt_pat.clone(),
                dep_pat.clone(),
                zero_pat.clone(),
                "nonexistent-patient-id".to_string(),
            ],
        )
        .unwrap();
        let expected: BTreeMap<String, i64> = [
            (src_pat.clone(), 0),
            (tgt_pat.clone(), 17_939),
            (child_a.clone(), 17_223),
            (child_b.clone(), 17_223),
            (g_src_pat.clone(), 0),
            (g_tgt_pat.clone(), 9_443),
            (dep_pat.clone(), 9_443),
            (zero_pat.clone(), 0),
        ]
        .into_iter()
        .collect();
        assert_eq!(batch, expected);

        // Direct single-person money queries must match exact canonical_person_expr semantics:
        // merged-away source persons return 0 / empty when queried directly.
        let since = NaiveDate::from_ymd_opt(2026, 11, 1).unwrap();
        assert_eq!(patient_money(&db, &src_pat).unwrap().balance_cents, 0);
        assert_eq!(patient_credit_for_patient(&db, &src_pat).unwrap(), 0);
        assert_eq!(
            paid_by_person_since_cents(&db, &src_person, since).unwrap(),
            0
        );
        assert!(
            receivable_by_procedure(&db, &src_person)
                .unwrap()
                .is_empty()
        );
        assert!(
            raw_open_receivables(&db, Some(&src_person), None)
                .unwrap()
                .is_empty()
        );
        assert!(
            ledger_rows_through(&db, &src_person, None)
                .unwrap()
                .is_empty()
        );

        // Merged target aggregates source + target.
        assert_eq!(patient_money(&db, &tgt_pat).unwrap().balance_cents, 17_939);
        assert_eq!(patient_credit_for_patient(&db, &tgt_pat).unwrap(), 2_537);
        assert_eq!(
            paid_by_person_since_cents(&db, &tgt_person, since).unwrap(),
            (4_917 - 513) + 2_763
        );
        assert_eq!(
            receivable_by_procedure(&db, &tgt_person)
                .unwrap()
                .iter()
                .map(|(_, cents)| cents)
                .sum::<i64>(),
            17_939
        );
        assert_eq!(
            raw_open_receivables(&db, Some(&tgt_person), None)
                .unwrap()
                .len(),
            2
        );
        assert_eq!(
            ledger_rows_through(&db, &tgt_person, None).unwrap().len(),
            7
        );

        // Standalone guardian + merged patient-guardian paid_by_person_since_cents & credits.
        assert_eq!(
            paid_by_person_since_cents(&db, &guardian_person, since).unwrap(),
            4_917 + 2_235
        );
        assert_eq!(patient_credit_for_patient(&db, &child_a).unwrap(), 1_806);
        assert_eq!(patient_credit_for_patient(&db, &child_b).unwrap(), 1_806);
        assert_eq!(
            paid_by_person_since_cents(&db, &g_src_person, since).unwrap(),
            0
        );
        assert_eq!(
            paid_by_person_since_cents(&db, &g_tgt_person, since).unwrap(),
            1_947
        );
        assert_eq!(patient_credit_for_patient(&db, &dep_pat).unwrap(), 824);
        assert_eq!(patient_credit_for_patient(&db, &g_tgt_pat).unwrap(), 824);
    }
}
