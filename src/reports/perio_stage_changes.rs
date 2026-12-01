use std::collections::BTreeSet;

use chrono::NaiveDate;

use crate::chart_events::{self, StreamType};
use crate::commands::Reader;
use crate::dates::{SqlDate, date_text};
use crate::db::Db;
use crate::perio::exam_lifecycle::ExamState;
use crate::permissions::Permission;

use super::model::{
    Cell, Column, ColumnKind, DefaultPeriod, Definition, Period, Report, ReportDef, ReportError,
    ReportGroup, ReportRequest, Row,
};

const NAME: &str = "perio_stage_changes";

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: 'g',
    title: "Perio stage changes",
    group: ReportGroup::Clinical,
    permission: Permission::ChartView,
    default_period: DefaultPeriod::None,
    filters: &[],
    required_filters: &[],
    row_audit_table: Some("perio_exam"),
    group_by: &[],
    run,
};

struct Staged {
    id: String,
    chart_id: String,
    exam_on: NaiveDate,
    stage: i64,
    grade: String,
    patient_id: String,
    patient: String,
    home_office_id: String,
    created_position: i64,
}

struct Change<'a> {
    exam: &'a Staged,
    previous: &'a Staged,
}

fn staged_exams(db: &Db) -> Result<Vec<Staged>, ReportError> {
    let created = chart_events::creating_event_join("created", StreamType::PerioExam, "exam.id");
    let mut statement = db.conn().prepare(&format!(
        "SELECT exam.id, exam.chart_id, exam.exam_on, exam.stage, exam.grade, \
                chart.patient_id, person.last_name || ', ' || person.first_name, \
                patient.home_office_id, created.position \
         FROM perio_exam exam \
         JOIN chart ON chart.id = exam.chart_id \
         JOIN patient ON patient.id = chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         {created} \
         WHERE exam.stage IS NOT NULL AND exam.status <> ?1 \
         ORDER BY created.position"
    ))?;
    let rows = statement
        .query_map([ExamState::ENTERED_IN_ERROR], |row| {
            Ok(Staged {
                id: row.get(0)?,
                chart_id: row.get(1)?,
                exam_on: row.get::<_, SqlDate>(2)?.0,
                stage: row.get(3)?,
                grade: row.get(4)?,
                patient_id: row.get(5)?,
                patient: row.get(6)?,
                home_office_id: row.get(7)?,
                created_position: row.get(8)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn previous_staged<'a>(exams: &'a [Staged], exam: &Staged) -> Option<&'a Staged> {
    exams
        .iter()
        .filter(|other| other.chart_id == exam.chart_id && other.exam_on < exam.exam_on)
        .max_by(|left, right| {
            (&left.exam_on, left.created_position).cmp(&(&right.exam_on, right.created_position))
        })
}

fn stage_text(stage: i64, grade: &str) -> Result<String, ReportError> {
    let numeral = match stage {
        1 => "I",
        2 => "II",
        3 => "III",
        4 => "IV",
        _ => return Err(ReportError::Invalid("stage")),
    };
    Ok(format!("Stage {numeral} grade {grade}"))
}

fn in_scope(
    exam: &Staged,
    held: &BTreeSet<String>,
    office_id: Option<&str>,
    period: Option<&Period>,
) -> bool {
    held.contains(&exam.home_office_id)
        && office_id.is_none_or(|office_id| exam.home_office_id == office_id)
        && period.is_none_or(|period| (period.from..=period.to).contains(&exam.exam_on))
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
        column("patient", "Patient", ColumnKind::Text, true),
        column("previous_exam_on", "Previous exam", ColumnKind::Date, false),
        column("was", "Was", ColumnKind::Text, false),
        column("exam_on", "Exam", ColumnKind::Date, false),
        column("now", "Now", ColumnKind::Text, false),
    ]
}

fn definitions() -> Vec<Definition> {
    vec![Definition {
        term: "Change".to_string(),
        text: "An exam whose stage or grade differs from the patient's previous staged exam. Exams entered in error are left out.".to_string(),
    }]
}

fn row(change: Change<'_>) -> Result<Row, ReportError> {
    Ok(Row {
        key: change.exam.id.clone(),
        cells: vec![
            Cell::Text(change.exam.patient.clone()),
            Cell::Text(date_text(change.previous.exam_on)),
            Cell::Text(stage_text(change.previous.stage, &change.previous.grade)?),
            Cell::Text(date_text(change.exam.exam_on)),
            Cell::Text(stage_text(change.exam.stage, &change.exam.grade)?),
        ],
        drill: None,
        patient_id: Some(change.exam.patient_id.clone()),
    })
}

fn run(
    db: &Db,
    _reader: &Reader,
    held: &BTreeSet<String>,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    let period = request.resolve_period(db, DEF.default_period)?;
    let exams = staged_exams(db)?;
    let mut changes = Vec::new();
    for exam in &exams {
        let Some(previous) = previous_staged(&exams, exam) else {
            continue;
        };
        if previous.stage == exam.stage && previous.grade == exam.grade {
            continue;
        }
        if !in_scope(exam, held, request.office_id.as_deref(), period.as_ref()) {
            continue;
        }
        changes.push(Change { exam, previous });
    }
    changes.sort_by(|left, right| {
        right
            .exam
            .exam_on
            .cmp(&left.exam.exam_on)
            .then_with(|| left.exam.patient.cmp(&right.exam.patient))
            .then_with(|| left.exam.id.cmp(&right.exam.id))
    });
    let mut rows = Vec::with_capacity(changes.len());
    for change in changes {
        rows.push(row(change)?);
    }
    Ok(Report {
        name: NAME.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period,
        office_id: request.office_id.clone(),
        filters: Vec::new(),
        columns: columns(),
        rows,
        totals: None,
        totals_drill: None,
        definitions: definitions(),
        drilled: false,
    })
}
