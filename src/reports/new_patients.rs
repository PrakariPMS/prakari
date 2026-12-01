use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};

use crate::commands::Reader;
use crate::dates::{date_text, parse_date};
use crate::db::Db;
use crate::history::ACTIVE_STATUS;
use crate::patients::display_name;
use crate::permissions::Permission;
use crate::visit_state::AppointmentStatus;

use super::model::{
    Cell, Column, ColumnKind, DefaultPeriod, Definition, Period, Report, ReportDef, ReportError,
    ReportGroup, ReportRequest, Row,
};

const NAME: &str = "new_patients";
const SOURCE_PREFIX: &str = "source:";
const NO_SOURCE: &str = "none";
const NOT_RECORDED: &str = "Not recorded";

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: 'j',
    title: "New patients",
    group: ReportGroup::Schedule,
    permission: Permission::ReportProduction,
    default_period: DefaultPeriod::LastMonth,
    filters: &[],
    required_filters: &[],
    row_audit_table: Some("patient"),
    group_by: &[],
    run,
};

struct Source {
    id: String,
    name: String,
    position: i64,
}

struct Newcomer {
    patient_id: String,
    patient: String,
    source: Option<Source>,
    note: Option<String>,
    office_id: String,
    first_visit: NaiveDate,
}

enum Target {
    Source(String),
    NoSource,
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

fn summary_columns() -> Vec<Column> {
    vec![
        column("source", "Source", ColumnKind::Text, false),
        column("new_patients", "New patients", ColumnKind::Count, false),
    ]
}

fn drill_columns() -> Vec<Column> {
    vec![
        column("patient", "Patient", ColumnKind::Text, true),
        column("first_visit", "First visit", ColumnKind::Date, false),
        column("also_mentioned", "Also mentioned", ColumnKind::Text, false),
    ]
}

fn definitions() -> Vec<Definition> {
    [
        (
            "New patient",
            "First completed visit falls in the period, whenever the record was created.",
        ),
        ("Source", "The one source on the patient's record."),
    ]
    .into_iter()
    .map(|(term, text)| Definition {
        term: term.to_string(),
        text: text.to_string(),
    })
    .collect()
}

fn invalid_column(index: usize, name: &str) -> rusqlite::Error {
    rusqlite::Error::InvalidColumnType(index, name.into(), rusqlite::types::Type::Text)
}

fn newcomer(row: &rusqlite::Row<'_>) -> rusqlite::Result<Newcomer> {
    let visit_day: String = row.get(8)?;
    let source = row
        .get::<_, Option<String>>(3)?
        .map(|id| -> rusqlite::Result<Source> {
            Ok(Source {
                id,
                name: row.get(4)?,
                position: row.get(5)?,
            })
        })
        .transpose()?;
    Ok(Newcomer {
        patient_id: row.get(0)?,
        patient: display_name(&row.get::<_, String>(1)?, &row.get::<_, String>(2)?),
        source,
        note: row.get(6)?,
        office_id: row.get(7)?,
        first_visit: parse_date(&visit_day).ok_or_else(|| invalid_column(8, "starts_local"))?,
    })
}

fn first_visits(db: &Db) -> rusqlite::Result<Vec<Newcomer>> {
    let mut statement = db.conn().prepare(
        "SELECT patient.id, person.first_name, person.last_name, \
                patient.referral_source_id, referral_source.name, referral_source.position, \
                patient.referral_note, first.office_id, substr(first.starts_local, 1, 10) \
         FROM patient \
         JOIN person ON person.id = patient.person_id \
         JOIN chart ON chart.patient_id = patient.id \
                   AND chart.role = 'office' \
                   AND chart.record_state = ?1 \
         JOIN appointment first ON first.id = ( \
              SELECT id FROM appointment \
              WHERE chart_id = chart.id AND status = ?2 \
              ORDER BY starts_local, id LIMIT 1) \
         LEFT JOIN referral_source ON referral_source.id = patient.referral_source_id \
         WHERE patient.record_state = ?1",
    )?;
    statement
        .query_map(
            params![ACTIVE_STATUS, AppointmentStatus::Completed.as_str()],
            newcomer,
        )?
        .collect()
}

fn in_scope(
    newcomer: &Newcomer,
    held: &BTreeSet<String>,
    office_id: Option<&str>,
    period: &Period,
) -> bool {
    held.contains(&newcomer.office_id)
        && office_id.is_none_or(|office_id| newcomer.office_id == office_id)
        && (period.from..=period.to).contains(&newcomer.first_visit)
}

fn target(db: &Db, token: &str) -> Result<(Target, String), ReportError> {
    let Some(id) = token.strip_prefix(SOURCE_PREFIX) else {
        return Err(ReportError::Invalid("drill"));
    };
    if id == NO_SOURCE {
        return Ok((Target::NoSource, NOT_RECORDED.to_string()));
    }
    let name: Option<String> = db
        .conn()
        .query_row(
            "SELECT name FROM referral_source WHERE id = ?1",
            [id],
            |row| row.get(0),
        )
        .optional()?;
    name.map(|name| (Target::Source(id.to_string()), name))
        .ok_or(ReportError::Invalid("drill"))
}

fn matches(newcomer: &Newcomer, target: &Target) -> bool {
    match (&newcomer.source, target) {
        (None, Target::NoSource) => true,
        (Some(source), Target::Source(id)) => &source.id == id,
        _ => false,
    }
}

fn summary_rows(newcomers: &[Newcomer]) -> Vec<Row> {
    let mut by_source: BTreeMap<(i64, &str), (&str, i64)> = BTreeMap::new();
    let mut unrecorded = 0;
    for newcomer in newcomers {
        match &newcomer.source {
            Some(source) => {
                by_source
                    .entry((source.position, source.id.as_str()))
                    .or_insert((source.name.as_str(), 0))
                    .1 += 1;
            }
            None => unrecorded += 1,
        }
    }
    let mut rows: Vec<Row> = by_source
        .into_iter()
        .map(|((_, id), (name, count))| summary_row(id, name, count))
        .collect();
    if unrecorded > 0 {
        rows.push(summary_row(NO_SOURCE, NOT_RECORDED, unrecorded));
    }
    rows
}

fn summary_row(id: &str, name: &str, count: i64) -> Row {
    Row {
        key: id.to_string(),
        cells: vec![Cell::Text(name.to_string()), Cell::Number(count)],
        drill: Some(format!("{SOURCE_PREFIX}{id}")),
        patient_id: None,
    }
}

fn drill_rows(mut newcomers: Vec<&Newcomer>) -> Vec<Row> {
    newcomers.sort_by(|left, right| {
        (left.first_visit, &left.patient, &left.patient_id).cmp(&(
            right.first_visit,
            &right.patient,
            &right.patient_id,
        ))
    });
    newcomers
        .into_iter()
        .map(|newcomer| Row {
            key: newcomer.patient_id.clone(),
            cells: vec![
                Cell::Text(newcomer.patient.clone()),
                Cell::Text(date_text(newcomer.first_visit)),
                newcomer.note.clone().map_or(Cell::Empty, Cell::Text),
            ],
            drill: None,
            patient_id: Some(newcomer.patient_id.clone()),
        })
        .collect()
}

fn run(
    db: &Db,
    _reader: &Reader,
    held: &BTreeSet<String>,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    let drill = request
        .drill
        .as_deref()
        .map(|token| target(db, token))
        .transpose()?;
    let period = request
        .resolve_period(db, DEF.default_period)?
        .ok_or(ReportError::InvalidDate)?;
    let newcomers: Vec<Newcomer> = first_visits(db)?
        .into_iter()
        .filter(|newcomer| in_scope(newcomer, held, request.office_id.as_deref(), &period))
        .collect();
    let (title, columns, rows, totals) = match &drill {
        Some((target, name)) => (
            format!("{} · {name}", DEF.title),
            drill_columns(),
            drill_rows(
                newcomers
                    .iter()
                    .filter(|newcomer| matches(newcomer, target))
                    .collect(),
            ),
            None,
        ),
        None => (
            DEF.title.to_string(),
            summary_columns(),
            summary_rows(&newcomers),
            Some(vec![Cell::Empty, Cell::Number(newcomers.len() as i64)]),
        ),
    };
    Ok(Report {
        name: NAME.to_string(),
        title,
        generated_at: db.now_utc(),
        period: Some(period),
        office_id: request.office_id.clone(),
        filters: Vec::new(),
        columns,
        rows,
        totals,
        totals_drill: None,
        definitions: definitions(),
        drilled: drill.is_some(),
    })
}
