use std::collections::BTreeSet;

use chrono::{NaiveDate, TimeZone};
use chrono_tz::Tz;

use crate::commands::Reader;
use crate::dates::{SqlDate, SqlInstant, date_text};
use crate::db::Db;
use crate::local_time;
use crate::permissions::Permission;

use super::model::{
    Cell, Column, ColumnKind, DefaultPeriod, Definition, Report, ReportDef, ReportError,
    ReportGroup, ReportRequest, Row,
};

const NAME: &str = "close_history";
const NOT_CLOSED: &str = "Not closed";
const CLOSED_BY_TERM: &str = "Closed by";
const CLOSED_BY_TEXT: &str = "The person whose close first covered the day. A close through a later date covers every open day up to it.";
const LOCAL_DATETIME_FORMAT: &str = "%Y-%m-%d %H:%M:%S";

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: 'h',
    title: "Close history",
    group: ReportGroup::Money,
    permission: Permission::ReportFinancial,
    default_period: DefaultPeriod::ThisMonth,
    filters: &[],
    required_filters: &[],
    row_audit_table: None,
    group_by: &[],
    run,
};

pub(super) struct CoveringClose {
    pub(super) closed_by: String,
}

pub(super) fn covering_close_for_day(
    db: &Db,
    day: NaiveDate,
) -> Result<Option<CoveringClose>, ReportError> {
    let practice_id = local_time::the_practice_id(db)?;
    let zone = local_time::practice_zone(db, &practice_id)?;
    let closes = closes_in_order(db, zone)?;
    Ok(covering_close(day, &closes).map(|close| CoveringClose {
        closed_by: close.closed_by.clone(),
    }))
}

struct CloseRecord {
    reopen: bool,
    closed_through: NaiveDate,
    closed_by: String,
    closed_at: String,
}

fn run(
    db: &Db,
    _reader: &Reader,
    _held: &BTreeSet<String>,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    let practice_request = ReportRequest {
        office_id: None,
        ..request.clone()
    };
    let period = practice_request
        .resolve_period(db, DEF.default_period)?
        .ok_or(ReportError::InvalidDate)?;
    let practice_id = local_time::the_practice_id(db)?;
    let zone = local_time::practice_zone(db, &practice_id)?;
    let today = zone.from_utc_datetime(&db.now_utc()).date_naive();
    let closes = closes_in_order(db, zone)?;
    let rows = day_rows(period.from, period.to.min(today), &closes);
    Ok(Report {
        name: NAME.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period: Some(period),
        office_id: None,
        filters: Vec::new(),
        columns: columns(),
        rows,
        totals: None,
        totals_drill: None,
        definitions: vec![Definition {
            term: CLOSED_BY_TERM.to_string(),
            text: CLOSED_BY_TEXT.to_string(),
        }],
        drilled: false,
    })
}

fn closes_in_order(db: &Db, zone: Tz) -> rusqlite::Result<Vec<CloseRecord>> {
    let mut statement = db.conn().prepare(
        "SELECT period_close.closed_through, period_close.occurred_at, user.name, \
                period_close.kind = 'reopen' \
         FROM period_close \
         JOIN user ON user.id = period_close.user_id \
         ORDER BY period_close.position ASC",
    )?;
    statement
        .query_map([], |row| {
            let closed_through = row.get::<_, SqlDate>(0)?.0;
            let occurred_at = row.get::<_, SqlInstant>(1)?.0;
            let closed_by = row.get::<_, String>(2)?;
            let reopen = row.get::<_, bool>(3)?;
            let closed_at = zone
                .from_utc_datetime(&occurred_at)
                .naive_local()
                .format(LOCAL_DATETIME_FORMAT)
                .to_string();
            Ok(CloseRecord {
                reopen,
                closed_through,
                closed_by,
                closed_at,
            })
        })?
        .collect()
}

fn day_rows(from: NaiveDate, last: NaiveDate, closes: &[CloseRecord]) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut current = Some(from);
    while let Some(day) = current.filter(|day| *day <= last) {
        rows.push(day_row(day, covering_close(day, closes)));
        current = day.succ_opt();
    }
    rows
}

fn covering_close(day: NaiveDate, closes: &[CloseRecord]) -> Option<&CloseRecord> {
    let mut covering = None;
    for close in closes {
        if close.reopen && close.closed_through < day {
            covering = None;
        } else if !close.reopen && covering.is_none() && close.closed_through >= day {
            covering = Some(close);
        }
    }
    covering
}

fn day_row(day: NaiveDate, covering: Option<&CloseRecord>) -> Row {
    let key = date_text(day);
    let cells = match covering {
        Some(close) => vec![
            Cell::Text(key.clone()),
            Cell::Text(close.closed_by.clone()),
            Cell::Text(close.closed_at.clone()),
            Cell::Text(date_text(close.closed_through)),
        ],
        None => vec![
            Cell::Text(key.clone()),
            Cell::Text(NOT_CLOSED.to_string()),
            Cell::Empty,
            Cell::Empty,
        ],
    };
    Row {
        key,
        cells,
        drill: None,
        patient_id: None,
    }
}

fn columns() -> Vec<Column> {
    [
        ("day", "Day", ColumnKind::Date),
        ("closed_by", "Closed by", ColumnKind::Text),
        ("closed_at", "Closed at", ColumnKind::Text),
        ("closed_through", "Closed through", ColumnKind::Date),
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
