use std::collections::BTreeSet;

use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, Timelike};
use rusqlite::OptionalExtension;

use crate::commands::Reader;
use crate::communication;
use crate::dates::{SqlDate, month_day_text, parse_local_datetime};
use crate::db::Db;
use crate::local_time::{self, ZoneError};
use crate::patients::display_name;
use crate::permissions::Permission;
use crate::registration;

use super::model::{
    Cell, Column, ColumnKind, DefaultPeriod, Definition, Report, ReportDef, ReportError,
    ReportGroup, ReportRequest, Row,
};

const NAME: &str = "unconfirmed";
const SCHEDULED: &str = "scheduled";
const UNCONFIRMED: &str = "unconfirmed";
const LEFT_MESSAGE: &str = "left message";
const WINDOW: Duration = Duration::hours(24);
const NOON: u32 = 12;

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: 'u',
    title: "Unconfirmed call list",
    group: ReportGroup::Worklist,
    permission: Permission::ScheduleView,
    default_period: DefaultPeriod::None,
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
    person_id: String,
    home_office_id: String,
    patient: String,
    birth_date: Option<NaiveDate>,
    mobile_phone: Option<String>,
    starts_local: NaiveDateTime,
    starts_utc: NaiveDateTime,
    confirmation: String,
    appointment_type: Option<String>,
}

struct Reachable {
    person_id: String,
    name: String,
    mobile_phone: Option<String>,
}

fn listed(db: &Db) -> Result<Vec<Visit>, ReportError> {
    let mut statement = db.conn().prepare(
        "SELECT appointment.id, appointment.office_id, chart.patient_id, patient.person_id, \
                patient.home_office_id, person.first_name, person.last_name, person.birth_date, \
                person.mobile_phone, appointment.starts_local, \
                appointment.starts_local || appointment.start_utc_offset, appointment.confirmation, \
                appointment_type.name \
         FROM appointment \
         JOIN chart ON chart.id = appointment.chart_id \
         JOIN patient ON patient.id = chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         LEFT JOIN appointment_type ON appointment_type.id = appointment.appointment_type_id \
         WHERE appointment.status = ?1 \
           AND appointment.confirmation IN (?2, ?3) \
           AND person.deceased_on IS NULL \
           AND NOT EXISTS ( \
               SELECT 1 FROM appointment replacement \
               WHERE replacement.replaces_appointment_id = appointment.id)",
    )?;
    let rows = statement.query_map([SCHEDULED, UNCONFIRMED, LEFT_MESSAGE], |row| {
        let starts_local: String = row.get(9)?;
        let starts_utc: String = row.get(10)?;
        Ok(Visit {
            appointment_id: row.get(0)?,
            office_id: row.get(1)?,
            patient_id: row.get(2)?,
            person_id: row.get(3)?,
            home_office_id: row.get(4)?,
            patient: display_name(&row.get::<_, String>(5)?, &row.get::<_, String>(6)?),
            birth_date: row.get::<_, Option<SqlDate>>(7)?.map(|date| date.0),
            mobile_phone: row.get(8)?,
            starts_local: parse_local_datetime(&starts_local).ok_or_else(|| {
                rusqlite::Error::InvalidColumnType(
                    9,
                    "starts_local".into(),
                    rusqlite::types::Type::Text,
                )
            })?,
            starts_utc: chrono::DateTime::parse_from_rfc3339(&starts_utc)
                .map(|instant| instant.naive_utc())
                .map_err(|failure| {
                    rusqlite::Error::FromSqlConversionFailure(
                        10,
                        rusqlite::types::Type::Text,
                        Box::new(failure),
                    )
                })?,
            confirmation: row.get(11)?,
            appointment_type: row.get(12)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn in_window(visit: &Visit, now: NaiveDateTime) -> bool {
    visit.starts_utc > now && visit.starts_utc <= now + WINDOW
}

fn in_scope(visit: &Visit, held: &BTreeSet<String>, office_id: Option<&str>) -> bool {
    held.contains(&visit.office_id)
        && office_id.is_none_or(|office_id| visit.office_id == office_id)
}

fn open_responsible(db: &Db, patient_id: &str) -> rusqlite::Result<Option<Reachable>> {
    db.conn()
        .query_row(
            "SELECT person.id, person.first_name, person.last_name, person.mobile_phone \
             FROM responsible_party \
             JOIN person ON person.id = responsible_party.person_id \
             WHERE responsible_party.patient_id = ?1 AND responsible_party.effective_to IS NULL",
            [patient_id],
            |row| {
                Ok(Reachable {
                    person_id: row.get(0)?,
                    name: display_name(&row.get::<_, String>(1)?, &row.get::<_, String>(2)?),
                    mobile_phone: row.get(3)?,
                })
            },
        )
        .optional()
}

pub(crate) struct Contact<'a> {
    pub(crate) patient_id: &'a str,
    pub(crate) person_id: &'a str,
    pub(crate) home_office_id: &'a str,
    pub(crate) patient: &'a str,
    pub(crate) birth_date: Option<NaiveDate>,
    pub(crate) mobile_phone: Option<&'a str>,
}

pub(crate) fn call_of(db: &Db, contact: &Contact) -> Result<(String, Option<String>), ZoneError> {
    let today = local_time::local_today(db, contact.home_office_id)?;
    let minor = contact
        .birth_date
        .is_some_and(|birth| registration::is_minor(birth, today));
    let guardian = open_responsible(db, contact.patient_id)?;
    match guardian {
        Some(guardian) if minor && guardian.person_id != contact.person_id => Ok((
            format!("Guardian: {}", guardian.name),
            guardian.mobile_phone,
        )),
        _ => Ok((
            contact.patient.to_string(),
            contact.mobile_phone.map(str::to_string),
        )),
    }
}

pub(super) fn phone_cell(phone: Option<String>) -> Cell {
    match phone.filter(|text| !text.is_empty()) {
        Some(text) => Cell::Text(text),
        None => Cell::Empty,
    }
}

pub(super) fn visit_text(local: NaiveDateTime) -> String {
    let hour = local.hour();
    let hour_on_the_clock = match hour % NOON {
        0 => NOON,
        remainder => remainder,
    };
    let meridiem = if hour < NOON { "AM" } else { "PM" };
    format!(
        "{}, {} {}:{:02} {}",
        month_day_text(local.date()),
        local.year(),
        hour_on_the_clock,
        local.minute(),
        meridiem
    )
}

fn confirmation_label(stored: &str) -> &'static str {
    if stored == LEFT_MESSAGE {
        "Left message"
    } else {
        "Unconfirmed"
    }
}

fn provider_names(db: &Db, appointment_id: &str) -> rusqlite::Result<Option<String>> {
    let mut statement = db.conn().prepare(
        "SELECT provider.name \
         FROM resource_reservation reservation \
         JOIN provider ON provider.id = reservation.provider_id \
         WHERE reservation.appointment_id = ?1 AND reservation.released_at IS NULL \
           AND reservation.provider_id IS NOT NULL \
         ORDER BY reservation.id",
    )?;
    let names = statement
        .query_map([appointment_id], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok((!names.is_empty()).then(|| names.join(", ")))
}

pub(super) fn column(key: &str, label: &str, phi: bool) -> Column {
    Column {
        key: key.to_string(),
        label: label.to_string(),
        kind: ColumnKind::Text,
        basis: None,
        phi,
    }
}

fn columns() -> Vec<Column> {
    vec![
        column("patient", "Patient", true),
        column("visit", "Visit", false),
        column("provider", "Provider", false),
        column("type", "Type", false),
        column("call", "Call", true),
        column("phone", "Phone", true),
        column("preference", "Reminder preference", false),
        column("confirmation", "Confirmation", false),
    ]
}

fn text_cell(text: Option<String>) -> Cell {
    match text.filter(|value| !value.is_empty()) {
        Some(value) => Cell::Text(value),
        None => Cell::Empty,
    }
}

fn row(db: &Db, visit: Visit) -> Result<Row, ReportError> {
    let (call, phone) = call_of(
        db,
        &Contact {
            patient_id: &visit.patient_id,
            person_id: &visit.person_id,
            home_office_id: &visit.home_office_id,
            patient: &visit.patient,
            birth_date: visit.birth_date,
            mobile_phone: visit.mobile_phone.as_deref(),
        },
    )?;
    let providers = provider_names(db, &visit.appointment_id)?;
    let preference = communication::preference_of(db, &visit.patient_id)?
        .map(|pref| pref.delivery_rule().to_string());
    Ok(Row {
        key: visit.appointment_id,
        cells: vec![
            Cell::Text(visit.patient),
            Cell::Text(visit_text(visit.starts_local)),
            text_cell(providers),
            text_cell(visit.appointment_type),
            Cell::Text(call),
            phone_cell(phone),
            text_cell(preference),
            Cell::Text(confirmation_label(&visit.confirmation).to_string()),
        ],
        drill: None,
        patient_id: Some(visit.patient_id),
    })
}

fn definitions() -> Vec<Definition> {
    [
        (
            "Listed",
            "visits starting within the next 24 hours that are not confirmed; a visit leaves the list when it is confirmed, cancelled, marked no-show or has started",
        ),
        (
            "Call",
            "a patient under 18 is reached through the guardian recorded as responsible party",
        ),
        (
            "Reminder preference",
            "the patient's recorded channel and voicemail preference; marketing opt-out does not suppress appointment reminders",
        ),
        (
            "Confirmation",
            "Left message means a call was made and recorded; it stays listed until confirmed",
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
    let now = db.now_utc();
    let mut visits: Vec<Visit> = listed(db)?
        .into_iter()
        .filter(|visit| {
            in_window(visit, now) && in_scope(visit, held, request.office_id.as_deref())
        })
        .collect();
    visits.sort_by(|left, right| {
        (&left.starts_utc, &left.appointment_id).cmp(&(&right.starts_utc, &right.appointment_id))
    });
    let mut rows = Vec::with_capacity(visits.len());
    for visit in visits {
        rows.push(row(db, visit)?);
    }
    Ok(Report {
        name: NAME.to_string(),
        title: DEF.title.to_string(),
        generated_at: now,
        period: None,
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
