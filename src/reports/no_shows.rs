use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, NaiveDate, Weekday};
use rusqlite::{OptionalExtension, params};

use crate::commands::Reader;
use crate::dates::{self, parse_local_datetime};
use crate::db::Db;
use crate::patients::display_name;
use crate::permissions::Permission;
use crate::visit_state::AppointmentStatus;

use super::model::{
    AppliedFilter, Cell, Column, ColumnKind, DefaultPeriod, Definition, Filter, Period, Report,
    ReportDef, ReportError, ReportGroup, ReportRequest, Row,
};

const NAME: &str = "no_shows";
const RATE_KEY: &str = "no_show_rate";
const REPEAT_PATIENTS: &str = "repeat_patients";
const DRILL_TITLE: &str = "No-shows · Repeat patients";
const VALUE_BASIS: &str = "no-shows over appointments";
const REPEAT_THRESHOLD: i64 = 2;
const SCHEDULED: &str = AppointmentStatus::Scheduled.as_str();
const COMPLETED: &str = AppointmentStatus::Completed.as_str();
const NO_SHOW: &str = AppointmentStatus::NoShow.as_str();

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: 'n',
    title: "No-shows",
    group: ReportGroup::Schedule,
    permission: Permission::ReportProduction,
    default_period: DefaultPeriod::LastMonth,
    filters: &[
        Filter::Provider,
        Filter::AppointmentType,
        Filter::Weekday,
        Filter::Patient,
    ],
    required_filters: &[],
    row_audit_table: Some("patient"),
    group_by: &[],
    run,
};

struct SelectedAppointment {
    office_id: String,
    patient_id: String,
    patient: String,
    visit_on: NaiveDate,
    status: AppointmentStatus,
}

struct RepeatPatient {
    patient_id: String,
    patient: String,
    no_shows: i64,
    appointments: i64,
    latest_no_show: NaiveDate,
}

fn parse_weekday(text: &str) -> Result<(Weekday, &'static str), ReportError> {
    match text {
        "mon" => Ok((Weekday::Mon, "Monday")),
        "tue" => Ok((Weekday::Tue, "Tuesday")),
        "wed" => Ok((Weekday::Wed, "Wednesday")),
        "thu" => Ok((Weekday::Thu, "Thursday")),
        "fri" => Ok((Weekday::Fri, "Friday")),
        "sat" => Ok((Weekday::Sat, "Saturday")),
        "sun" => Ok((Weekday::Sun, "Sunday")),
        _ => Err(ReportError::Invalid(Filter::Weekday.name())),
    }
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

fn summary_columns() -> Vec<Column> {
    vec![
        column("measure", "Measure", ColumnKind::Text, None, false),
        column(
            "value",
            "Value",
            ColumnKind::Percent,
            Some(VALUE_BASIS),
            false,
        ),
        column("numerator", "Numerator", ColumnKind::Text, None, false),
        column("denominator", "Denominator", ColumnKind::Text, None, false),
    ]
}

fn drill_columns() -> Vec<Column> {
    vec![
        column("patient", "Patient", ColumnKind::Text, None, true),
        column("no_shows", "No-shows", ColumnKind::Count, None, false),
        column(
            "appointments",
            "Appointments",
            ColumnKind::Count,
            None,
            false,
        ),
        column(
            "latest_no_show",
            "Latest no-show",
            ColumnKind::Date,
            None,
            false,
        ),
        column(
            "late_cancels",
            "Late cancels",
            ColumnKind::Count,
            Some("unexcused patient late cancels in rolling reliability window"),
            false,
        ),
        column(
            "effective_misses",
            "Effective misses",
            ColumnKind::Count,
            Some(
                "unexcused misses in rolling reliability window after family deduplication and kept-visit recovery",
            ),
            false,
        ),
        column(
            "kept_streak",
            "Kept streak",
            ColumnKind::Count,
            Some("consecutive completed native visits since latest unexcused miss"),
            false,
        ),
    ]
}

fn definitions() -> Vec<Definition> {
    [
        (
            "No-show rate",
            "No-show appointments divided by scheduled, completed, and no-show appointments in the period, in percent rounded half up. With no appointments the value is blank and both counts are 0.",
        ),
        (
            "Numerator",
            "Appointments in the filtered period whose status is no-show, excluding visits replaced by a rebooking.",
        ),
        (
            "Denominator",
            "Scheduled, completed, and no-show appointments in the filtered period, excluding cancelled appointments and visits replaced by a rebooking. Dates and weekdays use the appointment's office-local start.",
        ),
        (
            "Repeat no-show patient",
            "A patient with two or more no-shows among the filtered appointments in the period.",
        ),
        (
            "Late cancels",
            "Unexcused patient-initiated cancellations within the practice's late-cancel notice window in the patient's rolling reliability window within scoped offices.",
        ),
        (
            "Effective misses",
            "Rolling-window reliability score combining weighted unexcused misses after same-day household deduplication and kept-visit recovery credits.",
        ),
        (
            "Kept streak",
            "Consecutive completed native visits in scoped offices occurring after the patient's latest unexcused miss.",
        ),
    ]
    .into_iter()
    .map(|(term, text)| Definition {
        term: term.to_string(),
        text: text.to_string(),
    })
    .collect()
}

fn provider_label(db: &Db, provider_id: &str) -> rusqlite::Result<String> {
    let name: Option<String> = db
        .conn()
        .query_row(
            "SELECT name FROM provider WHERE id = ?1",
            [provider_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(name.unwrap_or_else(|| provider_id.to_string()))
}

fn appointment_type_label(db: &Db, type_id: &str) -> rusqlite::Result<String> {
    let name: Option<String> = db
        .conn()
        .query_row(
            "SELECT name FROM appointment_type WHERE id = ?1",
            [type_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(name.unwrap_or_else(|| type_id.to_string()))
}

fn patient_label(db: &Db, held: &BTreeSet<String>, patient_id: &str) -> rusqlite::Result<String> {
    let found: Option<(String, String, String)> = db
        .conn()
        .query_row(
            "SELECT person.first_name, person.last_name, patient.home_office_id \
             FROM patient \
             JOIN person ON person.id = patient.person_id \
             WHERE patient.id = ?1",
            [patient_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    Ok(found
        .filter(|(_, _, home_office_id)| held.contains(home_office_id))
        .map(|(first, last, _)| display_name(&first, &last))
        .unwrap_or_else(|| patient_id.to_string()))
}

fn applied_filters(
    db: &Db,
    held: &BTreeSet<String>,
    request: &ReportRequest,
    weekday_label: Option<&'static str>,
) -> Result<Vec<AppliedFilter>, ReportError> {
    let mut filters = Vec::new();
    if let Some(provider_id) = request.provider_id.as_deref() {
        filters.push(AppliedFilter {
            name: Filter::Provider.name().to_string(),
            value: provider_id.to_string(),
            label: provider_label(db, provider_id)?,
        });
    }
    if let Some(type_id) = request.appointment_type_id.as_deref() {
        filters.push(AppliedFilter {
            name: Filter::AppointmentType.name().to_string(),
            value: type_id.to_string(),
            label: appointment_type_label(db, type_id)?,
        });
    }
    if let (Some(value), Some(label)) = (request.weekday.as_deref(), weekday_label) {
        filters.push(AppliedFilter {
            name: Filter::Weekday.name().to_string(),
            value: value.to_string(),
            label: label.to_string(),
        });
    }
    if let Some(patient_id) = request.patient_id.as_deref() {
        filters.push(AppliedFilter {
            name: Filter::Patient.name().to_string(),
            value: patient_id.to_string(),
            label: patient_label(db, held, patient_id)?,
        });
    }
    Ok(filters)
}

fn selected_appointments(
    db: &Db,
    held: &BTreeSet<String>,
    period: &Period,
    request: &ReportRequest,
    weekday: Option<Weekday>,
) -> Result<Vec<SelectedAppointment>, ReportError> {
    let mut statement = db.conn().prepare(
        "SELECT appointment.office_id, chart.patient_id, person.first_name, person.last_name, \
                appointment.starts_local, appointment.status \
         FROM appointment \
         JOIN chart ON chart.id = appointment.chart_id \
         JOIN patient ON patient.id = chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         WHERE appointment.status IN (?1, ?2, ?3) \
           AND substr(appointment.starts_local, 1, 10) BETWEEN ?7 AND ?8 \
           AND (?9 IS NULL OR appointment.office_id = ?9) \
           AND NOT EXISTS ( \
               SELECT 1 FROM appointment replacement \
               WHERE replacement.replaces_appointment_id = appointment.id) \
           AND (?4 IS NULL OR EXISTS ( \
               SELECT 1 FROM resource_reservation reservation \
               WHERE reservation.appointment_id = appointment.id \
                 AND reservation.provider_id = ?4)) \
           AND (?5 IS NULL OR appointment.appointment_type_id = ?5) \
           AND (?6 IS NULL OR chart.patient_id = ?6)",
    )?;
    let from = dates::date_text(period.from);
    let to = dates::date_text(period.to);
    let rows = statement
        .query_map(
            params![
                SCHEDULED,
                COMPLETED,
                NO_SHOW,
                request.provider_id.as_deref(),
                request.appointment_type_id.as_deref(),
                request.patient_id.as_deref(),
                from,
                to,
                request.office_id.as_deref(),
            ],
            |row| {
                let starts_local: String = row.get(4)?;
                let status: String = row.get(5)?;
                Ok(SelectedAppointment {
                    office_id: row.get(0)?,
                    patient_id: row.get(1)?,
                    patient: display_name(&row.get::<_, String>(2)?, &row.get::<_, String>(3)?),
                    visit_on: parse_local_datetime(&starts_local)
                        .ok_or_else(|| {
                            rusqlite::Error::InvalidColumnType(
                                4,
                                "starts_local".into(),
                                rusqlite::types::Type::Text,
                            )
                        })?
                        .date(),
                    status: AppointmentStatus::from_stored(&status).ok_or_else(|| {
                        rusqlite::Error::InvalidColumnType(
                            5,
                            "status".into(),
                            rusqlite::types::Type::Text,
                        )
                    })?,
                })
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let office_id = request.office_id.as_deref();
    Ok(rows
        .into_iter()
        .filter(|visit| {
            held.contains(&visit.office_id)
                && office_id.is_none_or(|office| office == visit.office_id)
                && (period.from..=period.to).contains(&visit.visit_on)
                && weekday.is_none_or(|day| visit.visit_on.weekday() == day)
        })
        .collect())
}

fn basis_points(no_shows: i64, total: i64) -> Cell {
    if total == 0 {
        return Cell::Empty;
    }
    let numerator = i128::from(no_shows);
    let denominator = i128::from(total);
    Cell::Number(((numerator * 10_000 + denominator / 2) / denominator) as i64)
}

fn no_show_words(count: i64) -> String {
    if count == 1 {
        "1 no-show".to_string()
    } else {
        format!("{count} no-shows")
    }
}

fn appointment_words(count: i64) -> String {
    if count == 1 {
        "1 appointment".to_string()
    } else {
        format!("{count} appointments")
    }
}

fn summary_row(appointments: &[SelectedAppointment]) -> Row {
    let no_shows = appointments
        .iter()
        .filter(|visit| visit.status == AppointmentStatus::NoShow)
        .count() as i64;
    let total = appointments.len() as i64;
    Row {
        key: RATE_KEY.to_string(),
        cells: vec![
            Cell::Text("No-show rate".to_string()),
            basis_points(no_shows, total),
            Cell::Text(no_show_words(no_shows)),
            Cell::Text(appointment_words(total)),
        ],
        drill: Some(REPEAT_PATIENTS.to_string()),
        patient_id: None,
    }
}

fn repeat_patients(
    db: &Db,
    scoped_offices: &[String],
    appointments: &[SelectedAppointment],
) -> Result<Vec<Row>, ReportError> {
    let mut by_patient: BTreeMap<&str, (&str, i64, i64, Option<NaiveDate>)> = BTreeMap::new();
    for visit in appointments {
        let entry = by_patient.entry(visit.patient_id.as_str()).or_insert((
            visit.patient.as_str(),
            0,
            0,
            None,
        ));
        entry.2 += 1;
        if visit.status == AppointmentStatus::NoShow {
            entry.1 += 1;
            entry.3 = Some(
                entry
                    .3
                    .map_or(visit.visit_on, |latest| latest.max(visit.visit_on)),
            );
        }
    }
    let mut repeats: Vec<RepeatPatient> = by_patient
        .into_iter()
        .filter_map(|(patient_id, (patient, no_shows, total, latest))| {
            let latest_no_show = latest?;
            (no_shows >= REPEAT_THRESHOLD).then(|| RepeatPatient {
                patient_id: patient_id.to_string(),
                patient: patient.to_string(),
                no_shows,
                appointments: total,
                latest_no_show,
            })
        })
        .collect();
    repeats.sort_by(|left, right| {
        (
            Reverse(left.no_shows),
            Reverse(left.latest_no_show),
            left.patient.as_str(),
            left.patient_id.as_str(),
        )
            .cmp(&(
                Reverse(right.no_shows),
                Reverse(right.latest_no_show),
                right.patient.as_str(),
                right.patient_id.as_str(),
            ))
    });
    let mut rows = Vec::with_capacity(repeats.len());
    for repeat in repeats {
        let rel = crate::reliability::evaluate_for_offices(db, &repeat.patient_id, scoped_offices)
            .map_err(crate::commands::CommandError::from)?;
        rows.push(Row {
            key: repeat.patient_id.clone(),
            cells: vec![
                Cell::Text(repeat.patient),
                Cell::Number(repeat.no_shows),
                Cell::Number(repeat.appointments),
                Cell::Text(dates::date_text(repeat.latest_no_show)),
                Cell::Number(rel.late_cancel_count),
                Cell::Number(rel.effective_misses),
                Cell::Number(rel.consecutive_kept_visits),
            ],
            drill: None,
            patient_id: Some(repeat.patient_id),
        });
    }
    Ok(rows)
}

fn scoped_offices(held: &BTreeSet<String>, office_id: Option<&str>) -> Vec<String> {
    held.iter()
        .filter(|id| office_id.is_none_or(|wanted| wanted == id.as_str()))
        .cloned()
        .collect()
}

fn run(
    db: &Db,
    _reader: &Reader,
    held: &BTreeSet<String>,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    if let Some(token) = &request.drill
        && token != REPEAT_PATIENTS
    {
        return Err(ReportError::Invalid("drill"));
    }
    let weekday = request.weekday.as_deref().map(parse_weekday).transpose()?;
    let period = request
        .resolve_period(db, DEF.default_period)?
        .ok_or(ReportError::InvalidDate)?;
    let appointments =
        selected_appointments(db, held, &period, request, weekday.map(|(day, _)| day))?;
    let drilled = request.drill.is_some();
    let offices = scoped_offices(held, request.office_id.as_deref());
    let rows = if drilled {
        repeat_patients(db, &offices, &appointments)?
    } else {
        vec![summary_row(&appointments)]
    };
    Ok(Report {
        name: NAME.to_string(),
        title: if drilled {
            DRILL_TITLE.to_string()
        } else {
            DEF.title.to_string()
        },
        generated_at: db.now_utc(),
        period: Some(period),
        office_id: request.office_id.clone(),
        filters: applied_filters(db, held, request, weekday.map(|(_, label)| label))?,
        columns: if drilled {
            drill_columns()
        } else {
            summary_columns()
        },
        rows,
        totals: None,
        totals_drill: None,
        definitions: definitions(),
        drilled,
    })
}
