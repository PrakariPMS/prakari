use std::collections::BTreeSet;

use chrono::{NaiveDate, TimeZone};
use chrono_tz::Tz;

use crate::commands::Reader;
use crate::dates::SqlInstant;
use crate::db::Db;
use crate::local_time;
use crate::permissions::Permission;

use super::model::{
    Cell, Column, ColumnKind, DefaultPeriod, Definition, Period, Report, ReportDef, ReportError,
    ReportGroup, ReportRequest, Row,
};

const NAME: &str = "exports";
const LOCAL_DATETIME_FORMAT: &str = "%Y-%m-%d %H:%M:%S";
const WHEN_TERM: &str = "When";
const WHEN_TEXT: &str = "Practice-local time of the CSV export.";
const OVER_LIMIT_TERM: &str = "Over limit";

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: 'x',
    title: "Exports",
    group: ReportGroup::Security,
    permission: Permission::SecurityAuditView,
    default_period: DefaultPeriod::None,
    filters: &[],
    required_filters: &[],
    row_audit_table: None,
    group_by: &[],
    run,
};

struct ExportEntry {
    id: String,
    when_local: String,
    on: NaiveDate,
    user: String,
    report: String,
    row_count: i64,
    fields: String,
    phi: bool,
}

fn run(
    db: &Db,
    _reader: &Reader,
    _held: &BTreeSet<String>,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    if request.drill.is_some() {
        return Err(ReportError::Invalid("drill"));
    }
    let practice_request = ReportRequest {
        office_id: None,
        ..request.clone()
    };
    let period = practice_request.resolve_period(db, DEF.default_period)?;
    let practice_id = local_time::the_practice_id(db)?;
    let zone = local_time::practice_zone(db, &practice_id)?;
    let threshold = alert_threshold(db, &practice_id)?;
    let rows = entries(db, zone)?
        .into_iter()
        .filter(|entry| listed(entry.on, period.as_ref()))
        .map(|entry| row(entry, threshold))
        .collect();
    Ok(Report {
        name: NAME.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period,
        office_id: None,
        filters: Vec::new(),
        columns: columns(),
        rows,
        totals: None,
        totals_drill: None,
        definitions: vec![
            Definition {
                term: WHEN_TERM.to_string(),
                text: WHEN_TEXT.to_string(),
            },
            Definition {
                term: OVER_LIMIT_TERM.to_string(),
                text: format!(
                    "Yes when the export included patient identifiers (PHI) and at least {threshold} rows. Only report CSV exports are listed; on-box admin exports are outside this log."
                ),
            },
        ],
        drilled: false,
    })
}

fn listed(on: NaiveDate, period: Option<&Period>) -> bool {
    match period {
        Some(period) => on >= period.from && on <= period.to,
        None => true,
    }
}

fn alert_threshold(db: &Db, practice_id: &str) -> rusqlite::Result<i64> {
    db.conn().query_row(
        "SELECT export_alert_rows FROM practice WHERE id = ?1",
        [practice_id],
        |row| row.get(0),
    )
}

fn entries(db: &Db, zone: Tz) -> rusqlite::Result<Vec<ExportEntry>> {
    let mut statement = db.conn().prepare(
        "SELECT report_export.id, report_export.occurred_at, user.name, \
                report_export.report, report_export.row_count, report_export.columns, \
                report_export.phi \
         FROM report_export \
         JOIN user ON user.id = report_export.user_id \
         ORDER BY report_export.position DESC",
    )?;
    let raw: Vec<(
        String,
        chrono::NaiveDateTime,
        String,
        String,
        i64,
        String,
        i64,
    )> = statement
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get::<_, SqlInstant>(1)?.0,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
                row.get(6)?,
            ))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut result = Vec::with_capacity(raw.len());
    for (id, occurred_at, user, report, row_count, columns_json, phi) in raw {
        let local = zone.from_utc_datetime(&occurred_at).naive_local();
        result.push(ExportEntry {
            id,
            when_local: local.format(LOCAL_DATETIME_FORMAT).to_string(),
            on: local.date(),
            user,
            report,
            row_count,
            fields: format_columns(db, &columns_json)?,
            phi: phi != 0,
        });
    }
    Ok(result)
}

fn format_columns(db: &Db, columns_json: &str) -> rusqlite::Result<String> {
    let mut statement = db
        .conn()
        .prepare("SELECT value FROM json_each(?1) ORDER BY CAST(key AS INTEGER)")?;
    let labels: Vec<String> = statement
        .query_map([columns_json], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(labels.join(", "))
}

fn row(entry: ExportEntry, threshold: i64) -> Row {
    let over_limit = entry.phi && entry.row_count >= threshold;
    Row {
        key: entry.id,
        cells: vec![
            Cell::Text(entry.when_local),
            Cell::Text(entry.user),
            Cell::Text(entry.report),
            Cell::Number(entry.row_count),
            Cell::Text(entry.fields),
            Cell::Text(yes_no(entry.phi).to_string()),
            Cell::Text(yes_no(over_limit).to_string()),
        ],
        drill: None,
        patient_id: None,
    }
}

fn yes_no(value: bool) -> &'static str {
    if value { "Yes" } else { "No" }
}

fn columns() -> Vec<Column> {
    [
        ("when", "When", ColumnKind::Text),
        ("user", "User", ColumnKind::Text),
        ("report", "Report", ColumnKind::Text),
        ("rows", "Rows", ColumnKind::Count),
        ("fields", "Fields", ColumnKind::Text),
        ("phi", "PHI", ColumnKind::Text),
        ("over_limit", "Over limit", ColumnKind::Text),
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
