use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use prakari_rules::task_lifecycle::{TaskPriority, TaskState};

use crate::commands::{PatientSight, Reader};
use crate::dates::{SqlDate, date_text};
use crate::db::Db;
use crate::local_time;
use crate::patients::display_name;
use crate::permissions::Permission;
use crate::tasks::{is_actionable, priority_rank};

use super::model::{
    Cell, Column, ColumnKind, DefaultPeriod, Definition, Report, ReportDef, ReportError,
    ReportGroup, ReportRequest, Row,
};

const NAME: &str = "overdue_tasks";
const WITHHELD: &str = "Withheld";

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: '3',
    title: "Overdue tasks",
    group: ReportGroup::Worklist,
    permission: Permission::ScheduleView,
    default_period: DefaultPeriod::None,
    filters: &[],
    required_filters: &[],
    row_audit_table: Some("staff_task"),
    group_by: &[],
    run,
};

struct LoadedOverdueCandidate {
    id: String,
    office_id: String,
    patient_id: Option<String>,
    patient_first: Option<String>,
    patient_last: Option<String>,
    title: String,
    priority: TaskPriority,
    status: TaskState,
    assigned_user_name: Option<String>,
    assigned_role_name: Option<String>,
    due_on: NaiveDate,
    snoozed_until: Option<SqlDate>,
    created_at: String,
}

fn column(key: &str, label: &str, kind: ColumnKind, phi: bool) -> Column {
    Column {
        key: key.to_string(),
        label: label.to_string(),
        kind,
        basis: None,
        phi,
    }
}

fn columns() -> Vec<Column> {
    vec![
        column("title", "Task", ColumnKind::Text, false),
        column("patient", "Patient", ColumnKind::Text, true),
        column("priority", "Priority", ColumnKind::Text, false),
        column("assignee", "Assignee", ColumnKind::Text, false),
        column("due_on", "Due", ColumnKind::Date, false),
        column("days_overdue", "Days overdue", ColumnKind::Count, false),
    ]
}

fn definitions() -> Vec<Definition> {
    [
        (
            "Listed",
            "actionable staff tasks (open, or snoozed with snoozed_until on or before the office local day) whose due date is before the office local day",
        ),
        (
            "Patient",
            "reads Withheld for a patient-linked task when the reader lacks patient.view for that patient",
        ),
        (
            "Assignee",
            "assigned staff member, assigned role, or Unassigned",
        ),
    ]
    .into_iter()
    .map(|(term, text)| Definition {
        term: term.to_string(),
        text: text.to_string(),
    })
    .collect()
}

fn priority_label(priority: TaskPriority) -> &'static str {
    match priority {
        TaskPriority::Urgent => "Urgent",
        TaskPriority::Important => "Important",
        TaskPriority::Fyi => "FYI",
    }
}

fn assignee_label(user_name: Option<&str>, role_name: Option<&str>) -> String {
    match (user_name, role_name) {
        (Some(user), _) => user.to_string(),
        (None, Some(role)) => format!("Role: {role}"),
        (None, None) => "Unassigned".to_string(),
    }
}

fn load_active_due_tasks(db: &Db) -> Result<Vec<LoadedOverdueCandidate>, ReportError> {
    let active_states = TaskState::sql_list(TaskState::is_active);
    let sql = format!(
        "SELECT \
            t.id, t.office_id, t.patient_id, per.first_name, per.last_name, \
            t.title, t.priority, t.status, au.name, ar.name, \
            t.due_on, t.snoozed_until, t.created_at \
         FROM staff_task t \
         LEFT JOIN patient pat ON pat.id = t.patient_id \
         LEFT JOIN person per ON per.id = pat.person_id \
         LEFT JOIN user au ON au.id = t.assigned_user_id \
         LEFT JOIN role ar ON ar.id = t.assigned_role_id \
         WHERE t.status IN ({active_states}) AND t.due_on IS NOT NULL"
    );
    let mut stmt = db.conn().prepare(&sql)?;
    let raw_rows: Vec<_> = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, String>(7)?,
                row.get::<_, Option<String>>(8)?,
                row.get::<_, Option<String>>(9)?,
                row.get::<_, SqlDate>(10)?,
                row.get::<_, Option<SqlDate>>(11)?,
                row.get::<_, String>(12)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut out = Vec::new();
    for (
        id,
        office_id,
        patient_id,
        patient_first,
        patient_last,
        title,
        priority_text,
        status_text,
        assigned_user_name,
        assigned_role_name,
        due_on,
        snoozed_until,
        created_at,
    ) in raw_rows
    {
        let priority = TaskPriority::parse(&priority_text).ok_or_else(|| {
            ReportError::from(rusqlite::Error::InvalidColumnType(
                6,
                "priority".to_string(),
                rusqlite::types::Type::Text,
            ))
        })?;
        let status = TaskState::parse(&status_text).ok_or_else(|| {
            ReportError::from(rusqlite::Error::InvalidColumnType(
                7,
                "status".to_string(),
                rusqlite::types::Type::Text,
            ))
        })?;
        out.push(LoadedOverdueCandidate {
            id,
            office_id,
            patient_id,
            patient_first,
            patient_last,
            title,
            priority,
            status,
            assigned_user_name,
            assigned_role_name,
            due_on: due_on.0,
            snoozed_until,
            created_at,
        });
    }
    Ok(out)
}

fn run(
    db: &Db,
    reader: &Reader,
    held: &BTreeSet<String>,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    if request.drill.is_some() {
        return Err(ReportError::Invalid("drill"));
    }
    let candidates = load_active_due_tasks(db)?;
    let office_ids: BTreeSet<String> = candidates
        .iter()
        .filter(|item| {
            held.contains(&item.office_id)
                && request
                    .office_id
                    .as_deref()
                    .is_none_or(|wanted| item.office_id == wanted)
        })
        .map(|item| item.office_id.clone())
        .collect();
    let office_days: BTreeMap<String, NaiveDate> = office_ids
        .iter()
        .map(|office_id| {
            let today = local_time::local_today(db, office_id)?;
            Ok((office_id.clone(), today))
        })
        .collect::<Result<BTreeMap<_, _>, ReportError>>()?;

    let mut overdue_items: Vec<(LoadedOverdueCandidate, i64)> = candidates
        .into_iter()
        .filter_map(|item| {
            let today = *office_days.get(&item.office_id)?;
            if !is_actionable(item.status, item.snoozed_until, today) {
                return None;
            }
            let days_overdue = (today - item.due_on).num_days();
            if days_overdue > 0 {
                Some((item, days_overdue))
            } else {
                None
            }
        })
        .collect();

    overdue_items.sort_by(|(left, _), (right, _)| {
        left.due_on
            .cmp(&right.due_on)
            .then_with(|| priority_rank(left.priority).cmp(&priority_rank(right.priority)))
            .then_with(|| left.created_at.cmp(&right.created_at))
            .then_with(|| left.id.cmp(&right.id))
    });

    let mut rows = Vec::new();
    for (item, days_overdue) in overdue_items {
        let (patient_cell, audit_patient_id) = match item.patient_id {
            Some(patient_id) => {
                let may_view = PatientSight::of(db, reader.user_id, &patient_id)?
                    .holds(db, Permission::PatientView)?;
                if may_view {
                    let name = match (item.patient_first.as_deref(), item.patient_last.as_deref()) {
                        (Some(first), Some(last)) => display_name(first, last),
                        _ => patient_id.clone(),
                    };
                    (Cell::Text(name), Some(patient_id))
                } else {
                    (Cell::Text(WITHHELD.to_string()), None)
                }
            }
            None => (Cell::Empty, None),
        };
        rows.push(Row {
            key: item.id,
            cells: vec![
                Cell::Text(item.title),
                patient_cell,
                Cell::Text(priority_label(item.priority).to_string()),
                Cell::Text(assignee_label(
                    item.assigned_user_name.as_deref(),
                    item.assigned_role_name.as_deref(),
                )),
                Cell::Text(date_text(item.due_on)),
                Cell::Number(days_overdue),
            ],
            drill: None,
            patient_id: audit_patient_id,
        });
    }

    let count = rows.len() as i64;
    Ok(Report {
        name: NAME.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period: None,
        office_id: request.office_id.clone(),
        filters: Vec::new(),
        columns: columns(),
        rows,
        totals: Some(vec![
            Cell::Text("Total overdue".to_string()),
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Number(count),
        ]),
        totals_drill: None,
        definitions: definitions(),
        drilled: false,
    })
}
