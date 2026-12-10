use std::collections::BTreeSet;

use rusqlite::params;

use crate::commands::Reader;
use crate::dates::SqlDate;
use crate::db::Db;
use crate::journal::{self, EntryState};
use crate::local_time;
use crate::permissions::Permission;

use super::ar_aging::in_scope;
use super::model::{
    AppliedFilter, Cell, Column, ColumnKind, DefaultPeriod, Definition, Filter, GroupByOption,
    Period, Report, ReportDef, ReportError, ReportGroup, ReportRequest, Row,
};

pub(super) const NAME: &str = "accounting_summary";

const ROLE_ORDER: [&str; 11] = [
    "accounts_receivable",
    "undeposited_funds",
    "bank",
    "production",
    "fee_income",
    "contractual_write_off",
    "discount",
    "sales_tax_payable",
    "patient_credit",
    "unapplied_payer_funds",
    "opening_balance_equity",
];

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: 'C',
    title: "Accounting summary",
    group: ReportGroup::Money,
    permission: Permission::ReportFinancial,
    default_period: DefaultPeriod::LastMonth,
    filters: &[Filter::GroupBy],
    required_filters: &[],
    row_audit_table: None,
    group_by: &[
        GroupByOption {
            value: "account",
            label: "Consolidated",
        },
        GroupByOption {
            value: "office",
            label: "By location",
        },
    ],
    run,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Grouping {
    Account,
    Office,
}

impl Grouping {
    fn parse(raw: Option<&str>) -> Result<Self, ReportError> {
        match raw {
            None | Some("account") => Ok(Self::Account),
            Some("office") => Ok(Self::Office),
            Some(_) => Err(ReportError::Invalid("group_by")),
        }
    }
}

struct AccountRow {
    id: String,
    role: String,
    name: String,
    debit_cents: i64,
    credit_cents: i64,
}

struct ActivityLine {
    account_id: String,
    role: String,
    name: String,
    office_id: String,
    debit_cents: i64,
    credit_cents: i64,
}

fn basis_for_role(role: &str) -> &'static str {
    match role {
        "production" | "contractual_write_off" | "discount" => "Accrual",
        "fee_income" => "Cash",
        _ => "Balance sheet",
    }
}

fn role_rank(role: &str) -> usize {
    ROLE_ORDER
        .iter()
        .position(|known| *known == role)
        .unwrap_or(ROLE_ORDER.len())
}

fn period_status_label(
    db: &Db,
    practice_id: &str,
    period: &Period,
) -> Result<&'static str, ReportError> {
    let closed_through = journal::closed_through(db, practice_id)
        .map_err(|failure| ReportError::Command(failure.into()))?;
    if closed_through.is_some_and(|date| date >= period.to) {
        Ok("Closed")
    } else {
        Ok("Open")
    }
}

fn practice_accounts(db: &Db, practice_id: &str) -> Result<Vec<AccountRow>, ReportError> {
    let mut statement = db
        .conn()
        .prepare("SELECT id, role, name FROM account WHERE practice_id = ?1")?;
    let mut accounts = statement
        .query_map([practice_id], |row| {
            Ok(AccountRow {
                id: row.get(0)?,
                role: row.get(1)?,
                name: row.get(2)?,
                debit_cents: 0,
                credit_cents: 0,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    accounts.sort_by(|left, right| {
        role_rank(&left.role)
            .cmp(&role_rank(&right.role))
            .then_with(|| left.id.cmp(&right.id))
    });
    Ok(accounts)
}

fn scoped_offices(
    db: &Db,
    practice_id: &str,
    held: &BTreeSet<String>,
    requested_office_id: Option<&str>,
) -> Result<Vec<(String, String)>, ReportError> {
    let mut statement = db
        .conn()
        .prepare("SELECT id, name FROM office WHERE practice_id = ?1 ORDER BY name, id")?;
    let offices = statement
        .query_map([practice_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(offices
        .into_iter()
        .filter(|(id, _)| in_scope(id, held, requested_office_id))
        .collect())
}

fn activity_lines(
    db: &Db,
    practice_id: &str,
    period: &Period,
    held: &BTreeSet<String>,
    requested_office_id: Option<&str>,
) -> Result<Vec<ActivityLine>, ReportError> {
    let mut statement = db.conn().prepare(
        "SELECT account.id, account.role, account.name, line.office_id,
                COALESCE(SUM(line.debit_cents), 0),
                COALESCE(SUM(line.credit_cents), 0)
         FROM journal_line line
         JOIN journal_entry entry ON entry.id = line.entry_id
         JOIN account ON account.id = line.account_id
         WHERE entry.practice_id = ?1
           AND entry.state = ?2
           AND entry.occurred_on BETWEEN ?3 AND ?4
         GROUP BY account.id, account.role, account.name, line.office_id",
    )?;
    let rows = statement
        .query_map(
            params![
                practice_id,
                EntryState::Standing.as_str(),
                SqlDate(period.from),
                SqlDate(period.to),
            ],
            |row| {
                Ok(ActivityLine {
                    account_id: row.get(0)?,
                    role: row.get(1)?,
                    name: row.get(2)?,
                    office_id: row.get(3)?,
                    debit_cents: row.get(4)?,
                    credit_cents: row.get(5)?,
                })
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows
        .into_iter()
        .filter(|line| in_scope(&line.office_id, held, requested_office_id))
        .collect())
}

fn run(
    db: &Db,
    _reader: &Reader,
    held: &BTreeSet<String>,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    let grouping = Grouping::parse(request.group_by.as_deref())?;
    let period = request
        .resolve_period(db, DEF.default_period)?
        .ok_or(ReportError::InvalidDate)?;
    let practice_id = local_time::the_practice_id(db)?;
    let status_label = period_status_label(db, &practice_id, &period)?;
    let offices = scoped_offices(db, &practice_id, held, request.office_id.as_deref())?;
    let lines = activity_lines(
        db,
        &practice_id,
        &period,
        held,
        request.office_id.as_deref(),
    )?;

    let (columns, rows, total_debits, total_credits) = match grouping {
        Grouping::Account => build_consolidated(db, &practice_id, &offices, &lines, status_label)?,
        Grouping::Office => build_by_office(&offices, &lines, status_label),
    };

    let totals = if rows.is_empty() {
        None
    } else {
        Some(totals_row(grouping, total_debits, total_credits))
    };

    Ok(Report {
        name: NAME.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period: Some(period),
        office_id: request.office_id.clone(),
        filters: applied_filters(request),
        columns,
        rows,
        totals,
        totals_drill: None,
        definitions: definitions(),
        drilled: false,
    })
}

fn build_consolidated(
    db: &Db,
    practice_id: &str,
    offices: &[(String, String)],
    lines: &[ActivityLine],
    status_label: &str,
) -> Result<(Vec<Column>, Vec<Row>, i64, i64), ReportError> {
    let columns = consolidated_columns();
    if offices.is_empty() {
        return Ok((columns, Vec::new(), 0, 0));
    }
    let mut accounts = practice_accounts(db, practice_id)?;
    for line in lines {
        if let Some(account) = accounts.iter_mut().find(|item| item.id == line.account_id) {
            account.debit_cents += line.debit_cents;
            account.credit_cents += line.credit_cents;
        }
    }
    let mut total_debits = 0_i64;
    let mut total_credits = 0_i64;
    let mut rows = Vec::with_capacity(accounts.len());
    for account in accounts {
        total_debits += account.debit_cents;
        total_credits += account.credit_cents;
        let net_activity = account.debit_cents - account.credit_cents;
        let basis = basis_for_role(&account.role).to_string();
        rows.push(Row {
            key: account.role.clone(),
            cells: vec![
                Cell::Text(account.name),
                Cell::Text(account.role),
                Cell::Text(basis),
                Cell::Text(status_label.to_string()),
                Cell::Number(account.debit_cents),
                Cell::Number(account.credit_cents),
                Cell::Number(net_activity),
            ],
            drill: None,
            patient_id: None,
        });
    }
    Ok((columns, rows, total_debits, total_credits))
}

fn build_by_office(
    offices: &[(String, String)],
    lines: &[ActivityLine],
    status_label: &str,
) -> (Vec<Column>, Vec<Row>, i64, i64) {
    let columns = office_columns();
    let mut sorted_lines: Vec<&ActivityLine> = lines.iter().collect();
    sorted_lines.sort_by(|left, right| {
        let left_office = offices
            .iter()
            .position(|(id, _)| id == &left.office_id)
            .unwrap_or(offices.len());
        let right_office = offices
            .iter()
            .position(|(id, _)| id == &right.office_id)
            .unwrap_or(offices.len());
        left_office
            .cmp(&right_office)
            .then_with(|| role_rank(&left.role).cmp(&role_rank(&right.role)))
            .then_with(|| left.account_id.cmp(&right.account_id))
    });

    let mut total_debits = 0_i64;
    let mut total_credits = 0_i64;
    let mut rows = Vec::with_capacity(sorted_lines.len());
    for line in sorted_lines {
        if line.debit_cents == 0 && line.credit_cents == 0 {
            continue;
        }
        let office_name = offices
            .iter()
            .find(|(id, _)| id == &line.office_id)
            .map(|(_, name)| name.clone())
            .unwrap_or_else(|| line.office_id.clone());
        total_debits += line.debit_cents;
        total_credits += line.credit_cents;
        let net_activity = line.debit_cents - line.credit_cents;
        rows.push(Row {
            key: format!("{}:{}", line.office_id, line.role),
            cells: vec![
                Cell::Text(office_name),
                Cell::Text(line.name.clone()),
                Cell::Text(line.role.clone()),
                Cell::Text(basis_for_role(&line.role).to_string()),
                Cell::Text(status_label.to_string()),
                Cell::Number(line.debit_cents),
                Cell::Number(line.credit_cents),
                Cell::Number(net_activity),
            ],
            drill: None,
            patient_id: None,
        });
    }
    (columns, rows, total_debits, total_credits)
}

fn consolidated_columns() -> Vec<Column> {
    vec![
        text_col("account", "Account"),
        text_col("role", "Role"),
        text_col("basis", "Basis"),
        text_col("period_status", "Period status"),
        money_col("debits", "Debits", "sum of standing debit lines"),
        money_col("credits", "Credits", "sum of standing credit lines"),
        money_col("net_activity", "Net activity", "debits minus credits"),
    ]
}

fn office_columns() -> Vec<Column> {
    vec![
        text_col("office", "Location"),
        text_col("account", "Account"),
        text_col("role", "Role"),
        text_col("basis", "Basis"),
        text_col("period_status", "Period status"),
        money_col("debits", "Debits", "sum of standing debit lines"),
        money_col("credits", "Credits", "sum of standing credit lines"),
        money_col("net_activity", "Net activity", "debits minus credits"),
    ]
}

fn text_col(key: &str, label: &str) -> Column {
    Column {
        key: key.to_string(),
        label: label.to_string(),
        kind: ColumnKind::Text,
        basis: None,
        phi: false,
    }
}

fn money_col(key: &str, label: &str, basis: &str) -> Column {
    Column {
        key: key.to_string(),
        label: label.to_string(),
        kind: ColumnKind::Money,
        basis: Some(basis.to_string()),
        phi: false,
    }
}

fn totals_row(grouping: Grouping, total_debits: i64, total_credits: i64) -> Vec<Cell> {
    let net = total_debits - total_credits;
    match grouping {
        Grouping::Account => vec![
            Cell::Text("Total".to_string()),
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Number(total_debits),
            Cell::Number(total_credits),
            Cell::Number(net),
        ],
        Grouping::Office => vec![
            Cell::Text("Total".to_string()),
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Number(total_debits),
            Cell::Number(total_credits),
            Cell::Number(net),
        ],
    }
}

fn applied_filters(request: &ReportRequest) -> Vec<AppliedFilter> {
    request
        .group_by
        .iter()
        .map(|value| AppliedFilter {
            name: Filter::GroupBy.name().to_string(),
            value: value.clone(),
            label: DEF
                .group_by
                .iter()
                .find(|option| option.value == value)
                .map(|option| option.label.to_string())
                .unwrap_or_else(|| format!("By {value}")),
        })
        .collect()
}

fn definitions() -> Vec<Definition> {
    vec![
        Definition {
            term: "Basis".to_string(),
            text: "Accrual accounts reflect earned production and adjustments; Cash reflects fee income; Balance sheet reflects asset, liability, credit, and equity movements.".to_string(),
        },
        Definition {
            term: "Period status".to_string(),
            text: "Closed when the practice period close covers the full requested date range; Open otherwise.".to_string(),
        },
        Definition {
            term: "Net activity".to_string(),
            text: "Debits minus credits across standing journal entries in the period. Across a balanced scope, total debits equal total credits and net activity totals $0.00.".to_string(),
        },
    ]
}
