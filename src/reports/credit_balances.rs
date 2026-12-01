use std::collections::BTreeSet;

use crate::commands::Reader;
use crate::db::Db;
use crate::permissions::Permission;
use crate::receipts;

use super::model::{
    Cell, Column, ColumnKind, DefaultPeriod, Definition, Report, ReportDef, ReportError,
    ReportGroup, ReportRequest, Row,
};

const NAME: &str = "credit_balances";
const PERSON: &str = "person";
const NOT_APPLIED: &str = "Not applied to a charge when it was received";
const PAID_BASIS: &str = "the payment as received";
const CREDIT_BASIS: &str = "the payment less what is applied to charges and less refunds";

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: 'c',
    title: "Credit balances",
    group: ReportGroup::Money,
    permission: Permission::ReportFinancial,
    default_period: DefaultPeriod::None,
    filters: &[],
    required_filters: &[],
    row_audit_table: Some("receipt"),
    group_by: &[],
    run,
};

struct Credit {
    receipt_id: String,
    office_id: String,
    patient_id: Option<String>,
    patient: Option<String>,
    received_on: String,
    tender: String,
    paid_cents: i64,
    credit_cents: i64,
}

struct Listed {
    receipt_id: String,
    patient_id: Option<String>,
    patient: Option<String>,
    received_on: String,
    tender: String,
    paid_cents: i64,
    credit_cents: i64,
    reason: String,
}

fn column(key: &str, label: &str, kind: ColumnKind, basis: Option<&str>, phi: bool) -> Column {
    Column {
        key: key.to_string(),
        label: label.to_string(),
        kind,
        basis: basis.map(str::to_string),
        phi,
    }
}

fn columns() -> Vec<Column> {
    vec![
        column("patient", "Patient", ColumnKind::Text, None, true),
        column("received", "Received", ColumnKind::Date, None, false),
        column("tender", "Tender", ColumnKind::Text, None, false),
        column("paid", "Paid", ColumnKind::Money, Some(PAID_BASIS), false),
        column(
            "credit",
            "Credit",
            ColumnKind::Money,
            Some(CREDIT_BASIS),
            false,
        ),
        column("reason", "Reason", ColumnKind::Text, None, false),
    ]
}

fn definitions() -> Vec<Definition> {
    [
        (
            "Credit",
            "The payment less what is applied to charges and less refunds. A receipt whose entry was reversed is left out, and a carrier receipt is left out.",
        ),
        (
            "Reason",
            "The reasons stored on the receipt's reversed allocations, newest by allocation position first, joined with \"; \". When there are none, \"Not applied to a charge when it was received\".",
        ),
        (
            "Total",
            "Equals the balance of the patient credit account at the offices you may see",
        ),
    ]
    .into_iter()
    .map(|(term, text)| Definition {
        term: term.to_string(),
        text: text.to_string(),
    })
    .collect()
}

fn credits(db: &Db) -> Result<Vec<Credit>, ReportError> {
    let mut statement = db.conn().prepare(
        "SELECT receipt.id, receipt.office_id, \
                person.last_name || ', ' || person.first_name, patient.id, \
                receipt.method, receipt.amount_cents, \
                receipt.amount_cents \
                    - COALESCE((SELECT SUM(allocation.amount_cents) FROM allocation \
                                WHERE allocation.receipt_id = receipt.id \
                                  AND allocation.reversed_by_command_id IS NULL), 0) \
                    - COALESCE((SELECT SUM(refund.amount_cents) FROM refund \
                                WHERE refund.receipt_id = receipt.id), 0), \
                (SELECT journal_entry.occurred_on FROM journal_entry \
                 WHERE journal_entry.command_id = receipt.command_id) \
         FROM receipt \
         LEFT JOIN person ON person.id = receipt.payer_person_id \
         LEFT JOIN patient ON patient.person_id = receipt.payer_person_id \
         WHERE receipt.payer_kind = ?1",
    )?;
    let rows = statement.query_map([PERSON], |row| {
        let received_on = row
            .get::<_, Option<String>>(7)?
            .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        Ok(Credit {
            receipt_id: row.get(0)?,
            office_id: row.get(1)?,
            patient: row.get(2)?,
            patient_id: row.get(3)?,
            tender: row.get(4)?,
            paid_cents: row.get(5)?,
            credit_cents: row.get(6)?,
            received_on,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn reversal_reasons(db: &Db, receipt_id: &str) -> Result<Vec<String>, ReportError> {
    let mut statement = db.conn().prepare(
        "SELECT reversal_reason FROM allocation \
         WHERE receipt_id = ?1 AND reversed_by_command_id IS NOT NULL \
         ORDER BY position DESC",
    )?;
    let reasons = statement.query_map([receipt_id], |row| row.get(0))?;
    Ok(reasons.collect::<rusqlite::Result<Vec<String>>>()?)
}

fn reason_text(reasons: &[String]) -> String {
    if reasons.is_empty() {
        NOT_APPLIED.to_string()
    } else {
        reasons.join("; ")
    }
}

fn in_scope(office_id: &str, held: &BTreeSet<String>, requested: Option<&str>) -> bool {
    held.contains(office_id) && requested.is_none_or(|office| office == office_id)
}

fn listed(
    db: &Db,
    held: &BTreeSet<String>,
    office_id: Option<&str>,
) -> Result<Vec<Listed>, ReportError> {
    let mut rows = Vec::new();
    for credit in credits(db)? {
        if credit.credit_cents <= 0 || !in_scope(&credit.office_id, held, office_id) {
            continue;
        }
        if !receipts::receipt_state(db, &credit.receipt_id)?.accepts_money_commands() {
            continue;
        }
        rows.push(Listed {
            reason: reason_text(&reversal_reasons(db, &credit.receipt_id)?),
            receipt_id: credit.receipt_id,
            patient_id: credit.patient_id,
            patient: credit.patient,
            received_on: credit.received_on,
            tender: credit.tender,
            paid_cents: credit.paid_cents,
            credit_cents: credit.credit_cents,
        });
    }
    rows.sort_by(|left, right| {
        right
            .credit_cents
            .cmp(&left.credit_cents)
            .then(left.receipt_id.cmp(&right.receipt_id))
    });
    Ok(rows)
}

fn row(listed: Listed) -> Row {
    Row {
        key: listed.receipt_id,
        cells: vec![
            listed.patient.map_or(Cell::Empty, Cell::Text),
            Cell::Text(listed.received_on),
            Cell::Text(listed.tender),
            Cell::Number(listed.paid_cents),
            Cell::Number(listed.credit_cents),
            Cell::Text(listed.reason),
        ],
        drill: None,
        patient_id: listed.patient_id,
    }
}

fn totals(rows: &[Listed]) -> Vec<Cell> {
    vec![
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
        Cell::Number(rows.iter().map(|row| row.credit_cents).sum()),
        Cell::Empty,
    ]
}

fn run(
    db: &Db,
    _reader: &Reader,
    held: &BTreeSet<String>,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    let rows = listed(db, held, request.office_id.as_deref())?;
    let totals = totals(&rows);
    Ok(Report {
        name: NAME.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period: None,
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
