use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use rusqlite::params;

use crate::chart_events::{self, StreamType};
use crate::claims::ClaimState;
use crate::commands::Reader;
use crate::dates::{SqlDate, date_text, parse_instant};
use crate::db::Db;
use crate::journal::{self, EntryState};
use crate::local_time;
use crate::permissions::Permission;
use crate::receipts::{self, ACCOUNTS_RECEIVABLE, OpenReceivable};

use super::ar_aging;
use super::close_history::{self, CoveringClose};
use super::common::office_in_scope;
use super::model::{
    AppliedFilter, Cell, Column, ColumnKind, DefaultPeriod, Definition, Filter, GroupByOption,
    Period, Report, ReportDef, ReportError, ReportGroup, ReportRequest, Row,
};
use super::statements;

pub(super) const NAME: &str = "month_close";
const STATEMENTS_LABEL: &str = "Statements for closed month";
const CREATED_EVENT: &str = "created";
const SUBMITTED_EVENT: &str = "submitted";
const DENIED_EVENT: &str = "denied";
const CARRIER_PAYER: &str = "carrier";

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: 'm',
    title: "Month close",
    group: ReportGroup::Money,
    permission: Permission::ReportFinancial,
    default_period: DefaultPeriod::ThisMonth,
    filters: &[Filter::GroupBy],
    required_filters: &[],
    row_audit_table: Some("patient"),
    group_by: &[GroupByOption {
        value: statements::VIEW,
        label: STATEMENTS_LABEL,
    }],
    run,
};

struct Metric {
    count: i64,
    amount_cents: i64,
}

struct PeriodStatus {
    closed_through: Option<NaiveDate>,
    covering: Option<CoveringClose>,
}

impl PeriodStatus {
    fn is_closed(&self, period_end: NaiveDate) -> bool {
        self.closed_through.is_some_and(|date| date >= period_end)
    }

    fn summary(&self, period_end: NaiveDate) -> String {
        if self.is_closed(period_end) {
            let through = self
                .closed_through
                .map_or_else(|| date_text(period_end), date_text);
            return match &self.covering {
                Some(close) => format!("Closed through {through} by {}", close.closed_by),
                None => format!("Closed through {through}"),
            };
        }
        match self.closed_through {
            Some(through) => format!(
                "Not closed through {} (closed through {})",
                date_text(period_end),
                date_text(through)
            ),
            None => format!("Not closed through {}", date_text(period_end)),
        }
    }
}

fn period_status(db: &Db, period_end: NaiveDate) -> Result<PeriodStatus, ReportError> {
    let practice_id = local_time::the_practice_id(db)?;
    let closed_through = journal::closed_through(db, &practice_id)
        .map_err(|failure| ReportError::Command(failure.into()))?;
    let covering = close_history::covering_close_for_day(db, period_end)?;
    Ok(PeriodStatus {
        closed_through,
        covering,
    })
}

fn claim_events_in_period(
    db: &Db,
    event_type: &str,
    period: &Period,
    held: &BTreeSet<String>,
    office_id: Option<&str>,
) -> Result<Metric, ReportError> {
    let mut statement = db.conn().prepare(
        "SELECT claim.id, claim.fee_cents, \
                (SELECT procedure.office_id FROM claim_line line \
                 JOIN procedure ON procedure.id = line.procedure_id \
                 WHERE line.claim_id = claim.id ORDER BY line.line_number LIMIT 1) \
         FROM claim",
    )?;
    let claims: BTreeMap<String, (i64, String)> = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                (row.get::<_, i64>(1)?, row.get::<_, String>(2)?),
            ))
        })?
        .collect::<rusqlite::Result<BTreeMap<_, _>>>()?;
    let events = chart_events::stream_event_times(db, StreamType::Claim, event_type)?;
    let mut matched = Vec::new();
    for (claim_id, recorded_at) in events {
        let Some(&(fee_cents, ref claim_office_id)) = claims.get(&claim_id) else {
            continue;
        };
        if !office_in_scope(claim_office_id, held, office_id) {
            continue;
        }
        let Some(instant) = parse_instant(&recorded_at) else {
            continue;
        };
        let event_date = local_time::the_practice_date_at(db, instant)?;
        if (period.from..=period.to).contains(&event_date) {
            matched.push((claim_id, fee_cents));
        }
    }
    let unique: BTreeMap<String, i64> = matched.into_iter().collect();
    Ok(Metric {
        count: unique.len() as i64,
        amount_cents: unique.values().sum(),
    })
}

fn claims_paid_in_period(
    db: &Db,
    period: &Period,
    held: &BTreeSet<String>,
    office_id: Option<&str>,
) -> Result<Metric, ReportError> {
    let mut statement = db.conn().prepare(
        "SELECT line.claim_id, line.office_id, line.credit_cents \
         FROM journal_line line \
         JOIN journal_entry entry ON entry.id = line.entry_id AND entry.state = ?1 \
         JOIN account ON account.id = line.account_id AND account.role = ?2 \
         JOIN allocation \
           ON allocation.command_id = entry.command_id \
          AND allocation.procedure_id = line.procedure_id \
          AND allocation.reversed_by_command_id IS NULL \
         JOIN receipt ON receipt.id = allocation.receipt_id AND receipt.payer_kind = ?3 \
         WHERE line.claim_id IS NOT NULL \
           AND line.credit_cents > 0 \
           AND entry.occurred_on BETWEEN ?4 AND ?5",
    )?;
    let rows = statement
        .query_map(
            params![
                EntryState::Standing.as_str(),
                ACCOUNTS_RECEIVABLE,
                CARRIER_PAYER,
                SqlDate(period.from),
                SqlDate(period.to),
            ],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let scoped: Vec<(String, i64)> = rows
        .into_iter()
        .filter(|(_, line_office_id, _)| office_in_scope(line_office_id, held, office_id))
        .map(|(claim_id, _, credit_cents)| (claim_id, credit_cents))
        .collect();
    let claim_ids: BTreeSet<String> = scoped.iter().map(|(id, _)| id.clone()).collect();
    let amount_cents = scoped.iter().map(|(_, cents)| *cents).sum();
    Ok(Metric {
        count: claim_ids.len() as i64,
        amount_cents,
    })
}

fn claim_awaits_settlement(
    status: &str,
    follows_claim_id: Option<&str>,
    next_coverage_id: Option<&str>,
    open_cents: i64,
) -> bool {
    match ClaimState::parse(status) {
        Some(state) if state.awaits_payer() => true,
        Some(ClaimState::Adjudicated) => open_cents > 0 || next_coverage_id.is_some(),
        Some(ClaimState::Created) => follows_claim_id.is_some(),
        _ => false,
    }
}

fn claims_outstanding(
    db: &Db,
    period: &Period,
    receivables: &[OpenReceivable],
    held: &BTreeSet<String>,
    office_id: Option<&str>,
) -> Result<Metric, ReportError> {
    let mut statement = db.conn().prepare(&format!(
        "SELECT claim.id, claim.status, claim.follows_claim_id, claim.next_coverage_id, \
                (SELECT COALESCE(SUM(line.open_cents), 0) FROM claim_line line \
                 WHERE line.claim_id = claim.id), \
                (SELECT procedure.office_id FROM claim_line line \
                 JOIN procedure ON procedure.id = line.procedure_id \
                 WHERE line.claim_id = claim.id ORDER BY line.line_number LIMIT 1), \
                claim.submitted_at \
         FROM claim \
         WHERE claim.status IN ({active})",
        active = ClaimState::sql_list(ClaimState::is_active),
    ))?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, Option<String>>(6)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut ids = Vec::new();
    for (
        claim_id,
        status,
        follows_claim_id,
        next_coverage_id,
        open_cents,
        claim_office_id,
        submitted_at,
    ) in rows
    {
        if !office_in_scope(&claim_office_id, held, office_id)
            || !claim_awaits_settlement(
                &status,
                follows_claim_id.as_deref(),
                next_coverage_id.as_deref(),
                open_cents,
            )
        {
            continue;
        }
        let recorded_at = match submitted_at {
            Some(time) => Some(time),
            None => {
                chart_events::first_event_time(db, StreamType::Claim, &claim_id, CREATED_EVENT)?
            }
        };
        let Some(instant) = recorded_at.as_deref().and_then(parse_instant) else {
            continue;
        };
        if local_time::the_practice_date_at(db, instant)? <= period.to {
            ids.push(claim_id);
        }
    }
    let outstanding_ids: BTreeSet<String> = ids.into_iter().collect();
    let amount_cents = receivables
        .iter()
        .filter(|item| office_in_scope(&item.office_id, held, office_id))
        .filter(|item| {
            item.claim_id
                .as_deref()
                .is_some_and(|id| outstanding_ids.contains(id))
        })
        .map(|item| item.split.insurance_cents)
        .sum();
    Ok(Metric {
        count: outstanding_ids.len() as i64,
        amount_cents,
    })
}

fn summary_columns() -> Vec<Column> {
    [
        ("item", "Item", ColumnKind::Text),
        ("count", "Count", ColumnKind::Count),
        ("amount", "Amount", ColumnKind::Money),
        ("details", "Details", ColumnKind::Text),
    ]
    .into_iter()
    .map(|(key, label, kind)| Column {
        key: key.to_string(),
        label: label.to_string(),
        kind,
        basis: None,
        phi: false,
    })
    .collect()
}

fn summary_definitions() -> Vec<Definition> {
    [
        (
            "Claims submitted",
            "Distinct claims whose submitted event falls in the period, with their total billed fee.",
        ),
        (
            "Claims paid",
            "Distinct claims with standing carrier payments allocated in the period, with total carrier dollars posted.",
        ),
        (
            "Claims denied",
            "Distinct claims whose denied event falls in the period, with their total billed fee.",
        ),
        (
            "Claims still outstanding",
            "Active claims dated on or before the end of the period that still await payer settlement (submitted, acknowledged, rejected, denied until closed, adjudicated with open balance, or secondary follow-up), with their awaiting-insurance balance.",
        ),
        (
            "Insurance AR (aging tie-out)",
            "Total insurance receivable from the same open-receivables split as the AR aging report (awaiting insurance on open claims plus insurer estimates on unsubmitted charges).",
        ),
        (
            "Statements for closed month",
            "Filter by Group by -> Statements for closed month (f g s) after closing the books through the end of the period to list guarantor accounts owing as of the closed month-end.",
        ),
    ]
    .into_iter()
    .map(|(term, text)| Definition {
        term: term.to_string(),
        text: text.to_string(),
    })
    .collect()
}

fn run_statements(
    db: &Db,
    held: &BTreeSet<String>,
    request: &ReportRequest,
    period: Period,
) -> Result<Report, ReportError> {
    let status = period_status(db, period.to)?;
    let filter = AppliedFilter {
        name: Filter::GroupBy.name().to_string(),
        value: statements::VIEW.to_string(),
        label: STATEMENTS_LABEL.to_string(),
    };
    if !status.is_closed(period.to) {
        return Ok(Report {
            name: NAME.to_string(),
            title: DEF.title.to_string(),
            generated_at: db.now_utc(),
            period: Some(period.clone()),
            office_id: request.office_id.clone(),
            filters: vec![filter],
            columns: statements::statement_columns(),
            rows: Vec::new(),
            totals: None,
            totals_drill: None,
            definitions: vec![Definition {
                term: "Period not closed".to_string(),
                text: format!(
                    "{}. Close the books through {} before generating statements from this closed period.",
                    status.summary(period.to),
                    date_text(period.to),
                ),
            }],
            drilled: false,
        });
    }
    let receivables = receipts::open_receivables_through(db, Some(period.to))?;
    let (rows, owed_cents) =
        statements::statement_rows(db, &receivables, held, request.office_id.as_deref())?;
    Ok(Report {
        name: NAME.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period: Some(period.clone()),
        office_id: request.office_id.clone(),
        filters: vec![filter],
        columns: statements::statement_columns(),
        rows,
        totals: Some(vec![Cell::Empty, Cell::Number(owed_cents), Cell::Empty]),
        totals_drill: None,
        definitions: vec![
            Definition {
                term: "Closed period".to_string(),
                text: format!(
                    "{}. Balances include entries posted on or before {}.",
                    status.summary(period.to),
                    date_text(period.to),
                ),
            },
            Definition {
                term: "Account".to_string(),
                text: "One row per guarantor account owing more than $0.00 as of the closed period end. Press o to open the patient, then open the Ledger card and press f to print the family statement for the closed period.".to_string(),
            },
        ],
        drilled: false,
    })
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
    match request.group_by.as_deref() {
        None => {}
        Some(statements::VIEW) => return run_statements(db, held, request, period),
        Some(_) => return Err(ReportError::Invalid(Filter::GroupBy.name())),
    }
    let office_id = request.office_id.as_deref();
    let status = period_status(db, period.to)?;
    let submitted = claim_events_in_period(db, SUBMITTED_EVENT, &period, held, office_id)?;
    let paid = claims_paid_in_period(db, &period, held, office_id)?;
    let denied = claim_events_in_period(db, DENIED_EVENT, &period, held, office_id)?;
    let receivables = receipts::open_receivables(db)?;
    let outstanding = claims_outstanding(db, &period, &receivables, held, office_id)?;
    let insurance_ar = ar_aging::insurance_ar_cents(&receivables, held, office_id);
    let rows = vec![
        Row {
            key: "period_status".to_string(),
            cells: vec![
                Cell::Text("Period status".to_string()),
                Cell::Empty,
                Cell::Empty,
                Cell::Text(status.summary(period.to)),
            ],
            drill: None,
            patient_id: None,
        },
        Row {
            key: "claims_submitted".to_string(),
            cells: vec![
                Cell::Text("Claims submitted".to_string()),
                Cell::Number(submitted.count),
                Cell::Number(submitted.amount_cents),
                Cell::Text("Billed on claims submitted in period".to_string()),
            ],
            drill: None,
            patient_id: None,
        },
        Row {
            key: "claims_paid".to_string(),
            cells: vec![
                Cell::Text("Claims paid".to_string()),
                Cell::Number(paid.count),
                Cell::Number(paid.amount_cents),
                Cell::Text("Standing carrier payments posted in period".to_string()),
            ],
            drill: None,
            patient_id: None,
        },
        Row {
            key: "claims_denied".to_string(),
            cells: vec![
                Cell::Text("Claims denied".to_string()),
                Cell::Number(denied.count),
                Cell::Number(denied.amount_cents),
                Cell::Text("Billed on claims denied in period".to_string()),
            ],
            drill: None,
            patient_id: None,
        },
        Row {
            key: "claims_outstanding".to_string(),
            cells: vec![
                Cell::Text("Claims still outstanding".to_string()),
                Cell::Number(outstanding.count),
                Cell::Number(outstanding.amount_cents),
                Cell::Text("Active claims awaiting payer settlement".to_string()),
            ],
            drill: None,
            patient_id: None,
        },
        Row {
            key: "insurance_ar".to_string(),
            cells: vec![
                Cell::Text("Insurance AR (aging tie-out)".to_string()),
                Cell::Empty,
                Cell::Number(insurance_ar),
                Cell::Text("Ties to AR aging Insurance total".to_string()),
            ],
            drill: None,
            patient_id: None,
        },
    ];
    Ok(Report {
        name: NAME.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period: Some(period),
        office_id: request.office_id.clone(),
        filters: Vec::new(),
        columns: summary_columns(),
        rows,
        totals: None,
        totals_drill: None,
        definitions: summary_definitions(),
        drilled: false,
    })
}
