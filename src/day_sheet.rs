use chrono::NaiveDate;
use rusqlite::{Row, params};
use serde::Serialize;
use ts_rs::TS;

use crate::commands::{self, CommandError, ReadTarget, Reader};
use crate::dates::SqlDate;
use crate::db::Db;
use crate::local_time;
use crate::permissions::{Access, Permission};
use crate::receipts::{self, ReceiptError};
use crate::reports::CARD_ENTRIES;

const DAY_SHEET: &str = "day_sheet";
const OFFICE_TABLE: &str = "office";
const POST_CHARGE: &str = "post_charge";
const POST_RECEIPT: &str = "post_receipt";
const UNAPPLY_ALLOCATION: &str = "unapply_allocation";
const POST_DEPOSIT: &str = "post_deposit";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block<Line> {
    pub total_cents: i64,
    pub lines: Vec<Line>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProductionLine {
    pub provider_id: Option<String>,
    pub provider: String,
    pub count: i64,
    pub cents: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdjustmentLine {
    pub account_role: String,
    pub count: i64,
    pub cents: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TenderLine {
    pub tender: String,
    pub count: i64,
    pub cents: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DepositLine {
    pub entry_id: String,
    pub cents: i64,
    pub undeposited_cents: i64,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "CorrectionKindPayload")]
pub enum CorrectionKind {
    Charge,
    Payment,
    CreditReturn,
    Deposit,
    Other,
}

impl CorrectionKind {
    fn of_operation(operation: &str) -> CorrectionKind {
        match operation {
            POST_CHARGE => CorrectionKind::Charge,
            POST_RECEIPT => CorrectionKind::Payment,
            UNAPPLY_ALLOCATION => CorrectionKind::CreditReturn,
            POST_DEPOSIT => CorrectionKind::Deposit,
            _ => CorrectionKind::Other,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CorrectionLine {
    pub entry_id: String,
    pub reverses_id: String,
    pub kind: CorrectionKind,
    pub cents: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DaySheet {
    pub office_id: String,
    pub day: NaiveDate,
    pub closed: bool,
    pub closed_through: Option<NaiveDate>,
    pub production: Block<ProductionLine>,
    pub adjustments: Block<AdjustmentLine>,
    pub collections: Block<TenderLine>,
    pub refunds: Block<TenderLine>,
    pub deposits: Block<DepositLine>,
    pub corrections: Block<CorrectionLine>,
    pub net_production_cents: i64,
    pub undeposited_cents: i64,
    pub card_undeposited_cents: i64,
}

const PRODUCTION_LINES: &str = "SELECT line.provider_id, COALESCE(provider.name, ''), COUNT(*), \
            SUM(line.credit_cents - line.debit_cents) \
     FROM journal_line line \
     JOIN journal_entry entry ON entry.id = line.entry_id \
     JOIN account ON account.id = line.account_id \
     LEFT JOIN provider ON provider.id = line.provider_id \
     WHERE entry.practice_id = ?1 AND entry.occurred_on = ?2 AND line.office_id = ?3 \
       AND account.role = 'production' \
     GROUP BY line.provider_id ORDER BY COALESCE(provider.name, ''), line.provider_id";

const ADJUSTMENT_LINES: &str = "SELECT account.role, COUNT(*), \
            SUM(line.debit_cents - line.credit_cents) \
     FROM journal_line line \
     JOIN journal_entry entry ON entry.id = line.entry_id \
     JOIN account ON account.id = line.account_id \
     WHERE entry.practice_id = ?1 AND entry.occurred_on = ?2 AND line.office_id = ?3 \
       AND account.role IN ('contractual_write_off', 'discount') \
     GROUP BY account.role ORDER BY account.role";

const COLLECTION_LINES: &str = "SELECT receipt.method, COUNT(*), SUM(line.debit_cents) \
     FROM journal_line line \
     JOIN journal_entry entry ON entry.id = line.entry_id \
     JOIN account ON account.id = line.account_id \
     JOIN receipt ON receipt.command_id = entry.command_id \
     WHERE entry.practice_id = ?1 AND entry.occurred_on = ?2 AND line.office_id = ?3 \
       AND account.role IN ('undeposited_funds', 'bank') \
     GROUP BY receipt.method ORDER BY receipt.method";

const REFUND_LINES: &str = "SELECT method, COUNT(*), SUM(credit_cents) \
     FROM ( \
       SELECT refund.method AS method, line.credit_cents AS credit_cents \
       FROM journal_line line \
       JOIN journal_entry entry ON entry.id = line.entry_id \
       JOIN account ON account.id = line.account_id \
       JOIN refund ON refund.command_id = entry.command_id \
       WHERE entry.practice_id = ?1 AND entry.occurred_on = ?2 AND line.office_id = ?3 \
         AND account.role = 'bank' \
       UNION ALL \
       SELECT recoupment.method AS method, line.credit_cents AS credit_cents \
       FROM journal_line line \
       JOIN journal_entry entry ON entry.id = line.entry_id \
       JOIN account ON account.id = line.account_id \
       JOIN recoupment ON recoupment.command_id = entry.command_id \
       WHERE entry.practice_id = ?1 AND entry.occurred_on = ?2 AND line.office_id = ?3 \
         AND account.role IN ('undeposited_funds', 'bank') \
         AND line.credit_cents > 0 \
     ) \
     GROUP BY method ORDER BY method";

const DEPOSIT_LINES: &str = "SELECT entry.id, line.debit_cents, deposit.undeposited_cents, \
            deposit.reason \
     FROM journal_line line \
     JOIN journal_entry entry ON entry.id = line.entry_id \
     JOIN account ON account.id = line.account_id \
     JOIN deposit ON deposit.entry_id = entry.id \
     WHERE entry.practice_id = ?1 AND entry.occurred_on = ?2 AND line.office_id = ?3 \
       AND account.role = 'bank' \
     ORDER BY entry.id";

const CORRECTION_LINES: &str = "SELECT entry.id, entry.reverses_id, SUM(line.debit_cents), \
            command.operation \
     FROM journal_line line \
     JOIN journal_entry entry ON entry.id = line.entry_id \
     JOIN journal_entry original ON original.id = entry.reverses_id \
     JOIN command ON command.id = original.command_id \
     WHERE entry.practice_id = ?1 AND entry.occurred_on = ?2 AND line.office_id = ?3 \
       AND entry.reverses_id IS NOT NULL \
     GROUP BY entry.id ORDER BY entry.id";

const UNDEPOSITED_THROUGH: &str = "SELECT COALESCE(SUM(line.debit_cents - line.credit_cents), 0) \
     FROM journal_line line \
     JOIN journal_entry entry ON entry.id = line.entry_id \
     JOIN account ON account.id = line.account_id \
     WHERE entry.practice_id = ?1 AND entry.occurred_on <= ?2 AND line.office_id = ?3 \
       AND account.role = 'undeposited_funds'";

fn card_undeposited_through(
    db: &Db,
    practice_id: &str,
    day: NaiveDate,
    office_id: &str,
) -> rusqlite::Result<i64> {
    db.conn().query_row(
        &format!("{UNDEPOSITED_THROUGH} AND (entry.id IN ({CARD_ENTRIES}) OR entry.reverses_id IN ({CARD_ENTRIES}))"),
        params![practice_id, SqlDate(day), office_id],
        |row| row.get(0),
    )
}

pub fn day_sheet(
    db: &Db,
    reader: &Reader,
    office_id: &str,
    day: Option<NaiveDate>,
) -> Result<DaySheet, CommandError> {
    let target = ReadTarget::Scope {
        table: OFFICE_TABLE,
        id: office_id,
    };
    commands::authorize_read(
        db,
        reader,
        DAY_SHEET,
        Access {
            permission: Permission::ReportFinancial,
            office_id: Some(office_id),
        },
        target,
    )?;
    commands::read(
        db,
        reader,
        DAY_SHEET,
        Access {
            permission: Permission::ReportProduction,
            office_id: Some(office_id),
        },
        target,
        |db| read_day_sheet(db, office_id, day),
    )
}

fn read_day_sheet(
    db: &Db,
    office_id: &str,
    day: Option<NaiveDate>,
) -> Result<DaySheet, ReceiptError> {
    let practice_id = receipts::office_practice(db, office_id)?;
    let day = match day {
        Some(day) => day,
        None => local_time::local_today(db, office_id)?,
    };
    let production = block(
        lines(db, PRODUCTION_LINES, &practice_id, day, office_id, |row| {
            Ok(ProductionLine {
                provider_id: row.get(0)?,
                provider: row.get(1)?,
                count: row.get(2)?,
                cents: row.get(3)?,
            })
        })?,
        |line| line.cents,
    );
    let adjustments = block(
        lines(db, ADJUSTMENT_LINES, &practice_id, day, office_id, |row| {
            Ok(AdjustmentLine {
                account_role: row.get(0)?,
                count: row.get(1)?,
                cents: row.get(2)?,
            })
        })?,
        |line| line.cents,
    );
    let collections = tenders(db, COLLECTION_LINES, &practice_id, day, office_id)?;
    let refunds = tenders(db, REFUND_LINES, &practice_id, day, office_id)?;
    let deposits = block(
        lines(db, DEPOSIT_LINES, &practice_id, day, office_id, |row| {
            Ok(DepositLine {
                entry_id: row.get(0)?,
                cents: row.get(1)?,
                undeposited_cents: row.get(2)?,
                reason: row.get(3)?,
            })
        })?,
        |line| line.cents,
    );
    let corrections = block(
        lines(db, CORRECTION_LINES, &practice_id, day, office_id, |row| {
            Ok(CorrectionLine {
                entry_id: row.get(0)?,
                reverses_id: row.get(1)?,
                kind: CorrectionKind::of_operation(&row.get::<_, String>(3)?),
                cents: row.get(2)?,
            })
        })?,
        |line| line.cents,
    );
    let closed_through = closed_through(db, &practice_id)?;
    Ok(DaySheet {
        office_id: office_id.to_string(),
        day,
        closed: closed_through.is_some_and(|through| through >= day),
        closed_through,
        net_production_cents: production.total_cents - adjustments.total_cents,
        production,
        adjustments,
        collections,
        refunds,
        deposits,
        corrections,
        undeposited_cents: db.conn().query_row(
            UNDEPOSITED_THROUGH,
            params![practice_id, SqlDate(day), office_id],
            |row| row.get(0),
        )?,
        card_undeposited_cents: card_undeposited_through(db, &practice_id, day, office_id)?,
    })
}

fn block<Line>(lines: Vec<Line>, cents: impl Fn(&Line) -> i64) -> Block<Line> {
    Block {
        total_cents: lines.iter().map(cents).sum(),
        lines,
    }
}

fn lines<Line>(
    db: &Db,
    sql: &str,
    practice_id: &str,
    day: NaiveDate,
    office_id: &str,
    line: impl FnMut(&Row) -> rusqlite::Result<Line>,
) -> rusqlite::Result<Vec<Line>> {
    db.conn()
        .prepare(sql)?
        .query_map(params![practice_id, SqlDate(day), office_id], line)?
        .collect()
}

fn tenders(
    db: &Db,
    sql: &str,
    practice_id: &str,
    day: NaiveDate,
    office_id: &str,
) -> rusqlite::Result<Block<TenderLine>> {
    let found = lines(db, sql, practice_id, day, office_id, |row| {
        Ok(TenderLine {
            tender: row.get(0)?,
            count: row.get(1)?,
            cents: row.get(2)?,
        })
    })?;
    Ok(block(found, |line| line.cents))
}

fn closed_through(db: &Db, practice_id: &str) -> rusqlite::Result<Option<NaiveDate>> {
    db.conn().query_row(
        "SELECT closed_through FROM practice WHERE id = ?1",
        params![practice_id],
        |row| Ok(row.get::<_, Option<SqlDate>>(0)?.map(|date| date.0)),
    )
}
