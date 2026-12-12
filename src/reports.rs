use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use rusqlite::params;

use crate::commands::{self, CommandError, CommandRequest, ReadTarget, Reader};
use crate::dates::SqlDate;
use crate::db::Db;
use crate::ids::new_ulid;
use crate::journal::{self, JournalError, NewEntry, NewLine};
use crate::local_time;
use crate::permissions::{Access, Permission};
use crate::receipts::{self, ReceiptError};

pub(crate) mod accounting_summary;
pub(crate) mod aged_unbilled;
mod ar_aging;
mod availability_window;
mod case_acceptance;
pub mod catalog;
mod clinical_quality;
mod close_exceptions;
mod close_history;
mod common;
mod contracted_fees;
mod credit_balances;
mod denials;
mod emergency_visits;
mod exports;
mod financial_attribution;
mod hygiene;
mod inquiry_conversion;
mod lab_cases;
pub mod model;
mod month_close;
mod new_patients;
mod no_shows;
mod outstanding_claims;
mod overdue_tasks;
mod patient_audit;
mod patient_retention;
mod payer_variance;
mod payment_plans;
mod perio_stage_changes;
mod predeterminations;
mod prescriptions;
pub(crate) mod production;
mod production_collections;
mod provider_collections;
mod provider_productivity;
pub(crate) mod reactivation;
mod recall_completion;
mod recall_effectiveness;
mod recall_outreach;
mod referrals;
mod schedule_calls;
mod schedule_utilization;
mod statements;
pub(crate) mod unapplied_payments;
pub(crate) mod unconfirmed;
mod unscheduled_treatment;
mod write_offs;

const POST_DEPOSIT: &str = "post_deposit";
const PRODUCTION_REPORT: &str = "production";
const COLLECTIONS_REPORT: &str = "collections";
const DEPOSITS_REPORT: &str = "deposits";
const RECEIVABLE_REPORT: &str = "accounts_receivable_by_responsible";
const PRACTICE_TABLE: &str = "practice";
const POST_RECEIPT: &str = "post_receipt";
const APPLY_PATIENT_CREDIT: &str = "apply_patient_credit";
const POST_INSURANCE_RECEIPT: &str = "post_insurance_receipt";
const POST_RECOUPMENT: &str = "post_recoupment";
const UNPOST_CARRIER_PAYMENT: &str = "unpost_carrier_payment";
const APPLY_CARRIER_PAYMENT: &str = "apply_carrier_payment";
const ACCOUNTS_RECEIVABLE: &str = "accounts_receivable";
const PRODUCTION: &str = "production";
const CONTRACTUAL_WRITE_OFF: &str = "contractual_write_off";
const DISCOUNT: &str = "discount";
const BANK: &str = "bank";
const UNDEPOSITED_FUNDS: &str = "undeposited_funds";
const RECEIPT_OPERATIONS: [&str; 6] = [
    POST_RECEIPT,
    APPLY_PATIENT_CREDIT,
    POST_INSURANCE_RECEIPT,
    POST_RECOUPMENT,
    UNPOST_CARRIER_PAYMENT,
    APPLY_CARRIER_PAYMENT,
];
const DEPOSIT_OPERATIONS: [&str; 1] = [POST_DEPOSIT];
const ANY_OPERATION: [&str; 0] = [];
const NET_CREDIT: &str = "line.credit_cents - line.debit_cents";
const NET_DEBIT: &str = "line.debit_cents - line.credit_cents";
const DEBIT: &str = "line.debit_cents";
const ANY_LINE: &str = "1 = 1";
const DEBIT_LINE: &str = "line.debit_cents > 0";
const ON_OFFICE_CHART_WITH_PERSON: &str = "line.responsible_person_id IS NOT NULL \
     AND line.chart_id IN (SELECT id FROM chart WHERE role = 'office')";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReportScope<'a> {
    pub practice_id: &'a str,
    pub as_of: NaiveDate,
    pub office_id: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReportTotal {
    pub total_cents: i64,
    pub line_ids: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResponsibleReceivable {
    pub responsible_person_id: String,
    pub receivable: ReportTotal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DepositKind {
    Bank,
    Card,
}

impl DepositKind {
    pub fn as_str(self) -> &'static str {
        match self {
            DepositKind::Bank => "bank",
            DepositKind::Card => "card",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewDeposit<'a> {
    pub office_id: &'a str,
    pub kind: DepositKind,
    pub amount_cents: i64,
    pub reason: Option<&'a str>,
}

#[derive(Debug)]
pub enum DepositError {
    AmountNotPositive,
    ExceedsUndeposited {
        undeposited_cents: i64,
        deposit_cents: i64,
    },
    ReasonRequired {
        undeposited_cents: i64,
        deposit_cents: i64,
    },
    Receipt(ReceiptError),
    Journal(JournalError),
    Database(rusqlite::Error),
}

impl From<ReceiptError> for DepositError {
    fn from(failure: ReceiptError) -> Self {
        DepositError::Receipt(failure)
    }
}

impl From<JournalError> for DepositError {
    fn from(failure: JournalError) -> Self {
        DepositError::Journal(failure)
    }
}

crate::commands::command_error_impl!(DepositError => Deposit, into: [Receipt, Journal]);

struct LineSelection {
    account_role: &'static str,
    operations: &'static [&'static str],
    amount_sql: &'static str,
    line_filter: &'static str,
    historical_kinds: &'static [&'static str],
    historical_amount_sql: &'static str,
}

struct SelectedLine {
    id: i64,
    office_id: String,
    amount_cents: i64,
    responsible_person_id: Option<String>,
    occurred_on: NaiveDate,
    procedure_id: Option<String>,
    provider_id: Option<String>,
    claim_id: Option<String>,
}

impl ReportTotal {
    fn of(lines: &[&SelectedLine]) -> Self {
        ReportTotal {
            total_cents: lines.iter().map(|line| line.amount_cents).sum(),
            line_ids: lines.iter().map(|line| line.id).collect(),
        }
    }
}

const PRODUCTION_LINES: LineSelection = LineSelection {
    account_role: PRODUCTION,
    operations: &ANY_OPERATION,
    amount_sql: NET_CREDIT,
    line_filter: ANY_LINE,
    historical_kinds: &["charge"],
    historical_amount_sql: NET_DEBIT,
};
const COLLECTED_LINES: LineSelection = LineSelection {
    account_role: ACCOUNTS_RECEIVABLE,
    operations: &RECEIPT_OPERATIONS,
    amount_sql: NET_CREDIT,
    line_filter: ANY_LINE,
    historical_kinds: &[
        "patient_payment",
        "insurance_payment",
        "patient_refund",
        "insurance_recoupment",
    ],
    historical_amount_sql: NET_CREDIT,
};
const DEPOSITED_LINES: LineSelection = LineSelection {
    account_role: BANK,
    operations: &DEPOSIT_OPERATIONS,
    amount_sql: DEBIT,
    line_filter: DEBIT_LINE,
    historical_kinds: &[],
    historical_amount_sql: NET_CREDIT,
};
const WRITE_OFF_LINES: LineSelection = LineSelection {
    account_role: CONTRACTUAL_WRITE_OFF,
    operations: &ANY_OPERATION,
    amount_sql: NET_DEBIT,
    line_filter: ANY_LINE,
    historical_kinds: &["contractual_write_off"],
    historical_amount_sql: NET_CREDIT,
};
const DISCOUNT_LINES: LineSelection = LineSelection {
    account_role: DISCOUNT,
    operations: &ANY_OPERATION,
    amount_sql: NET_DEBIT,
    line_filter: ANY_LINE,
    historical_kinds: &["adjustment"],
    historical_amount_sql: NET_CREDIT,
};
const RECEIVABLE_LINES: LineSelection = LineSelection {
    account_role: ACCOUNTS_RECEIVABLE,
    operations: &ANY_OPERATION,
    amount_sql: NET_DEBIT,
    line_filter: ON_OFFICE_CHART_WITH_PERSON,
    historical_kinds: &[],
    historical_amount_sql: NET_DEBIT,
};

fn report<T>(
    db: &Db,
    reader: &Reader,
    operation: &str,
    permission: Permission,
    scope: &ReportScope,
    selection: &LineSelection,
    summarize: impl FnOnce(&[SelectedLine]) -> T,
) -> Result<T, CommandError> {
    commands::read_at_held_offices(
        db,
        reader,
        operation,
        Access {
            permission,
            office_id: scope.office_id,
        },
        ReadTarget::Scope {
            table: PRACTICE_TABLE,
            id: scope.practice_id,
        },
        |db, held| {
            let lines = lines_at(selected_lines(db, scope, None, selection)?, held);
            Ok::<_, rusqlite::Error>(summarize(&lines))
        },
    )
}

fn lines_at(lines: Vec<SelectedLine>, held: &BTreeSet<String>) -> Vec<SelectedLine> {
    lines
        .into_iter()
        .filter(|line| held.contains(&line.office_id))
        .collect()
}

fn total(lines: &[SelectedLine]) -> ReportTotal {
    ReportTotal::of(&lines.iter().collect::<Vec<_>>())
}

pub fn production(
    db: &Db,
    reader: &Reader,
    scope: &ReportScope,
) -> Result<ReportTotal, CommandError> {
    report(
        db,
        reader,
        PRODUCTION_REPORT,
        Permission::ReportProduction,
        scope,
        &PRODUCTION_LINES,
        total,
    )
}

pub fn collections(
    db: &Db,
    reader: &Reader,
    scope: &ReportScope,
) -> Result<ReportTotal, CommandError> {
    report(
        db,
        reader,
        COLLECTIONS_REPORT,
        Permission::ReportFinancial,
        scope,
        &COLLECTED_LINES,
        total,
    )
}

pub fn deposits(
    db: &Db,
    reader: &Reader,
    scope: &ReportScope,
) -> Result<ReportTotal, CommandError> {
    report(
        db,
        reader,
        DEPOSITS_REPORT,
        Permission::ReportFinancial,
        scope,
        &DEPOSITED_LINES,
        total,
    )
}

pub fn accounts_receivable_by_responsible(
    db: &Db,
    reader: &Reader,
    scope: &ReportScope,
) -> Result<Vec<ResponsibleReceivable>, CommandError> {
    commands::read_at_held_offices(
        db,
        reader,
        RECEIVABLE_REPORT,
        Access {
            permission: Permission::ReportFinancial,
            office_id: scope.office_id,
        },
        ReadTarget::Scope {
            table: PRACTICE_TABLE,
            id: scope.practice_id,
        },
        |db, held| receivable_by_responsible(db, scope, Some(held)),
    )
}

pub fn accounts_receivable_by_responsible_unaudited(
    db: &Db,
    scope: &ReportScope,
) -> rusqlite::Result<Vec<ResponsibleReceivable>> {
    receivable_by_responsible(db, scope, None)
}

fn receivable_by_responsible(
    db: &Db,
    scope: &ReportScope,
    held: Option<&BTreeSet<String>>,
) -> rusqlite::Result<Vec<ResponsibleReceivable>> {
    let lines = selected_lines(db, scope, None, &RECEIVABLE_LINES)?;
    let lines = match held {
        Some(held) => lines_at(lines, held),
        None => lines,
    };
    Ok(by_responsible(&lines))
}

fn by_responsible(lines: &[SelectedLine]) -> Vec<ResponsibleReceivable> {
    let mut by_person: BTreeMap<&str, Vec<&SelectedLine>> = BTreeMap::new();
    for line in lines {
        if let Some(person_id) = line.responsible_person_id.as_deref() {
            by_person.entry(person_id).or_default().push(line);
        }
    }
    by_person
        .into_iter()
        .map(|(person_id, lines)| ResponsibleReceivable {
            responsible_person_id: person_id.to_string(),
            receivable: ReportTotal::of(&lines),
        })
        .collect()
}

/// Selects journal lines matching `selection`, attributing office and provider
/// from the originating `procedure` first and falling back to `journal_line`.
fn selected_lines(
    db: &Db,
    scope: &ReportScope,
    from: Option<NaiveDate>,
    selection: &LineSelection,
) -> rusqlite::Result<Vec<SelectedLine>> {
    let operations_json = if selection.operations.is_empty() {
        None
    } else {
        Some(crate::db::to_json(selection.operations)?)
    };
    let as_of = SqlDate(scope.as_of);
    let from = from.map(SqlDate);
    let map_row = |row: &rusqlite::Row<'_>| {
        Ok(SelectedLine {
            id: row.get(0)?,
            office_id: row.get(1)?,
            amount_cents: row.get(2)?,
            responsible_person_id: row.get(3)?,
            occurred_on: row.get::<_, SqlDate>(4)?.0,
            procedure_id: row.get(5)?,
            provider_id: row.get(6)?,
            claim_id: row.get(7)?,
        })
    };
    if selection.historical_kinds.is_empty() {
        let sql = format!(
            "SELECT line.id, COALESCE(proc.office_id, line.office_id), {amount}, \
                    line.responsible_person_id, entry.occurred_on, line.procedure_id, \
                    COALESCE(proc.provider_id, line.provider_id), \
                    line.claim_id \
             FROM journal_line line \
             JOIN journal_entry entry ON entry.id = line.entry_id \
             JOIN command ON command.id = entry.command_id \
             JOIN account ON account.id = line.account_id \
             LEFT JOIN procedure proc ON proc.id = line.procedure_id \
             WHERE entry.practice_id = ?1 AND entry.occurred_on <= ?2 \
               AND (?3 IS NULL OR entry.occurred_on >= ?3) \
               AND account.practice_id = entry.practice_id AND account.role = ?4 \
               AND (?5 IS NULL OR COALESCE(proc.office_id, line.office_id) = ?5) \
               AND {line_filter} \
               AND (?6 IS NULL OR command.operation IN (SELECT value FROM json_each(?6))) \
             ORDER BY line.id",
            amount = selection.amount_sql,
            line_filter = selection.line_filter,
        );
        return db.query_cached_all(
            &sql,
            params![
                scope.practice_id,
                as_of,
                from,
                selection.account_role,
                scope.office_id,
                operations_json,
            ],
            map_row,
        );
    }
    let historical_kinds_json = crate::db::to_json(selection.historical_kinds)?;
    let sql = format!(
        "SELECT line.id, COALESCE(proc.office_id, line.office_id), {amount}, \
                line.responsible_person_id, entry.occurred_on, line.procedure_id, \
                COALESCE(proc.provider_id, line.provider_id), \
                line.claim_id \
         FROM journal_line line \
         JOIN journal_entry entry ON entry.id = line.entry_id \
         JOIN command ON command.id = entry.command_id \
         JOIN account ON account.id = line.account_id \
         LEFT JOIN procedure proc ON proc.id = line.procedure_id \
         WHERE entry.practice_id = ?1 AND entry.occurred_on <= ?2 \
           AND (?3 IS NULL OR entry.occurred_on >= ?3) \
           AND account.practice_id = entry.practice_id AND account.role = ?4 \
           AND (?5 IS NULL OR COALESCE(proc.office_id, line.office_id) = ?5) \
           AND {line_filter} \
           AND (?6 IS NULL OR command.operation IN (SELECT value FROM json_each(?6))) \
         UNION ALL \
         SELECT line.id, COALESCE(proc.office_id, line.office_id), {historical_amount}, \
                line.responsible_person_id, entry.occurred_on, line.procedure_id, \
                COALESCE(proc.provider_id, line.provider_id), \
                line.claim_id \
         FROM journal_entry entry \
         JOIN journal_line line ON line.entry_id = entry.id \
         JOIN account ON account.id = line.account_id \
         LEFT JOIN procedure proc ON proc.id = line.procedure_id \
         WHERE entry.practice_id = ?1 AND entry.occurred_on <= ?2 \
           AND (?3 IS NULL OR entry.occurred_on >= ?3) \
           AND entry.historical_kind IN (SELECT value FROM json_each(?7)) \
           AND account.practice_id = entry.practice_id AND account.role = 'accounts_receivable' \
           AND (?5 IS NULL OR COALESCE(proc.office_id, line.office_id) = ?5) \
         ORDER BY 1",
        amount = selection.amount_sql,
        line_filter = selection.line_filter,
        historical_amount = selection.historical_amount_sql,
    );
    db.query_cached_all(
        &sql,
        params![
            scope.practice_id,
            as_of,
            from,
            selection.account_role,
            scope.office_id,
            operations_json,
            historical_kinds_json,
        ],
        map_row,
    )
}

pub fn post_deposit(
    db: &Db,
    request: &CommandRequest,
    deposit: &NewDeposit,
) -> Result<String, CommandError> {
    let access = Access {
        permission: Permission::MoneyDeposit,
        office_id: Some(deposit.office_id),
    };
    commands::run_refusable(db, POST_DEPOSIT, request, access, None, |db, command_id| {
        deposit_funds(db, deposit, command_id)
    })
}

fn deposit_funds(db: &Db, deposit: &NewDeposit, command_id: &str) -> Result<String, DepositError> {
    if deposit.amount_cents <= 0 {
        return Err(DepositError::AmountNotPositive);
    }
    let practice_id = receipts::office_practice(db, deposit.office_id)?;
    let occurred_on = local_time::local_today(db, deposit.office_id).map_err(ReceiptError::Zone)?;
    let bank = receipts::account_id(db, &practice_id, BANK)?;
    let undeposited = receipts::account_id(db, &practice_id, UNDEPOSITED_FUNDS)?;
    let undeposited_cents = undeposited_cents(db, &undeposited, deposit.office_id, deposit.kind)?;
    if deposit.amount_cents > undeposited_cents {
        return Err(DepositError::ExceedsUndeposited {
            undeposited_cents,
            deposit_cents: deposit.amount_cents,
        });
    }
    let reason = deposit
        .reason
        .map(str::trim)
        .filter(|reason| !reason.is_empty());
    if deposit.amount_cents != undeposited_cents && reason.is_none() {
        return Err(DepositError::ReasonRequired {
            undeposited_cents,
            deposit_cents: deposit.amount_cents,
        });
    }
    let entry_id = journal::post_entry(
        db,
        &NewEntry {
            practice_id: &practice_id,
            occurred_on,
            command_id,
            lines: &[
                NewLine::debit(&bank, deposit.office_id, deposit.amount_cents),
                NewLine::credit(&undeposited, deposit.office_id, deposit.amount_cents),
            ],
        },
    )?;
    db.conn().execute(
        "INSERT INTO deposit \
         (id, office_id, kind, amount_cents, undeposited_cents, reason, entry_id, command_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            new_ulid(db)?,
            deposit.office_id,
            deposit.kind.as_str(),
            deposit.amount_cents,
            undeposited_cents,
            reason,
            entry_id,
            command_id
        ],
    )?;
    Ok(entry_id)
}

pub(crate) const CARD_ENTRIES: &str = "SELECT card_entry.id FROM journal_entry card_entry \
     WHERE card_entry.command_id IN (SELECT command_id FROM receipt WHERE method = 'card') \
        OR card_entry.command_id IN (SELECT command_id FROM deposit WHERE kind = 'card')";

pub(crate) fn undeposited_cents(
    db: &Db,
    account_id: &str,
    office_id: &str,
    kind: DepositKind,
) -> rusqlite::Result<i64> {
    let card_cents: i64 = db.conn().query_row(
        &format!(
            "SELECT COALESCE(SUM(line.debit_cents - line.credit_cents), 0) \
             FROM journal_line line \
             JOIN journal_entry entry ON entry.id = line.entry_id \
             WHERE line.account_id = ?1 AND line.office_id = ?2 \
               AND (entry.id IN ({CARD_ENTRIES}) OR entry.reverses_id IN ({CARD_ENTRIES}))"
        ),
        [account_id, office_id],
        |row| row.get(0),
    )?;
    match kind {
        DepositKind::Card => Ok(card_cents),
        DepositKind::Bank => {
            let all_cents: i64 = db.conn().query_row(
                "SELECT COALESCE(SUM(debit_cents) - SUM(credit_cents), 0) FROM journal_line \
                 WHERE account_id = ?1 AND office_id = ?2",
                [account_id, office_id],
                |row| row.get(0),
            )?;
            Ok(all_cents - card_cents)
        }
    }
}
