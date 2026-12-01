use std::collections::BTreeSet;

use chrono::{NaiveDate, NaiveDateTime, TimeZone};
use chrono_tz::Tz;
use rusqlite::{OptionalExtension, params};

use crate::commands::{CommandError, Reader};
use crate::dates::{SqlDate, SqlInstant, date_text};
use crate::db::Db;
use crate::journal::EntryState;
use crate::local_time;
use crate::permissions::Permission;
use crate::receipts;

use super::CARD_ENTRIES;
use super::model::{
    Cell, Column, ColumnKind, DefaultPeriod, Definition, Period, Report, ReportDef, ReportError,
    ReportGroup, ReportRequest, Row,
};

const NAME: &str = "close_exceptions";
const UNDEPOSITED_FUNDS: &str = "undeposited_funds";
const LOCAL_DATETIME_FORMAT: &str = "%Y-%m-%d %H:%M:%S";
const CLOSE_TOKEN: &str = "close:";
const DEPOSIT_TOKEN: &str = "deposit:";
const REOPEN_KIND: &str = "reopen";
const CARD_KIND: &str = "card";
const REOPENED: &str = "Reopened";
const CLOSED_WITH_OVERRIDE: &str = "Closed with override";
const CARD_DIFFERENCE: &str = "Card settlement difference";
const BANK_DIFFERENCE: &str = "Deposit difference";
const ITEMS_TITLE: &str = "Outstanding items";
const ENTRIES_TITLE: &str = "Undeposited entries";
const DIFFERENCE_DEF: &str = "The money posted to undeposited funds that the deposit left out. A deposit for less than the balance needs a reason, and the difference is always a shortfall.";
const DAY_DEF: &str = "For a close, the day closed through. For a reopen, the day the books were reopened back to. For a deposit, the office day it was posted.";
const OVERRIDE_DEF: &str = "A close made while payer money, unbilled procedures or a deposit difference were outstanding. The items are listed when the row is opened.";
const ENTRIES_DEF: &str = "The undeposited funds entries of that office and kind since its previous deposit, before this deposit, each with who entered it. A reversal is shown as a negative amount.";

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: 't',
    title: "Close exceptions",
    group: ReportGroup::Money,
    permission: Permission::ReportFinancial,
    default_period: DefaultPeriod::ThisMonth,
    filters: &[],
    required_filters: &[],
    row_audit_table: None,
    group_by: &[],
    run,
};

struct Exception {
    at: NaiveDateTime,
    key: String,
    event: &'static str,
    day: NaiveDate,
    office: Option<String>,
    cents: Option<i64>,
    reason: String,
    by: String,
    drill: Option<String>,
}

enum Drill {
    Close(String),
    Deposit(String),
}

impl Drill {
    fn parse(text: &str) -> Option<Drill> {
        if let Some(id) = text.strip_prefix(CLOSE_TOKEN) {
            return Some(Drill::Close(id.to_string()));
        }
        text.strip_prefix(DEPOSIT_TOKEN)
            .map(|id| Drill::Deposit(id.to_string()))
    }
}

fn run(
    db: &Db,
    _reader: &Reader,
    held: &BTreeSet<String>,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    let drill = match &request.drill {
        Some(text) => Some(Drill::parse(text).ok_or(ReportError::Invalid("drill"))?),
        None => None,
    };
    let period = request
        .resolve_period(db, DEF.default_period)?
        .ok_or(ReportError::InvalidDate)?;
    let practice_id = local_time::the_practice_id(db)?;
    let zone = local_time::practice_zone(db, &practice_id)?;
    match drill {
        None => listing(db, held, zone, period),
        Some(Drill::Close(id)) => override_items(db, held, period, &id),
        Some(Drill::Deposit(id)) => deposit_entries(db, held, period, &id),
    }
}

fn listing(
    db: &Db,
    held: &BTreeSet<String>,
    zone: Tz,
    period: Period,
) -> Result<Report, ReportError> {
    let mut exceptions = close_exceptions(db)?;
    exceptions.extend(deposit_exceptions(db, held)?);
    exceptions.retain(|exception| {
        let local_day = zone.from_utc_datetime(&exception.at).date_naive();
        period.from <= local_day && local_day <= period.to
    });
    exceptions.sort_by(|left, right| (right.at, &right.key).cmp(&(left.at, &left.key)));
    let rows = exceptions
        .into_iter()
        .map(|exception| exception_row(exception, zone))
        .collect();
    Ok(report(
        db,
        period,
        "",
        columns(),
        rows,
        None,
        vec![
            definition("Difference", DIFFERENCE_DEF),
            definition("Day", DAY_DEF),
            definition(CLOSED_WITH_OVERRIDE, OVERRIDE_DEF),
        ],
    ))
}

fn exception_row(exception: Exception, zone: Tz) -> Row {
    let when = zone
        .from_utc_datetime(&exception.at)
        .naive_local()
        .format(LOCAL_DATETIME_FORMAT)
        .to_string();
    Row {
        key: exception.key,
        cells: vec![
            Cell::Text(when),
            Cell::Text(exception.event.to_string()),
            Cell::Text(date_text(exception.day)),
            exception.office.map_or(Cell::Empty, Cell::Text),
            exception.cents.map_or(Cell::Empty, Cell::Number),
            Cell::Text(exception.reason),
            Cell::Text(exception.by),
        ],
        drill: exception.drill,
        patient_id: None,
    }
}

fn close_exceptions(db: &Db) -> rusqlite::Result<Vec<Exception>> {
    let mut statement = db.conn().prepare(
        "SELECT period_close.id, period_close.kind, period_close.closed_through, \
                period_close.reason, period_close.occurred_at, user.name \
         FROM period_close JOIN user ON user.id = period_close.user_id \
         WHERE period_close.reason IS NOT NULL",
    )?;
    statement
        .query_map([], |row| {
            let id: String = row.get(0)?;
            let reopened = row.get::<_, String>(1)? == REOPEN_KIND;
            Ok(Exception {
                at: row.get::<_, SqlInstant>(4)?.0,
                event: if reopened {
                    REOPENED
                } else {
                    CLOSED_WITH_OVERRIDE
                },
                day: row.get::<_, SqlDate>(2)?.0,
                office: None,
                cents: None,
                reason: row.get(3)?,
                by: row.get(5)?,
                drill: (!reopened).then(|| format!("{CLOSE_TOKEN}{id}")),
                key: id,
            })
        })?
        .collect()
}

fn deposit_exceptions(db: &Db, held: &BTreeSet<String>) -> rusqlite::Result<Vec<Exception>> {
    let mut statement = db.conn().prepare(
        "SELECT deposit.id, deposit.office_id, office.name, deposit.kind, \
                deposit.undeposited_cents - deposit.amount_cents, deposit.reason, \
                entry.entered_at, entry.occurred_on, user.name \
         FROM deposit \
         JOIN journal_entry entry ON entry.id = deposit.entry_id \
         JOIN office ON office.id = deposit.office_id \
         JOIN user ON user.id = entry.entered_by \
         WHERE deposit.undeposited_cents <> deposit.amount_cents AND entry.state = ?1",
    )?;
    let found = statement
        .query_map([EntryState::Standing.as_str()], |row| {
            let id: String = row.get(0)?;
            let office_id: String = row.get(1)?;
            let card = row.get::<_, String>(3)? == CARD_KIND;
            Ok((
                office_id,
                Exception {
                    at: row.get::<_, SqlInstant>(6)?.0,
                    event: if card {
                        CARD_DIFFERENCE
                    } else {
                        BANK_DIFFERENCE
                    },
                    day: row.get::<_, SqlDate>(7)?.0,
                    office: Some(row.get(2)?),
                    cents: Some(row.get(4)?),
                    reason: row.get(5)?,
                    by: row.get(8)?,
                    drill: Some(format!("{DEPOSIT_TOKEN}{id}")),
                    key: id,
                },
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(found
        .into_iter()
        .filter(|(office_id, _)| held.contains(office_id))
        .map(|(_, exception)| exception)
        .collect())
}

fn override_items(
    db: &Db,
    held: &BTreeSet<String>,
    period: Period,
    close_id: &str,
) -> Result<Report, ReportError> {
    let overridden: Option<i64> = db
        .conn()
        .query_row(
            "SELECT 1 FROM period_close WHERE id = ?1 AND kind = 'close' AND reason IS NOT NULL",
            [close_id],
            |row| row.get(0),
        )
        .optional()?;
    overridden.ok_or(ReportError::NotFound)?;
    let mut statement = db.conn().prepare(
        "SELECT item.position, item.kind, item.deposit_kind, item.office_id, office.name, \
                item.cents, COALESCE(item.receipt_id, item.procedure_id, '') \
         FROM period_close_item item JOIN office ON office.id = item.office_id \
         WHERE item.close_id = ?1 ORDER BY item.position",
    )?;
    let rows = statement
        .query_map([close_id], |row| {
            let office_id: String = row.get(3)?;
            let deposit_kind: Option<String> = row.get(2)?;
            let label = item_label(&row.get::<_, String>(1)?, deposit_kind.as_deref());
            Ok((
                office_id,
                Row {
                    key: row.get::<_, i64>(0)?.to_string(),
                    cells: vec![
                        Cell::Text(label.to_string()),
                        Cell::Text(row.get(4)?),
                        Cell::Number(row.get(5)?),
                        Cell::Text(row.get(6)?),
                    ],
                    drill: None,
                    patient_id: None,
                },
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .filter(|(office_id, _)| held.contains(office_id))
        .map(|(_, row)| row)
        .collect();
    Ok(report(
        db,
        period,
        ITEMS_TITLE,
        item_columns(),
        rows,
        None,
        vec![definition(CLOSED_WITH_OVERRIDE, OVERRIDE_DEF)],
    ))
}

fn item_label(kind: &str, deposit_kind: Option<&str>) -> &'static str {
    match (kind, deposit_kind) {
        ("unapplied_payer_money", _) => "Payer payment unapplied",
        ("unbilled_procedure", _) => "Procedure never billed",
        (_, Some(CARD_KIND)) => CARD_DIFFERENCE,
        _ => BANK_DIFFERENCE,
    }
}

fn deposit_entries(
    db: &Db,
    held: &BTreeSet<String>,
    period: Period,
    deposit_id: &str,
) -> Result<Report, ReportError> {
    let (office_id, kind, entry_id): (String, String, String) = db
        .conn()
        .query_row(
            "SELECT office_id, kind, entry_id FROM deposit WHERE id = ?1",
            [deposit_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?
        .filter(|(office_id, _, _)| held.contains(office_id))
        .ok_or(ReportError::NotFound)?;
    let before_line = first_line(db, &entry_id)?;
    let after_line = previous_deposit_line(db, &office_id, &kind, before_line)?;
    let practice_id = local_time::the_practice_id(db)?;
    let zone = local_time::practice_zone(db, &practice_id)?;
    let undeposited =
        receipts::account_id(db, &practice_id, UNDEPOSITED_FUNDS).map_err(CommandError::from)?;
    let mut statement = db.conn().prepare(&format!(
        "SELECT entry.entered_at, user.name, \
                COALESCE((SELECT method FROM receipt WHERE command_id = entry.command_id), \
                         (SELECT method FROM receipt WHERE command_id = \
                            (SELECT command_id FROM journal_entry WHERE id = entry.reverses_id)), \
                         ''), \
                SUM(line.debit_cents - line.credit_cents), entry.id \
         FROM journal_line line \
         JOIN journal_entry entry ON entry.id = line.entry_id \
         JOIN user ON user.id = entry.entered_by \
         WHERE line.account_id = ?1 AND line.office_id = ?2 AND line.id > ?3 AND line.id < ?4 \
           AND (entry.id IN ({CARD_ENTRIES}) OR COALESCE(entry.reverses_id, '') IN ({CARD_ENTRIES})) = (?5 = 'card') \
         GROUP BY entry.id ORDER BY MIN(line.id)"
    ))?;
    let entries = statement
        .query_map(
            params![undeposited, office_id, after_line, before_line, kind],
            |row| {
                Ok(Entry {
                    entered_at: row.get::<_, SqlInstant>(0)?.0,
                    entered_by: row.get(1)?,
                    tender: row.get(2)?,
                    cents: row.get(3)?,
                    id: row.get(4)?,
                })
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let total: i64 = entries.iter().map(|entry| entry.cents).sum();
    let rows = entries
        .into_iter()
        .map(|entry| entry_row(entry, zone))
        .collect();
    Ok(report(
        db,
        period,
        ENTRIES_TITLE,
        entry_columns(),
        rows,
        Some(vec![
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Number(total),
            Cell::Empty,
        ]),
        vec![definition("Amount", ENTRIES_DEF)],
    ))
}

struct Entry {
    entered_at: NaiveDateTime,
    entered_by: String,
    tender: String,
    cents: i64,
    id: String,
}

fn entry_row(entry: Entry, zone: Tz) -> Row {
    let entered_at = zone
        .from_utc_datetime(&entry.entered_at)
        .naive_local()
        .format(LOCAL_DATETIME_FORMAT)
        .to_string();
    Row {
        key: entry.id.clone(),
        cells: vec![
            Cell::Text(entered_at),
            Cell::Text(entry.entered_by),
            Cell::Text(entry.tender),
            Cell::Number(entry.cents),
            Cell::Text(entry.id),
        ],
        drill: None,
        patient_id: None,
    }
}

fn first_line(db: &Db, entry_id: &str) -> rusqlite::Result<i64> {
    db.conn().query_row(
        "SELECT MIN(id) FROM journal_line WHERE entry_id = ?1",
        [entry_id],
        |row| row.get(0),
    )
}

fn previous_deposit_line(
    db: &Db,
    office_id: &str,
    kind: &str,
    before_line: i64,
) -> rusqlite::Result<i64> {
    let previous: Option<i64> = db
        .conn()
        .query_row(
            "SELECT MAX(line.id) FROM deposit earlier \
             JOIN journal_entry entry ON entry.id = earlier.entry_id \
             JOIN journal_line line ON line.entry_id = earlier.entry_id \
             WHERE earlier.office_id = ?1 AND earlier.kind = ?2 AND entry.state = ?3 \
             GROUP BY earlier.id HAVING MIN(line.id) < ?4 \
             ORDER BY MAX(line.id) DESC LIMIT 1",
            params![office_id, kind, EntryState::Standing.as_str(), before_line],
            |row| row.get(0),
        )
        .optional()?;
    Ok(previous.unwrap_or(0))
}

fn report(
    db: &Db,
    period: Period,
    drilled_title: &str,
    columns: Vec<Column>,
    rows: Vec<Row>,
    totals: Option<Vec<Cell>>,
    definitions: Vec<Definition>,
) -> Report {
    let drilled = !drilled_title.is_empty();
    Report {
        name: NAME.to_string(),
        title: if drilled {
            format!("{} · {drilled_title}", DEF.title)
        } else {
            DEF.title.to_string()
        },
        generated_at: db.now_utc(),
        period: Some(period),
        office_id: None,
        filters: Vec::new(),
        columns,
        rows,
        totals,
        totals_drill: None,
        definitions,
        drilled,
    }
}

fn definition(term: &str, text: &str) -> Definition {
    Definition {
        term: term.to_string(),
        text: text.to_string(),
    }
}

fn column_set(specs: &[(&str, &str, ColumnKind)]) -> Vec<Column> {
    specs
        .iter()
        .map(|(key, label, kind)| Column {
            key: key.to_string(),
            label: label.to_string(),
            kind: *kind,
            basis: None,
            phi: false,
        })
        .collect()
}

fn columns() -> Vec<Column> {
    column_set(&[
        ("when", "When", ColumnKind::Text),
        ("event", "Event", ColumnKind::Text),
        ("day", "Day", ColumnKind::Date),
        ("office", "Office", ColumnKind::Text),
        ("difference", "Difference", ColumnKind::Money),
        ("reason", "Reason", ColumnKind::Text),
        ("by", "By", ColumnKind::Text),
    ])
}

fn item_columns() -> Vec<Column> {
    column_set(&[
        ("item", "Item", ColumnKind::Text),
        ("office", "Office", ColumnKind::Text),
        ("amount", "Amount", ColumnKind::Money),
        ("record", "Record id", ColumnKind::Text),
    ])
}

fn entry_columns() -> Vec<Column> {
    column_set(&[
        ("entered_at", "Entered at", ColumnKind::Text),
        ("entered_by", "Entered by", ColumnKind::Text),
        ("tender", "Tender", ColumnKind::Text),
        ("amount", "Amount", ColumnKind::Money),
        ("entry_id", "Entry id", ColumnKind::Text),
    ])
}
