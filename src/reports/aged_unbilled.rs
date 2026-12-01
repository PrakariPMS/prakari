use std::cmp::Ordering;
use std::collections::BTreeSet;

use chrono::NaiveDate;

use crate::claims::ClaimState;
use crate::clinical::procedure_lifecycle::ProcedureState;
use crate::commands::Reader;
use crate::dates::{SqlDate, date_text};
use crate::db::Db;
use crate::local_time;
use crate::permissions::Permission;

use super::model::{
    Cell, Column, ColumnKind, DefaultPeriod, Definition, Report, ReportDef, ReportError,
    ReportGroup, ReportRequest, Row,
};

const NAME: &str = "aged_unbilled";
const FEE_BASIS: &str = "the procedure's fee";
const LISTED: &str = "A completed procedure with a fee above zero, on a chart with coverage in effect on the service date, the primary when several are, and on no claim that was submitted and not discarded, so a draft claim leaves it listed.";
const DAYS_OLD_TEXT: &str = "Days from the service date to today at the procedure's office, the same count the filing-limit warning uses.";
const DAYS_LEFT_TEXT: &str = "The plan's filing limit less days old. Zero is the last day; below zero the claim needs an override with a reason to submit";

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: 'b',
    title: "Aged unbilled",
    group: ReportGroup::Worklist,
    permission: Permission::ClaimView,
    default_period: DefaultPeriod::None,
    filters: &[],
    required_filters: &[],
    row_audit_table: Some("procedure"),
    group_by: &[],
    run,
};

struct Procedure {
    procedure_id: String,
    patient_id: String,
    patient: String,
    service_date: NaiveDate,
    code: String,
    fee_cents: i64,
    carrier: String,
    plan: String,
    filing_limit_days: Option<i64>,
    office_id: String,
    days_old: i64,
    days_left: Option<i64>,
}

fn procedures(db: &Db) -> rusqlite::Result<Vec<Procedure>> {
    let mut statement = db.conn().prepare(&format!(
        "SELECT procedure.id, chart.patient_id, person.last_name || ', ' || person.first_name, \
                procedure.service_date, code.code, procedure.fee_cents, \
                carrier.name, plan.name, plan.filing_limit_days, procedure.office_id \
         FROM procedure \
         JOIN chart ON chart.id = procedure.chart_id \
         JOIN patient ON patient.id = chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         JOIN procedurecode code ON code.id = procedure.procedure_code_id \
         JOIN coverage ON coverage.id = ( \
             SELECT chosen.id FROM coverage chosen \
             WHERE chosen.chart_id = procedure.chart_id \
               AND chosen.effective_from <= procedure.service_date \
               AND (chosen.effective_to IS NULL OR procedure.service_date < chosen.effective_to) \
             ORDER BY CASE chosen.ordinal WHEN 'primary' THEN 0 ELSE 1 END, chosen.id \
             LIMIT 1) \
         JOIN insurance_plan plan ON plan.id = coverage.insurance_plan_id \
         JOIN carrier ON carrier.id = plan.carrier_id \
         WHERE procedure.status = '{completed}' \
           AND procedure.fee_cents > 0 \
           AND NOT EXISTS ( \
             SELECT 1 FROM claim_line line \
             JOIN claim ON claim.id = line.claim_id \
             WHERE line.procedure_id = procedure.id \
               AND claim.submitted_at IS NOT NULL \
               AND claim.status <> '{discarded}')",
        completed = ProcedureState::Completed.as_str(),
        discarded = ClaimState::Discarded.as_str(),
    ))?;
    statement
        .query_map([], |row| {
            let service_date: SqlDate = row.get(3)?;
            Ok(Procedure {
                procedure_id: row.get(0)?,
                patient_id: row.get(1)?,
                patient: row.get(2)?,
                service_date: service_date.0,
                code: row.get(4)?,
                fee_cents: row.get(5)?,
                carrier: row.get(6)?,
                plan: row.get(7)?,
                filing_limit_days: row.get(8)?,
                office_id: row.get(9)?,
                days_old: 0,
                days_left: None,
            })
        })?
        .collect()
}

pub(crate) struct Unbilled {
    pub(crate) procedure_id: String,
    pub(crate) office_id: String,
    pub(crate) fee_cents: i64,
}

pub(crate) fn unbilled_through(db: &Db, through: NaiveDate) -> rusqlite::Result<Vec<Unbilled>> {
    Ok(procedures(db)?
        .into_iter()
        .filter(|procedure| procedure.service_date <= through)
        .map(|procedure| Unbilled {
            procedure_id: procedure.procedure_id,
            office_id: procedure.office_id,
            fee_cents: procedure.fee_cents,
        })
        .collect())
}

fn visible(procedure: &Procedure, held: &BTreeSet<String>, office_id: Option<&str>) -> bool {
    held.contains(&procedure.office_id)
        && office_id.is_none_or(|office_id| procedure.office_id == office_id)
}

fn age(db: &Db, procedure: &mut Procedure) -> Result<(), ReportError> {
    let today = local_time::local_today(db, &procedure.office_id)?;
    procedure.days_old = (today - procedure.service_date).num_days();
    procedure.days_left = procedure
        .filing_limit_days
        .map(|limit| limit - procedure.days_old);
    Ok(())
}

fn by_urgency(left: &Procedure, right: &Procedure) -> Ordering {
    left.filing_limit_days
        .is_none()
        .cmp(&right.filing_limit_days.is_none())
        .then_with(|| {
            left.days_left
                .unwrap_or(0)
                .cmp(&right.days_left.unwrap_or(0))
        })
        .then_with(|| left.service_date.cmp(&right.service_date))
        .then_with(|| left.procedure_id.cmp(&right.procedure_id))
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

fn row(procedure: Procedure) -> Row {
    let patient_id = procedure.patient_id.clone();
    Row {
        key: procedure.procedure_id,
        cells: vec![
            Cell::Text(procedure.patient),
            Cell::Text(date_text(procedure.service_date)),
            Cell::Text(procedure.code),
            Cell::Number(procedure.fee_cents),
            Cell::Text(procedure.carrier),
            Cell::Text(procedure.plan),
            Cell::Number(procedure.days_old),
            procedure
                .filing_limit_days
                .map_or(Cell::Empty, Cell::Number),
            procedure.days_left.map_or(Cell::Empty, Cell::Number),
        ],
        drill: None,
        patient_id: Some(patient_id),
    }
}

fn totals(procedures: &[Procedure]) -> Vec<Cell> {
    let fee_cents = procedures.iter().map(|procedure| procedure.fee_cents).sum();
    vec![
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
        Cell::Number(fee_cents),
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
    ]
}

fn definitions() -> Vec<Definition> {
    [
        ("Listed", LISTED),
        ("Days old", DAYS_OLD_TEXT),
        ("Days left", DAYS_LEFT_TEXT),
    ]
    .into_iter()
    .map(|(term, text)| Definition {
        term: term.to_string(),
        text: text.to_string(),
    })
    .collect()
}

fn columns() -> Vec<Column> {
    vec![
        text_column("patient", "Patient", true),
        column(
            "service_date",
            "Service date",
            ColumnKind::Date,
            None,
            false,
        ),
        text_column("code", "Code", false),
        column("fee", "Fee", ColumnKind::Money, Some(FEE_BASIS), false),
        text_column("carrier", "Carrier", false),
        text_column("plan", "Plan", false),
        column("days_old", "Days old", ColumnKind::Count, None, false),
        column("limit", "Filing limit", ColumnKind::Count, None, false),
        column("days_left", "Days left", ColumnKind::Count, None, false),
    ]
}

fn run(
    db: &Db,
    _reader: &Reader,
    held: &BTreeSet<String>,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    let mut procedures = procedures(db)?;
    procedures.retain(|procedure| visible(procedure, held, request.office_id.as_deref()));
    for procedure in &mut procedures {
        age(db, procedure)?;
    }
    procedures.sort_by(by_urgency);
    let totals = totals(&procedures);
    Ok(Report {
        name: NAME.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period: None,
        office_id: request.office_id.clone(),
        filters: Vec::new(),
        columns: columns(),
        rows: procedures.into_iter().map(row).collect(),
        totals: Some(totals),
        totals_drill: None,
        definitions: definitions(),
        drilled: false,
    })
}
