use std::collections::BTreeSet;

use chrono::NaiveDate;
use rusqlite::params;

use crate::commands::Reader;
use crate::dates::{SqlDate, date_text, no_date};
use crate::db::Db;
use crate::permissions::Permission;
use crate::receipts;

use super::model::{
    Cell, Column, ColumnKind, DefaultPeriod, Definition, Period, Report, ReportDef, ReportError,
    ReportGroup, ReportRequest, Row,
};

const NAME: &str = "unapplied_payments";
const CARRIER: &str = "carrier";
const AMOUNT_BASIS: &str = "the payment as keyed from the remittance";
const MATCHED_BASIS: &str = "applied to claim lines";
const UNAPPLIED_BASIS: &str = "received less matched";
const MATCHED_STATUS: &str = "Matched";
const UNAPPLIED_STATUS: &str =
    "Unapplied: the payment is larger than the claim lines posted with it";
const UNPOSTED_STATUS: &str = "Unapplied: un-posted from a claim: ";
const RECEIVED_DEF: &str = "The carrier payment as keyed from the remittance, selected by the office-local date of its journal entry. A receipt whose entry was reversed is left out, and a patient receipt is left out.";
const MATCHED_DEF: &str =
    "The sum of the receipt's allocations applied to claim lines that are not reversed.";
const UNAPPLIED_DEF: &str = "Received less matched, held in the Unapplied payer funds account. When above zero the status reads \"Unapplied: the payment is larger than the claim lines posted with it\", or, when any of the receipt's allocations was un-posted from a claim (whether or not all of the unapplied amount came from that), \"Unapplied: un-posted from a claim: \" and the reasons.";
const TOTAL_DEF: &str = "Received equals matched plus unapplied, and equals the payer money posted to the bank and undeposited accounts in the period";

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: 'm',
    title: "Payer payments",
    group: ReportGroup::Money,
    permission: Permission::ReportFinancial,
    default_period: DefaultPeriod::ThisMonth,
    filters: &[],
    required_filters: &[],
    row_audit_table: None,
    group_by: &[],
    run,
};

struct Payment {
    receipt_id: String,
    unposted_reasons: Vec<String>,
    office_id: String,
    carrier: String,
    received_on: NaiveDate,
    tender: String,
    amount_cents: i64,
    matched_cents: i64,
    claims: i64,
}

impl Payment {
    fn unapplied_cents(&self) -> i64 {
        self.amount_cents - self.matched_cents
    }
}

fn column(key: &str, label: &str, kind: ColumnKind, basis: Option<&str>) -> Column {
    Column {
        key: key.to_string(),
        label: label.to_string(),
        kind,
        basis: basis.map(str::to_string),
        phi: false,
    }
}

fn columns() -> Vec<Column> {
    vec![
        column("carrier", "Carrier", ColumnKind::Text, None),
        column("received", "Received", ColumnKind::Date, None),
        column("tender", "Tender", ColumnKind::Text, None),
        column("amount", "Received", ColumnKind::Money, Some(AMOUNT_BASIS)),
        column(
            "matched",
            "Matched to claims",
            ColumnKind::Money,
            Some(MATCHED_BASIS),
        ),
        column("claims", "Claims", ColumnKind::Count, None),
        column(
            "unapplied",
            "Unapplied",
            ColumnKind::Money,
            Some(UNAPPLIED_BASIS),
        ),
        column("status", "Status", ColumnKind::Text, None),
    ]
}

fn definitions() -> Vec<Definition> {
    [
        ("Received", RECEIVED_DEF),
        ("Matched to claims", MATCHED_DEF),
        ("Unapplied", UNAPPLIED_DEF),
        ("Total", TOTAL_DEF),
    ]
    .into_iter()
    .map(|(term, text)| Definition {
        term: term.to_string(),
        text: text.to_string(),
    })
    .collect()
}

fn carrier_payments(db: &Db, period: &Period) -> rusqlite::Result<Vec<Payment>> {
    let mut statement = db.conn().prepare(
        "SELECT receipt.id, receipt.office_id, carrier.name, entry.occurred_on, \
                receipt.method, receipt.amount_cents, \
                COALESCE((SELECT SUM(allocation.amount_cents) FROM allocation \
                          WHERE allocation.receipt_id = receipt.id \
                            AND allocation.reversed_by_command_id IS NULL), 0), \
                (SELECT COUNT(DISTINCT line.claim_id) \
                 FROM allocation \
                 JOIN journal_entry alloc_entry ON alloc_entry.command_id = allocation.command_id \
                 JOIN journal_line line \
                   ON line.entry_id = alloc_entry.id \
                  AND line.procedure_id = allocation.procedure_id \
                 WHERE allocation.receipt_id = receipt.id \
                   AND allocation.reversed_by_command_id IS NULL \
                   AND line.claim_id IS NOT NULL) \
         FROM receipt \
         JOIN carrier ON carrier.id = receipt.payer_carrier_id \
         JOIN journal_entry entry ON entry.command_id = receipt.command_id \
         WHERE receipt.payer_kind = ?1 \
           AND entry.occurred_on >= ?2 \
           AND entry.occurred_on <= ?3",
    )?;
    let rows = statement.query_map(
        params![CARRIER, SqlDate(period.from), SqlDate(period.to)],
        |row| {
            Ok(Payment {
                receipt_id: row.get(0)?,
                unposted_reasons: Vec::new(),
                office_id: row.get(1)?,
                carrier: row.get(2)?,
                received_on: row.get::<_, SqlDate>(3)?.0,
                tender: row.get(4)?,
                amount_cents: row.get(5)?,
                matched_cents: row.get(6)?,
                claims: row.get(7)?,
            })
        },
    )?;
    rows.collect()
}

pub(crate) struct Unapplied {
    pub(crate) receipt_id: String,
    pub(crate) office_id: String,
    pub(crate) cents: i64,
}

pub(crate) fn unapplied_through(db: &Db, through: NaiveDate) -> rusqlite::Result<Vec<Unapplied>> {
    let period = Period {
        from: no_date(),
        to: through,
        label: String::new(),
    };
    let mut unapplied = Vec::new();
    for payment in carrier_payments(db, &period)? {
        let standing = receipts::receipt_state(db, &payment.receipt_id)?.accepts_money_commands();
        if standing && payment.unapplied_cents() > 0 {
            unapplied.push(Unapplied {
                cents: payment.unapplied_cents(),
                receipt_id: payment.receipt_id,
                office_id: payment.office_id,
            });
        }
    }
    Ok(unapplied)
}

fn unposted_reasons(db: &Db, receipt_id: &str) -> Result<Vec<String>, ReportError> {
    let mut statement = db.conn().prepare(
        "SELECT reversal_reason FROM allocation \
         WHERE receipt_id = ?1 AND reversed_by_command_id IS NOT NULL \
         GROUP BY reversal_reason ORDER BY MIN(position)",
    )?;
    let reasons = statement.query_map([receipt_id], |row| row.get(0))?;
    Ok(reasons.collect::<rusqlite::Result<Vec<String>>>()?)
}

fn in_scope(office_id: &str, held: &BTreeSet<String>, requested: Option<&str>) -> bool {
    held.contains(office_id) && requested.is_none_or(|office| office == office_id)
}

fn listed(
    db: &Db,
    held: &BTreeSet<String>,
    office_id: Option<&str>,
    period: &Period,
) -> Result<Vec<Payment>, ReportError> {
    let mut rows = Vec::new();
    for payment in carrier_payments(db, period)? {
        if !in_scope(&payment.office_id, held, office_id) {
            continue;
        }
        if !receipts::receipt_state(db, &payment.receipt_id)?.accepts_money_commands() {
            continue;
        }
        rows.push(Payment {
            unposted_reasons: unposted_reasons(db, &payment.receipt_id)?,
            ..payment
        });
    }
    rows.sort_by(|left, right| {
        right
            .unapplied_cents()
            .cmp(&left.unapplied_cents())
            .then_with(|| left.received_on.cmp(&right.received_on))
            .then_with(|| left.receipt_id.cmp(&right.receipt_id))
    });
    Ok(rows)
}

fn status_text(payment: &Payment) -> String {
    if payment.unapplied_cents() == 0 {
        MATCHED_STATUS.to_string()
    } else if payment.unposted_reasons.is_empty() {
        UNAPPLIED_STATUS.to_string()
    } else {
        format!("{UNPOSTED_STATUS}{}", payment.unposted_reasons.join("; "))
    }
}

fn row(payment: Payment) -> Row {
    let unapplied = payment.unapplied_cents();
    let status = status_text(&payment);
    Row {
        key: payment.receipt_id,
        cells: vec![
            Cell::Text(payment.carrier),
            Cell::Text(date_text(payment.received_on)),
            Cell::Text(payment.tender),
            Cell::Number(payment.amount_cents),
            Cell::Number(payment.matched_cents),
            Cell::Number(payment.claims),
            Cell::Number(unapplied),
            Cell::Text(status),
        ],
        drill: None,
        patient_id: None,
    }
}

fn totals(rows: &[Payment]) -> Vec<Cell> {
    vec![
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
        Cell::Number(rows.iter().map(|row| row.amount_cents).sum()),
        Cell::Number(rows.iter().map(|row| row.matched_cents).sum()),
        Cell::Empty,
        Cell::Number(rows.iter().map(Payment::unapplied_cents).sum()),
        Cell::Empty,
    ]
}

fn run(
    db: &Db,
    _reader: &Reader,
    held: &BTreeSet<String>,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    let period = request
        .resolve_period(db, DEF.default_period)?
        .ok_or(ReportError::InvalidDate)?;
    let rows = listed(db, held, request.office_id.as_deref(), &period)?;
    let totals = totals(&rows);
    Ok(Report {
        name: NAME.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period: Some(period),
        office_id: request.office_id.clone(),
        filters: Vec::new(),
        columns: columns(),
        rows: rows.into_iter().map(row).collect(),
        totals: Some(totals),
        totals_drill: None,
        definitions: definitions(),
        drilled: false,
    })
}
