use std::collections::BTreeSet;

use chrono::{NaiveDateTime, Timelike};
use rusqlite::OptionalExtension;

use crate::commands::Reader;
use crate::dates::{date_text, parse_local_datetime};
use crate::db::Db;
use crate::patients::display_name;
use crate::permissions::Permission;
use crate::visit_state::AppointmentStatus;

use super::model::{
    Cell, Column, ColumnKind, DefaultPeriod, Definition, Period, Report, ReportDef, ReportError,
    ReportGroup, ReportRequest, Row,
};

const NAME: &str = "emergency_visits";
const NOON: u32 = 12;
const ACTIVE_RESERVATION: &str = "reservation.released_at IS NULL";
const NO_SHOW_RESERVATION: &str = "(reservation.released_at IS NULL OR (\
    NOT EXISTS (SELECT 1 FROM resource_reservation active \
                WHERE active.appointment_id = ?1 AND active.released_at IS NULL) \
    AND reservation.released_command_id = (\
        SELECT latest.released_command_id FROM resource_reservation latest \
        WHERE latest.appointment_id = ?1 AND latest.released_at IS NOT NULL \
        ORDER BY latest.id DESC LIMIT 1)))";

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: 'y',
    title: "Emergency visits",
    group: ReportGroup::Schedule,
    permission: Permission::ScheduleView,
    default_period: DefaultPeriod::ThisMonth,
    filters: &[],
    required_filters: &[],
    row_audit_table: Some("appointment"),
    group_by: &[],
    run,
};

struct Visit {
    appointment_id: String,
    office_id: String,
    patient_id: String,
    patient: String,
    starts_local: NaiveDateTime,
    status: AppointmentStatus,
}

fn listed(db: &Db) -> Result<Vec<Visit>, ReportError> {
    let mut statement = db.conn().prepare(
        "SELECT appointment.id, appointment.office_id, chart.patient_id, \
                person.first_name, person.last_name, appointment.starts_local, \
                appointment.status \
         FROM appointment \
         JOIN appointment_type ON appointment_type.id = appointment.appointment_type_id \
         JOIN chart ON chart.id = appointment.chart_id \
         JOIN patient ON patient.id = chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         WHERE appointment_type.is_emergency = 1 \
           AND appointment.status <> ?1 \
           AND NOT EXISTS ( \
               SELECT 1 FROM appointment replacement \
               WHERE replacement.replaces_appointment_id = appointment.id)",
    )?;
    let rows = statement.query_map([AppointmentStatus::Cancelled.as_str()], |row| {
        let starts_local: String = row.get(5)?;
        let status: String = row.get(6)?;
        Ok(Visit {
            appointment_id: row.get(0)?,
            office_id: row.get(1)?,
            patient_id: row.get(2)?,
            patient: display_name(&row.get::<_, String>(3)?, &row.get::<_, String>(4)?),
            starts_local: parse_local_datetime(&starts_local).ok_or_else(|| {
                rusqlite::Error::InvalidColumnType(
                    5,
                    "starts_local".into(),
                    rusqlite::types::Type::Text,
                )
            })?,
            status: AppointmentStatus::from_stored(&status).ok_or_else(|| {
                rusqlite::Error::InvalidColumnType(6, "status".into(), rusqlite::types::Type::Text)
            })?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn in_scope(
    visit: &Visit,
    held: &BTreeSet<String>,
    office_id: Option<&str>,
    period: &Period,
) -> bool {
    held.contains(&visit.office_id)
        && office_id.is_none_or(|office_id| visit.office_id == office_id)
        && (period.from..=period.to).contains(&visit.starts_local.date())
}

fn held_clause(no_show: bool) -> &'static str {
    if no_show {
        NO_SHOW_RESERVATION
    } else {
        ACTIVE_RESERVATION
    }
}

fn provider_names(
    db: &Db,
    appointment_id: &str,
    no_show: bool,
) -> rusqlite::Result<Option<String>> {
    let held = held_clause(no_show);
    let mut statement = db.conn().prepare(&format!(
        "SELECT provider.name \
         FROM resource_reservation reservation \
         JOIN provider ON provider.id = reservation.provider_id \
         WHERE reservation.appointment_id = ?1 AND {held} \
           AND reservation.provider_id IS NOT NULL \
         ORDER BY reservation.id"
    ))?;
    let names = statement
        .query_map([appointment_id], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok((!names.is_empty()).then(|| names.join(", ")))
}

fn chair_name(db: &Db, appointment_id: &str, no_show: bool) -> rusqlite::Result<Option<String>> {
    let held = held_clause(no_show);
    db.conn()
        .query_row(
            &format!(
                "SELECT operatory.name \
                 FROM resource_reservation reservation \
                 JOIN operatory ON operatory.id = reservation.operatory_id \
                 WHERE reservation.appointment_id = ?1 AND {held} \
                   AND reservation.operatory_id IS NOT NULL \
                 ORDER BY reservation.id \
                 LIMIT 1"
            ),
            [appointment_id],
            |row| row.get(0),
        )
        .optional()
}

fn clock_time(local: NaiveDateTime) -> String {
    let hour = local.hour();
    let hour_on_the_clock = match hour % NOON {
        0 => NOON,
        remainder => remainder,
    };
    let meridiem = if hour < NOON { "AM" } else { "PM" };
    format!("{hour_on_the_clock}:{:02} {meridiem}", local.minute())
}

fn status_label(status: AppointmentStatus) -> &'static str {
    match status {
        AppointmentStatus::Scheduled => "Scheduled",
        AppointmentStatus::Completed => "Completed",
        AppointmentStatus::NoShow => "No-show",
        AppointmentStatus::Cancelled => "Cancelled",
    }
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
        column("date", "Date", ColumnKind::Date, false),
        column("time", "Time", ColumnKind::Text, false),
        column("patient", "Patient", ColumnKind::Text, true),
        column("provider", "Provider", ColumnKind::Text, false),
        column("chair", "Chair", ColumnKind::Text, false),
        column("status", "Status", ColumnKind::Text, false),
        column("visits", "Visits", ColumnKind::Count, false),
    ]
}

fn text_cell(text: Option<String>) -> Cell {
    match text.filter(|value| !value.is_empty()) {
        Some(value) => Cell::Text(value),
        None => Cell::Empty,
    }
}

fn row(db: &Db, visit: Visit) -> Result<Row, ReportError> {
    let no_show = visit.status == AppointmentStatus::NoShow;
    let providers = provider_names(db, &visit.appointment_id, no_show)?;
    let chair = chair_name(db, &visit.appointment_id, no_show)?;
    Ok(Row {
        key: visit.appointment_id,
        cells: vec![
            Cell::Text(date_text(visit.starts_local.date())),
            Cell::Text(clock_time(visit.starts_local)),
            Cell::Text(visit.patient),
            text_cell(providers),
            text_cell(chair),
            Cell::Text(status_label(visit.status).to_string()),
            Cell::Number(1),
        ],
        drill: None,
        patient_id: Some(visit.patient_id),
    })
}

fn totals(count: i64) -> Vec<Cell> {
    vec![
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
        Cell::Number(count),
    ]
}

fn definitions() -> Vec<Definition> {
    [
        (
            "Emergency visit",
            "A visit whose appointment type is flagged as an emergency; ordinary scheduled work is not listed.",
        ),
        ("Period", "By the office-local date the visit starts."),
        (
            "Left out",
            "Cancelled visits and visits replaced by a rebooking.",
        ),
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
    let period = request
        .resolve_period(db, DEF.default_period)?
        .ok_or(ReportError::InvalidDate)?;
    let mut visits: Vec<Visit> = listed(db)?
        .into_iter()
        .filter(|visit| in_scope(visit, held, request.office_id.as_deref(), &period))
        .collect();
    visits.sort_by(|left, right| {
        (left.starts_local, left.appointment_id.as_str())
            .cmp(&(right.starts_local, right.appointment_id.as_str()))
    });
    let mut rows = Vec::with_capacity(visits.len());
    for visit in visits {
        rows.push(row(db, visit)?);
    }
    let count = rows.len() as i64;
    Ok(Report {
        name: NAME.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period: Some(period),
        office_id: request.office_id.clone(),
        filters: Vec::new(),
        columns: columns(),
        rows,
        totals: Some(totals(count)),
        totals_drill: None,
        definitions: definitions(),
        drilled: false,
    })
}
