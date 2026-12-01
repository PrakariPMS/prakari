use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use rusqlite::params;

use crate::dates::{SqlDate, date_text};
use crate::db::Db;
use crate::patients::display_name;
use crate::receipts::{self, ACCOUNTS_RECEIVABLE, OFFICE_CHART_ROLE, OpenReceivable};

use super::ar_aging::in_scope;
use super::model::{
    AppliedFilter, Cell, Column, ColumnKind, Definition, Filter, Report, ReportError,
    ReportRequest, Row,
};

pub(super) const VIEW: &str = "statements";
pub(super) const LABEL: &str = "Statements";
const TITLE: &str = "AR aging";
const OWES_BASIS: &str = "open balance less insurance estimate and awaiting insurance";

#[derive(Default)]
struct Account {
    owes_cents: i64,
    oldest_charge: Option<NaiveDate>,
}

struct Holder {
    name: String,
    patient_id: Option<String>,
}

fn accounts(
    receivables: &[OpenReceivable],
    held: &BTreeSet<String>,
    office_id: Option<&str>,
) -> BTreeMap<String, Account> {
    let mut accounts: BTreeMap<String, Account> = BTreeMap::new();
    for item in receivables
        .iter()
        .filter(|item| in_scope(&item.office_id, held, office_id))
    {
        let account = accounts
            .entry(item.responsible_person_id.clone())
            .or_default();
        account.owes_cents += item.split.patient_cents;
        if item.split.patient_cents > 0 {
            account.oldest_charge = Some(
                account
                    .oldest_charge
                    .map_or(item.aged_from, |oldest| oldest.min(item.aged_from)),
            );
        }
    }
    accounts
}

fn holder(db: &Db, person_id: &str) -> rusqlite::Result<Holder> {
    db.conn().query_row(
        &format!(
            "SELECT person.first_name, person.last_name, \
                    (SELECT patient.id FROM patient WHERE {} = person.id \
                     ORDER BY patient.person_id = person.id DESC, patient.id LIMIT 1) \
             FROM person WHERE person.id = ?1",
            receipts::responsible_person_expr("patient")
        ),
        params![person_id],
        |row| {
            Ok(Holder {
                name: display_name(&row.get::<_, String>(0)?, &row.get::<_, String>(1)?),
                patient_id: row.get(2)?,
            })
        },
    )
}

fn row_of(person_id: &str, account: &Account, holder: Holder) -> Row {
    Row {
        key: holder
            .patient_id
            .clone()
            .unwrap_or_else(|| person_id.to_string()),
        cells: vec![
            Cell::Text(holder.name),
            Cell::Number(account.owes_cents),
            account
                .oldest_charge
                .map_or(Cell::Empty, |date| Cell::Text(date_text(date))),
        ],
        drill: None,
        patient_id: holder.patient_id,
    }
}

fn rows(db: &Db, accounts: BTreeMap<String, Account>) -> Result<Vec<Row>, ReportError> {
    let mut owing: Vec<(String, Account)> = accounts
        .into_iter()
        .filter(|(_, account)| account.owes_cents > 0)
        .collect();
    owing.sort_by(|(left_id, left), (right_id, right)| {
        (left.oldest_charge, left_id).cmp(&(right.oldest_charge, right_id))
    });
    owing
        .iter()
        .map(|(person_id, account)| Ok(row_of(person_id, account, holder(db, person_id)?)))
        .collect()
}

pub(super) fn contributing_patients(
    db: &Db,
    row: &Row,
    through: Option<NaiveDate>,
) -> rusqlite::Result<Vec<String>> {
    let subject = row.patient_id.as_deref().unwrap_or(&row.key);
    let mut statement = db.conn().prepare(&format!(
        "SELECT DISTINCT contributor FROM ( \
             SELECT chart.patient_id AS contributor FROM journal_line line \
             JOIN journal_entry entry ON entry.id = line.entry_id \
             JOIN account ON account.id = line.account_id AND account.role = '{ACCOUNTS_RECEIVABLE}' \
             JOIN chart ON chart.id = line.chart_id AND chart.role = '{OFFICE_CHART_ROLE}' \
             WHERE line.responsible_person_id = COALESCE((SELECT {} FROM patient WHERE id = ?1), ?1) \
               AND (?2 IS NULL OR entry.occurred_on <= ?2) \
             GROUP BY chart.patient_id, line.procedure_id, line.office_id \
             HAVING SUM(line.debit_cents) - SUM(line.credit_cents) <> 0) \
         ORDER BY contributor",
        receipts::responsible_person_expr("patient")
    ))?;
    statement
        .query_map(params![subject, through.map(SqlDate)], |found| found.get(0))?
        .collect()
}

fn columns() -> Vec<Column> {
    [
        ("account", "Account", ColumnKind::Text, None, true),
        (
            "patient_owes",
            "Patient owes",
            ColumnKind::Money,
            Some(OWES_BASIS),
            false,
        ),
        (
            "oldest_charge",
            "Oldest charge",
            ColumnKind::Date,
            None,
            false,
        ),
    ]
    .into_iter()
    .map(|(key, label, kind, basis, phi)| Column {
        key: key.to_string(),
        label: label.to_string(),
        kind,
        basis: basis.map(str::to_string),
        phi,
    })
    .collect()
}

fn definitions() -> Vec<Definition> {
    [
        (
            "Account",
            "The person responsible for the account, one row each. Open Patient on the row opens one of the patients the account covers, and the Ledger card prints the statement.",
        ),
        (
            "Patient owes",
            "What the person owes now: the open amount less what the payers are expected to pay and the expected write-off, the same figure as Patient in the AR aging report and as Amount due now on the statement. Only accounts with more than zero owed are listed. Credit on the account is not taken off.",
        ),
        (
            "Oldest charge",
            "The earliest service date among the charges the person still owes on.",
        ),
    ]
    .into_iter()
    .map(|(term, text)| Definition {
        term: term.to_string(),
        text: text.to_string(),
    })
    .collect()
}

pub(super) fn statement_columns() -> Vec<Column> {
    columns()
}

pub(super) fn statement_rows(
    db: &Db,
    receivables: &[OpenReceivable],
    held: &BTreeSet<String>,
    office_id: Option<&str>,
) -> Result<(Vec<Row>, i64), ReportError> {
    let listed = rows(db, accounts(receivables, held, office_id))?;
    let owed_cents: i64 = listed
        .iter()
        .filter_map(|row| match row.cells.get(1) {
            Some(Cell::Number(cents)) => Some(*cents),
            _ => None,
        })
        .sum();
    Ok((listed, owed_cents))
}

pub(super) fn run(
    db: &Db,
    held: &BTreeSet<String>,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    let receivables = receipts::open_receivables(db)?;
    let (rows, owed_cents) = statement_rows(db, &receivables, held, request.office_id.as_deref())?;
    Ok(Report {
        name: super::ar_aging::NAME.to_string(),
        title: TITLE.to_string(),
        generated_at: db.now_utc(),
        period: None,
        office_id: request.office_id.clone(),
        filters: vec![AppliedFilter {
            name: Filter::GroupBy.name().to_string(),
            value: VIEW.to_string(),
            label: LABEL.to_string(),
        }],
        columns: columns(),
        rows,
        totals: Some(vec![Cell::Empty, Cell::Number(owed_cents), Cell::Empty]),
        totals_drill: None,
        definitions: definitions(),
        drilled: false,
    })
}
