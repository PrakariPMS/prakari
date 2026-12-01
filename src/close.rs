use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};

use crate::commands::{self, Command, CommandError, CommandRequest};
use crate::dates::{SqlDate, SqlInstant};
use crate::db::Db;
use crate::ids::new_ulid;
use crate::journal::{self, EntryState, JournalError};
use crate::local_time::{self, ZoneError};
use crate::permissions::{Access, Permission};
use crate::receipts::{self, ReceiptError};
use crate::reports::aged_unbilled::unbilled_through;
use crate::reports::unapplied_payments::unapplied_through;
use crate::reports::{self, DepositKind};

const CLOSE_PERIOD: &str = "close_period";
const REOPEN_PERIOD: &str = "reopen_period";
const UNDEPOSITED_FUNDS: &str = "undeposited_funds";
const MINIMUM_REASON_CHARACTERS: usize = 10;
const DEPOSIT_KINDS: [DepositKind; 2] = [DepositKind::Bank, DepositKind::Card];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ItemKind {
    DepositDifference,
    UnappliedPayerMoney,
    UnbilledProcedure,
}

impl ItemKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ItemKind::DepositDifference => "deposit_difference",
            ItemKind::UnappliedPayerMoney => "unapplied_payer_money",
            ItemKind::UnbilledProcedure => "unbilled_procedure",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Item {
    pub kind: ItemKind,
    pub office_id: String,
    pub deposit_kind: Option<DepositKind>,
    pub receipt_id: Option<String>,
    pub procedure_id: Option<String>,
    pub cents: i64,
}

#[derive(Debug)]
pub enum CloseError {
    Blocked(Vec<Item>),
    ReasonTooShort,
    NotClosed,
    ReopenNotEarlier { closed_through: NaiveDate },
    Journal(JournalError),
    Receipt(ReceiptError),
    Zone(ZoneError),
    Database(rusqlite::Error),
}

impl From<JournalError> for CloseError {
    fn from(failure: JournalError) -> Self {
        CloseError::Journal(failure)
    }
}

impl From<ReceiptError> for CloseError {
    fn from(failure: ReceiptError) -> Self {
        CloseError::Receipt(failure)
    }
}

impl From<ZoneError> for CloseError {
    fn from(failure: ZoneError) -> Self {
        CloseError::Zone(failure)
    }
}

impl From<rusqlite::Error> for CloseError {
    fn from(failure: rusqlite::Error) -> Self {
        CloseError::Database(failure)
    }
}

impl From<CloseError> for CommandError {
    fn from(failure: CloseError) -> Self {
        match failure {
            CloseError::Journal(failure) => failure.into(),
            CloseError::Receipt(failure) => failure.into(),
            CloseError::Zone(failure) => failure.into(),
            CloseError::Database(failure) => CommandError::Database(failure),
            other => CommandError::Close(other),
        }
    }
}

pub fn blockers(db: &Db, through: NaiveDate) -> Result<Vec<Item>, CloseError> {
    let mut items = Vec::new();
    for unapplied in unapplied_through(db, through)? {
        items.push(Item {
            kind: ItemKind::UnappliedPayerMoney,
            office_id: unapplied.office_id,
            deposit_kind: None,
            receipt_id: Some(unapplied.receipt_id),
            procedure_id: None,
            cents: unapplied.cents,
        });
    }
    for unbilled in unbilled_through(db, through)? {
        items.push(Item {
            kind: ItemKind::UnbilledProcedure,
            office_id: unbilled.office_id,
            deposit_kind: None,
            receipt_id: None,
            procedure_id: Some(unbilled.procedure_id),
            cents: unbilled.fee_cents,
        });
    }
    items.extend(deposit_differences(db, through)?);
    items.sort();
    Ok(items)
}

fn deposit_differences(db: &Db, through: NaiveDate) -> Result<Vec<Item>, CloseError> {
    let practice_id = local_time::the_practice_id(db)?;
    let undeposited = receipts::account_id(db, &practice_id, UNDEPOSITED_FUNDS)?;
    let mut items = Vec::new();
    for office_id in journal::every_office(db)? {
        for kind in DEPOSIT_KINDS {
            let balance = reports::undeposited_cents(db, &undeposited, &office_id, kind)?;
            let after = received_after(db, &undeposited, &office_id, kind, through)?;
            let residual = outstanding_through(balance, after);
            if residual != 0 && !explained_by_latest_deposit(db, &office_id, kind, residual)? {
                items.push(Item {
                    kind: ItemKind::DepositDifference,
                    office_id: office_id.clone(),
                    deposit_kind: Some(kind),
                    receipt_id: None,
                    procedure_id: None,
                    cents: residual,
                });
            }
        }
    }
    Ok(items)
}

fn outstanding_through(balance_cents: i64, received_after_cents: i64) -> i64 {
    if balance_cents < 0 {
        return balance_cents;
    }
    (balance_cents - received_after_cents).max(0)
}

fn received_after(
    db: &Db,
    undeposited_id: &str,
    office_id: &str,
    kind: DepositKind,
    through: NaiveDate,
) -> rusqlite::Result<i64> {
    let card_entries = reports::CARD_ENTRIES;
    let card = format!(
        "(entry.id IN ({card_entries}) OR COALESCE(entry.reverses_id, '') IN ({card_entries}))"
    );
    let own_kind = match kind {
        DepositKind::Card => card,
        DepositKind::Bank => format!("NOT {card}"),
    };
    db.conn().query_row(
        &format!(
            "SELECT COALESCE(SUM(line.debit_cents - line.credit_cents), 0) \
             FROM journal_line line \
             JOIN journal_entry entry ON entry.id = line.entry_id \
             LEFT JOIN journal_entry original ON original.id = entry.reverses_id \
             WHERE line.account_id = ?1 AND line.office_id = ?2 \
               AND COALESCE(original.occurred_on, entry.occurred_on) > ?3 \
               AND entry.command_id NOT IN (SELECT command_id FROM deposit) \
               AND COALESCE(original.command_id, '') NOT IN (SELECT command_id FROM deposit) \
               AND {own_kind}"
        ),
        params![undeposited_id, office_id, SqlDate(through)],
        |row| row.get(0),
    )
}

fn explained_by_latest_deposit(
    db: &Db,
    office_id: &str,
    kind: DepositKind,
    residual_cents: i64,
) -> rusqlite::Result<bool> {
    let explained: Option<bool> = db
        .conn()
        .query_row(
            "SELECT deposit.reason IS NOT NULL \
                    AND deposit.undeposited_cents - deposit.amount_cents = ?3 \
             FROM deposit \
             JOIN journal_entry entry ON entry.id = deposit.entry_id \
             WHERE deposit.office_id = ?1 AND deposit.kind = ?2 AND entry.state = ?4 \
             ORDER BY (SELECT MIN(id) FROM journal_line WHERE entry_id = deposit.entry_id) DESC \
             LIMIT 1",
            params![
                office_id,
                kind.as_str(),
                residual_cents,
                EntryState::Standing.as_str()
            ],
            |row| row.get(0),
        )
        .optional()?;
    Ok(explained.unwrap_or(false))
}

pub fn close_the_books(
    db: &Db,
    request: &CommandRequest,
    through: NaiveDate,
    override_reason: Option<&str>,
) -> Result<String, CommandError> {
    let access = Access {
        permission: Permission::MoneyClosePeriod,
        office_id: None,
    };
    commands::run_refusable(db, CLOSE_PERIOD, request, access, None, |db, command| {
        close_with_items(db, through, override_reason, command)
    })
}

fn close_with_items(
    db: &Db,
    through: NaiveDate,
    override_reason: Option<&str>,
    command: &Command,
) -> Result<String, CloseError> {
    let practice_id = local_time::the_practice_id(db)?;
    let previous = journal::closing_from(db, &practice_id, through)?;
    let items = blockers(db, through)?;
    let reason = override_for(&items, override_reason)?;
    let close_id = journal::record_close(db, &practice_id, through, previous, reason, command)?;
    store_items(db, &close_id, &items)?;
    Ok(through.to_string())
}

fn override_for<'a>(
    items: &[Item],
    reason: Option<&'a str>,
) -> Result<Option<&'a str>, CloseError> {
    if items.is_empty() {
        return Ok(None);
    }
    match reason.map(str::trim).filter(|reason| !reason.is_empty()) {
        Some(reason) => checked_reason(reason).map(Some),
        None => Err(CloseError::Blocked(items.to_vec())),
    }
}

fn checked_reason(reason: &str) -> Result<&str, CloseError> {
    let reason = reason.trim();
    if reason.chars().count() < MINIMUM_REASON_CHARACTERS {
        return Err(CloseError::ReasonTooShort);
    }
    Ok(reason)
}

fn store_items(db: &Db, close_id: &str, items: &[Item]) -> rusqlite::Result<()> {
    for (position, item) in (1_i64..).zip(items) {
        db.conn().execute(
            "INSERT INTO period_close_item \
             (close_id, position, kind, office_id, deposit_kind, receipt_id, procedure_id, cents) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                close_id,
                position,
                item.kind.as_str(),
                item.office_id,
                item.deposit_kind.map(DepositKind::as_str),
                item.receipt_id,
                item.procedure_id,
                item.cents
            ],
        )?;
    }
    Ok(())
}

pub fn reopen_period(
    db: &Db,
    request: &CommandRequest,
    through: NaiveDate,
    reason: &str,
) -> Result<String, CommandError> {
    let access = Access {
        permission: Permission::MoneyClosePeriod,
        office_id: None,
    };
    commands::run_refusable(db, REOPEN_PERIOD, request, access, None, |db, command| {
        reopen(db, through, reason, command)
    })
}

fn reopen(
    db: &Db,
    through: NaiveDate,
    reason: &str,
    command: &Command,
) -> Result<String, CloseError> {
    let practice_id = local_time::the_practice_id(db)?;
    let closed_through = journal::closed_through(db, &practice_id)?.ok_or(CloseError::NotClosed)?;
    if through >= closed_through {
        return Err(CloseError::ReopenNotEarlier { closed_through });
    }
    let reason = checked_reason(reason)?;
    db.conn().execute(
        "UPDATE practice SET closed_through = ?1 WHERE id = ?2",
        params![SqlDate(through), practice_id],
    )?;
    db.conn().execute(
        "INSERT INTO period_close \
         (id, position, kind, closed_through, previous_through, reason, occurred_at, user_id, command_id) \
         VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM period_close), 'reopen', ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            new_ulid(db)?,
            SqlDate(through),
            SqlDate(closed_through),
            reason,
            SqlInstant(db.now_utc()),
            command.user_id(),
            command.id(),
        ],
    )?;
    Ok(through.to_string())
}
