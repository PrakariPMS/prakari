use std::cmp::Ordering;
use std::collections::BTreeSet;

use chrono::NaiveDate;

use crate::commands::Reader;
use crate::dates::date_text;
use crate::db::Db;
use crate::payment_plans::{self, InstallmentStanding};
use crate::permissions::Permission;

use super::model::{
    Cell, Column, ColumnKind, DefaultPeriod, Definition, Report, ReportDef, ReportError,
    ReportGroup, ReportRequest, Row,
};

const NAME: &str = "payment_plans";
const MISSED_BASIS: &str = "overdue payment plan installments";
const BALANCE_BASIS: &str = "remaining payment plan balance";
const TOTAL_BASIS: &str = "payment plan total";
const MISSED_TEXT: &str = "Unpaid portion of open payment plan installments whose due date is before today at the patient's home office.";
const MISSED_COUNT_TEXT: &str = "Number of overdue unpaid installments on the open payment plan.";
const BALANCE_TEXT: &str = "Payment plan total less standing patient receipts since the plan started, capped at the plan total.";

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: 'o',
    title: "Payment plans",
    group: ReportGroup::Worklist,
    permission: Permission::MoneyViewLedger,
    default_period: DefaultPeriod::None,
    filters: &[],
    required_filters: &[],
    row_audit_table: Some("payment_plan"),
    group_by: &[],
    run,
};

struct OpenPlanCandidate {
    responsible_person_id: String,
    patient_id: String,
    patient: String,
    office_id: String,
}

struct MissedPlan {
    plan_id: String,
    patient_id: String,
    patient: String,
    missed_cents: i64,
    missed_count: i64,
    earliest_missed: NaiveDate,
    balance_cents: i64,
    total_cents: i64,
}

fn open_plan_candidates(db: &Db) -> rusqlite::Result<Vec<OpenPlanCandidate>> {
    let mut statement = db.conn().prepare(
        "SELECT plan.responsible_person_id, chart.patient_id, \
                person.last_name || ', ' || person.first_name, patient.home_office_id \
         FROM payment_plan plan \
         JOIN chart ON chart.id = plan.chart_id \
         JOIN patient ON patient.id = chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         WHERE plan.ended_on IS NULL",
    )?;
    statement
        .query_map([], |row| {
            Ok(OpenPlanCandidate {
                responsible_person_id: row.get(0)?,
                patient_id: row.get(1)?,
                patient: row.get(2)?,
                office_id: row.get(3)?,
            })
        })?
        .collect()
}

fn visible(office_id: &str, held: &BTreeSet<String>, requested: Option<&str>) -> bool {
    held.contains(office_id) && requested.is_none_or(|office| office == office_id)
}

fn missed_summary(
    db: &Db,
    candidate: OpenPlanCandidate,
) -> Result<Option<MissedPlan>, ReportError> {
    let Some(plan) = payment_plans::open_plan(db, &candidate.responsible_person_id)
        .map_err(|failure| ReportError::Command(failure.into()))?
    else {
        return Ok(None);
    };
    let mut missed_cents = 0_i64;
    let mut missed_count = 0_i64;
    let mut earliest_missed: Option<NaiveDate> = None;
    for installment in &plan.installments {
        if installment.standing == InstallmentStanding::Missed {
            missed_cents += installment.amount_cents - installment.paid_cents;
            missed_count += 1;
            earliest_missed = Some(match earliest_missed {
                Some(current) => current.min(installment.due_on),
                None => installment.due_on,
            });
        }
    }
    let Some(earliest_missed) = earliest_missed else {
        return Ok(None);
    };
    Ok(Some(MissedPlan {
        plan_id: plan.id,
        patient_id: candidate.patient_id,
        patient: candidate.patient,
        missed_cents,
        missed_count,
        earliest_missed,
        balance_cents: plan.balance_cents,
        total_cents: plan.total_cents,
    }))
}

fn by_urgency(left: &MissedPlan, right: &MissedPlan) -> Ordering {
    left.earliest_missed
        .cmp(&right.earliest_missed)
        .then_with(|| right.missed_cents.cmp(&left.missed_cents))
        .then_with(|| left.patient.cmp(&right.patient))
        .then_with(|| left.plan_id.cmp(&right.plan_id))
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
        column(
            "missed_amount",
            "Missed",
            ColumnKind::Money,
            Some(MISSED_BASIS),
            false,
        ),
        column(
            "missed_count",
            "Missed count",
            ColumnKind::Count,
            None,
            false,
        ),
        column(
            "earliest_missed",
            "Earliest missed",
            ColumnKind::Date,
            None,
            false,
        ),
        column(
            "balance",
            "Plan balance",
            ColumnKind::Money,
            Some(BALANCE_BASIS),
            false,
        ),
        column(
            "total",
            "Plan total",
            ColumnKind::Money,
            Some(TOTAL_BASIS),
            false,
        ),
    ]
}

fn row(entry: MissedPlan) -> Row {
    Row {
        key: entry.plan_id,
        cells: vec![
            Cell::Text(entry.patient),
            Cell::Number(entry.missed_cents),
            Cell::Number(entry.missed_count),
            Cell::Text(date_text(entry.earliest_missed)),
            Cell::Number(entry.balance_cents),
            Cell::Number(entry.total_cents),
        ],
        drill: None,
        patient_id: Some(entry.patient_id),
    }
}

fn totals(entries: &[MissedPlan]) -> Vec<Cell> {
    vec![
        Cell::Empty,
        Cell::Number(entries.iter().map(|entry| entry.missed_cents).sum()),
        Cell::Number(entries.iter().map(|entry| entry.missed_count).sum()),
        Cell::Empty,
        Cell::Number(entries.iter().map(|entry| entry.balance_cents).sum()),
        Cell::Number(entries.iter().map(|entry| entry.total_cents).sum()),
    ]
}

fn definitions() -> Vec<Definition> {
    [
        ("Missed", MISSED_TEXT),
        ("Missed count", MISSED_COUNT_TEXT),
        ("Plan balance", BALANCE_TEXT),
    ]
    .into_iter()
    .map(|(term, text)| Definition {
        term: term.to_string(),
        text: text.to_string(),
    })
    .collect()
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
    let mut entries = Vec::new();
    for candidate in open_plan_candidates(db)? {
        if !visible(&candidate.office_id, held, request.office_id.as_deref()) {
            continue;
        }
        if let Some(missed) = missed_summary(db, candidate)? {
            entries.push(missed);
        }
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
