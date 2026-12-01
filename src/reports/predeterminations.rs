use std::cmp::Ordering;
use std::collections::BTreeSet;

use chrono::{NaiveDate, NaiveDateTime};

use crate::commands::Reader;
use crate::dates::{SqlDate, SqlInstant, date_text};
use crate::db::Db;
use crate::local_time;
use crate::permissions::Permission;

use super::model::{
    AppliedFilter, Cell, Column, ColumnKind, DefaultPeriod, Definition, Filter, GroupByOption,
    Report, ReportDef, ReportError, ReportGroup, ReportRequest, Row,
};

const NAME: &str = "predeterminations";
const EXCEPTIONS: &str = "exceptions";
const EXCEPTIONS_LABEL: &str = "Exceptions";
const DEFAULT_TURNAROUND_DAYS: i64 = 30;
const AMOUNT_BASIS: &str = "submitted predetermination fees";
const PLANNED_TOTAL_BASIS: &str = "planned treatment fees booked without an unexpired approval";
const THRESHOLD_BASIS: &str = "practice predetermination threshold at booking time";
const PAST_TURNAROUND: &str = "Past turnaround";
const PENDING: &str = "Pending";
const OUTSTANDING_TEXT: &str = "A predetermination request with no recorded payer response yet.";
const DAYS_OUTSTANDING_TEXT: &str =
    "Whole days from the sent date to today at the patient's home office.";
const TURNAROUND_TEXT: &str =
    "The plan's configured predetermination turnaround in days, or 30 days when none is set.";
const STATUS_TEXT: &str =
    "Past turnaround when days outstanding exceeds the plan's turnaround; otherwise Pending.";
const EXCEPTION_TEXT: &str =
    "An appointment booked with a manager override above the practice predetermination threshold.";
const EXCEPTION_TOTAL_TEXT: &str =
    "Sum of unapproved planned treatment fees checked when the override was recorded.";
const EXCEPTION_THRESHOLD_TEXT: &str =
    "The practice's predetermination threshold at the time of booking.";

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: 'q',
    title: "Predeterminations",
    group: ReportGroup::Worklist,
    permission: Permission::ClaimView,
    default_period: DefaultPeriod::None,
    filters: &[Filter::GroupBy],
    required_filters: &[],
    row_audit_table: Some("predetermination_request"),
    group_by: &[GroupByOption {
        value: EXCEPTIONS,
        label: EXCEPTIONS_LABEL,
    }],
    run,
};

struct OutstandingRequest {
    request_id: String,
    patient_id: String,
    patient: String,
    payer: String,
    plan: String,
    sent_on: NaiveDate,
    submitted_cents: i64,
    turnaround_days: i64,
    office_id: String,
    days_outstanding: i64,
}

impl OutstandingRequest {
    fn past_turnaround(&self) -> bool {
        self.days_outstanding > self.turnaround_days
    }

    fn status(&self) -> &'static str {
        if self.past_turnaround() {
            PAST_TURNAROUND
        } else {
            PENDING
        }
    }
}

fn outstanding_requests(db: &Db) -> rusqlite::Result<Vec<OutstandingRequest>> {
    let mut statement = db.conn().prepare(
        "SELECT req.id, chart.patient_id, person.last_name || ', ' || person.first_name, \
                carrier.name, plan.name, req.sent_on, req.submitted_cents, \
                COALESCE(plan.predetermination_turnaround_days, ?1), patient.home_office_id \
         FROM predetermination_request req \
         JOIN chart ON chart.id = req.chart_id \
         JOIN patient ON patient.id = chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         JOIN insurance_plan plan ON plan.id = req.insurance_plan_id \
         JOIN carrier ON carrier.id = plan.carrier_id \
         WHERE NOT EXISTS ( \
             SELECT 1 FROM predetermination response \
             WHERE response.request_id = req.id)",
    )?;
    statement
        .query_map([DEFAULT_TURNAROUND_DAYS], |row| {
            let sent_on: SqlDate = row.get(5)?;
            Ok(OutstandingRequest {
                request_id: row.get(0)?,
                patient_id: row.get(1)?,
                patient: row.get(2)?,
                payer: row.get(3)?,
                plan: row.get(4)?,
                sent_on: sent_on.0,
                submitted_cents: row.get(6)?,
                turnaround_days: row.get(7)?,
                office_id: row.get(8)?,
                days_outstanding: 0,
            })
        })?
        .collect()
}

fn visible(entry: &OutstandingRequest, held: &BTreeSet<String>, office_id: Option<&str>) -> bool {
    held.contains(&entry.office_id)
        && office_id.is_none_or(|office_id| entry.office_id == office_id)
}

fn age(db: &Db, entry: &mut OutstandingRequest) -> Result<(), ReportError> {
    let today = local_time::local_today(db, &entry.office_id)?;
    entry.days_outstanding = (today - entry.sent_on).num_days();
    Ok(())
}

fn by_urgency(left: &OutstandingRequest, right: &OutstandingRequest) -> Ordering {
    right
        .past_turnaround()
        .cmp(&left.past_turnaround())
        .then_with(|| right.days_outstanding.cmp(&left.days_outstanding))
        .then_with(|| left.sent_on.cmp(&right.sent_on))
        .then_with(|| left.request_id.cmp(&right.request_id))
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

fn text_column(key: &str, label: &str, phi: bool) -> Column {
    column(key, label, ColumnKind::Text, None, phi)
}

fn columns() -> Vec<Column> {
    vec![
        text_column("patient", "Patient", true),
        text_column("payer", "Payer", false),
        text_column("plan", "Plan", false),
        column("sent", "Sent", ColumnKind::Date, None, false),
        column(
            "days_outstanding",
            "Days outstanding",
            ColumnKind::Count,
            None,
            false,
        ),
        column("turnaround", "Turnaround", ColumnKind::Count, None, false),
        column(
            "amount",
            "Amount",
            ColumnKind::Money,
            Some(AMOUNT_BASIS),
            false,
        ),
        text_column("status", "Status", false),
    ]
}

fn row(entry: OutstandingRequest) -> Row {
    let status = entry.status().to_string();
    Row {
        key: entry.request_id,
        cells: vec![
            Cell::Text(entry.patient),
            Cell::Text(entry.payer),
            Cell::Text(entry.plan),
            Cell::Text(date_text(entry.sent_on)),
            Cell::Number(entry.days_outstanding),
            Cell::Number(entry.turnaround_days),
            Cell::Number(entry.submitted_cents),
            Cell::Text(status),
        ],
        drill: None,
        patient_id: Some(entry.patient_id),
    }
}

fn totals(entries: &[OutstandingRequest]) -> Vec<Cell> {
    let amount_cents = entries.iter().map(|entry| entry.submitted_cents).sum();
    vec![
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
        Cell::Number(amount_cents),
        Cell::Empty,
    ]
}

fn definitions() -> Vec<Definition> {
    [
        ("Outstanding", OUTSTANDING_TEXT),
        ("Days outstanding", DAYS_OUTSTANDING_TEXT),
        ("Turnaround", TURNAROUND_TEXT),
        ("Status", STATUS_TEXT),
    ]
    .into_iter()
    .map(|(term, text)| Definition {
        term: term.to_string(),
        text: text.to_string(),
    })
    .collect()
}

struct OverrideEntry {
    id: String,
    patient_id: String,
    patient: String,
    office_id: String,
    occurred_at: NaiveDateTime,
    booked_on: NaiveDate,
    planned_total_cents: i64,
    threshold_cents: i64,
    reason: String,
    authorized_by: String,
}

fn override_entries(db: &Db) -> rusqlite::Result<Vec<OverrideEntry>> {
    let mut statement = db.conn().prepare(
        "SELECT o.id, c.patient_id, per.last_name || ', ' || per.first_name, \
                a.office_id, o.occurred_at, o.planned_total_cents, o.threshold_cents, \
                o.reason, u.name \
         FROM predetermination_override o \
         JOIN appointment a ON a.id = o.appointment_id \
         JOIN chart c ON c.id = o.chart_id \
         JOIN patient p ON p.id = c.patient_id \
         JOIN person per ON per.id = p.person_id \
         JOIN user u ON u.id = o.authorized_by \
         ORDER BY o.occurred_at DESC, o.id DESC",
    )?;
    statement
        .query_map([], |row| {
            let occurred_at: SqlInstant = row.get(4)?;
            Ok(OverrideEntry {
                id: row.get(0)?,
                patient_id: row.get(1)?,
                patient: row.get(2)?,
                office_id: row.get(3)?,
                occurred_at: occurred_at.0,
                booked_on: occurred_at.0.date(),
                planned_total_cents: row.get(5)?,
                threshold_cents: row.get(6)?,
                reason: row.get(7)?,
                authorized_by: row.get(8)?,
            })
        })?
        .collect()
}

fn exception_columns() -> Vec<Column> {
    vec![
        text_column("patient", "Patient", true),
        column("booked_on", "Date booked", ColumnKind::Date, None, false),
        column(
            "planned_total",
            "Planned total",
            ColumnKind::Money,
            Some(PLANNED_TOTAL_BASIS),
            false,
        ),
        column(
            "threshold",
            "Threshold",
            ColumnKind::Money,
            Some(THRESHOLD_BASIS),
            false,
        ),
        text_column("reason", "Override reason", false),
        text_column("authorized_by", "Authorized by", false),
    ]
}

fn exception_row(entry: OverrideEntry) -> Row {
    Row {
        key: entry.id,
        cells: vec![
            Cell::Text(entry.patient),
            Cell::Text(date_text(entry.booked_on)),
            Cell::Number(entry.planned_total_cents),
            Cell::Number(entry.threshold_cents),
            Cell::Text(entry.reason),
            Cell::Text(entry.authorized_by),
        ],
        drill: None,
        patient_id: Some(entry.patient_id),
    }
}

fn exception_totals(entries: &[OverrideEntry]) -> Vec<Cell> {
    let total_planned: i64 = entries.iter().map(|entry| entry.planned_total_cents).sum();
    vec![
        Cell::Empty,
        Cell::Empty,
        Cell::Number(total_planned),
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
    ]
}

fn exception_definitions() -> Vec<Definition> {
    [
        ("Exception", EXCEPTION_TEXT),
        ("Planned total", EXCEPTION_TOTAL_TEXT),
        ("Threshold", EXCEPTION_THRESHOLD_TEXT),
    ]
    .into_iter()
    .map(|(term, text)| Definition {
        term: term.to_string(),
        text: text.to_string(),
    })
    .collect()
}

fn run_exceptions(
    db: &Db,
    held: &BTreeSet<String>,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    let mut entries = override_entries(db)?;
    entries.retain(|entry| {
        held.contains(&entry.office_id)
            && request
                .office_id
                .as_deref()
                .is_none_or(|office_id| entry.office_id == office_id)
    });
    for entry in &mut entries {
        entry.booked_on = local_time::local_date_at(db, &entry.office_id, entry.occurred_at)?;
    }
    let totals = exception_totals(&entries);
    Ok(Report {
        name: NAME.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period: None,
        office_id: request.office_id.clone(),
        filters: vec![AppliedFilter {
            name: Filter::GroupBy.name().to_string(),
            value: EXCEPTIONS.to_string(),
            label: EXCEPTIONS_LABEL.to_string(),
        }],
        columns: exception_columns(),
        rows: entries.into_iter().map(exception_row).collect(),
        totals: Some(totals),
        totals_drill: None,
        definitions: exception_definitions(),
        drilled: false,
    })
}

fn run(
    db: &Db,
    _reader: &Reader,
    held: &BTreeSet<String>,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    if request.drill.is_some() {
        return Err(ReportError::Invalid("drill"));
    }
    match request.group_by.as_deref() {
        None => {}
        Some(EXCEPTIONS) => return run_exceptions(db, held, request),
        Some(_) => return Err(ReportError::Invalid(Filter::GroupBy.name())),
    }
    let mut entries = outstanding_requests(db)?;
    entries.retain(|entry| visible(entry, held, request.office_id.as_deref()));
    for entry in &mut entries {
        age(db, entry)?;
    }
    entries.sort_by(by_urgency);
    let totals = totals(&entries);
    Ok(Report {
        name: NAME.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period: None,
        office_id: request.office_id.clone(),
        filters: Vec::new(),
        columns: columns(),
        rows: entries.into_iter().map(row).collect(),
        totals: Some(totals),
        totals_drill: None,
        definitions: definitions(),
        drilled: false,
    })
}
