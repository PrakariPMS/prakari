use std::collections::BTreeSet;

use chrono::{NaiveDate, NaiveDateTime};
use rusqlite::{OptionalExtension, params};

use crate::availability::{self, AvailabilityColumn};
use crate::commands::Reader;
use crate::dates::{self, SqlDate, SqlInstant};
use crate::db::Db;
use crate::local_time;
use crate::patients;
use crate::permissions::Permission;
use crate::visit_state::AppointmentStatus;

use super::model::{
    AppliedFilter, Cell, Column, ColumnKind, DefaultPeriod, Definition, Filter, Period, Report,
    ReportDef, ReportError, ReportGroup, ReportRequest, Row,
};
use super::{
    DISCOUNT_LINES, LineSelection, PRODUCTION_LINES, ReportScope, WRITE_OFF_LINES, lines_at,
    selected_lines,
};

const NAME: &str = "hygiene";
const PRODUCTION_SHARE: &str = "production_share";
const RATE: &str = "reappointment";
const FAILED: &str = "failed_appointments";
const UTILIZATION: &str = "chair_utilization";
const PATIENTS_PER_HOUR: &str = "patients_per_hour";
const DRILL_TITLE: &str = "Hygiene · Reappointment rate";
const HYGIENIST: &str = "hygienist";
const BOOKED: &str = "booked";
const SCHEDULED: &str = AppointmentStatus::Scheduled.as_str();
const COMPLETED: &str = AppointmentStatus::Completed.as_str();
const CANCELLED: &str = AppointmentStatus::Cancelled.as_str();
const NO_SHOW: &str = AppointmentStatus::NoShow.as_str();
const VALUE_BASIS: &str = "numerator over denominator";

const PRODUCTION_SIDES: [(&LineSelection, i64); 3] = [
    (&PRODUCTION_LINES, 1),
    (&WRITE_OFF_LINES, -1),
    (&DISCOUNT_LINES, -1),
];

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: 'h',
    title: "Hygiene",
    group: ReportGroup::Schedule,
    permission: Permission::ReportProduction,
    default_period: DefaultPeriod::LastMonth,
    filters: &[Filter::Provider],
    required_filters: &[],
    row_audit_table: Some("appointment"),
    group_by: &[],
    run,
};

struct Visit {
    appointment_id: String,
    patient_id: String,
    patient: String,
    visit_on: NaiveDate,
    hygienist: String,
    minutes: i64,
    next: Option<NextVisit>,
}

struct NextVisit {
    on: NaiveDate,
    booked_on: NaiveDate,
}

struct Stored {
    appointment_id: String,
    office_id: String,
    chart_id: String,
    patient_id: String,
    first_name: String,
    last_name: String,
    starts_local: String,
    ends_local: String,
}

struct SummaryMetrics {
    hygiene_net_cents: i64,
    practice_net_cents: i64,
    reappointed: i64,
    completed_visits: i64,
    failed_appointments: i64,
    non_replaced_appointments: i64,
    completed_minutes: i64,
    available_minutes: i64,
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
        column("value", "Value", ColumnKind::Text, Some(VALUE_BASIS), false),
        column("numerator", "Numerator", ColumnKind::Text, None, false),
        column("denominator", "Denominator", ColumnKind::Text, None, false),
    ]
}

fn drill_columns() -> Vec<Column> {
    vec![
        column("patient", "Patient", ColumnKind::Text, None, true),
        column("visit", "Visit", ColumnKind::Date, None, false),
        column("hygienist", "Hygienist", ColumnKind::Text, None, false),
        column("reappointed", "Reappointed", ColumnKind::Text, None, false),
        column("next", "Next hygiene visit", ColumnKind::Date, None, false),
        column("booked", "Booked on", ColumnKind::Date, None, false),
    ]
}

fn definitions() -> Vec<Definition> {
    [
        (
            "Hygiene visit",
            "A completed appointment that reserved a hygienist, released reservations included. Its date is the date of its local start. A period includes a visit on the first and last day of the period. A dentist-only visit, a no-show and a cancellation are not hygiene visits.",
        ),
        (
            "Hygiene production share",
            "Net production (fees less contractual write-offs and discounts posted in the period, with reversals netted in) for providers whose role is hygienist, divided by total practice net production across held offices in the period, in percent rounded half up. Blank when total practice net production is zero or negative.",
        ),
        (
            "Reappointment rate",
            "Completed hygiene visits where the same chart has a later appointment that also reserved a hygienist, booked on or before the visit's date in the practice's timezone (a later cancellation does not change the answer), divided by completed hygiene visits in the period, in percent rounded half up. Blank when there are no completed hygiene visits.",
        ),
        (
            "Failed appointments",
            "Non-replaced hygiene appointments in the period with status cancelled or no-show divided by all non-replaced hygiene appointments (scheduled, completed, cancelled, or no-show) in the period across held offices, in percent rounded half up. Blank when there are no non-replaced hygiene appointments.",
        ),
        (
            "Chair utilization",
            "Sum of scheduled minutes (local end minus local start) of completed hygiene visits in the period divided by total available hygienist provider minutes across held offices on open office days in the period, computed from active provider and office availability rules, in percent rounded half up. Blank when available hygiene minutes are zero.",
        ),
        (
            "Patients per available hygiene hour",
            "Completed hygiene visits in the period divided by available hygiene hours (available hygienist provider minutes divided by 60), rounded half up to two decimal places. Blank when available hygiene minutes are zero.",
        ),
    ]
    .into_iter()
    .map(|(term, text)| Definition {
        term: term.to_string(),
        text: text.to_string(),
    })
    .collect()
}

fn date_of(starts_local: &str) -> Result<NaiveDate, rusqlite::Error> {
    let text = starts_local.get(..10).unwrap_or("");
    dates::parse_date(text).ok_or(rusqlite::Error::QueryReturnedNoRows)
}

fn duration_minutes(starts_local: &str, ends_local: &str) -> Result<i64, rusqlite::Error> {
    let start =
        dates::parse_local_datetime(starts_local).ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let end =
        dates::parse_local_datetime(ends_local).ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    Ok((end - start).num_minutes().max(0))
}

fn validate_hygienist_provider(
    db: &Db,
    held: &BTreeSet<String>,
    office_id: Option<&str>,
    provider_id: &str,
) -> Result<String, ReportError> {
    let practice_id = local_time::the_practice_id(db)?;
    let name: Option<String> = db
        .conn()
        .query_row(
            "SELECT name FROM provider \
             WHERE id = ?1 AND practice_id = ?2 AND provider_role = ?3",
            params![provider_id, practice_id, HYGIENIST],
            |row| row.get(0),
        )
        .optional()?;
    let Some(name) = name else {
        return Err(ReportError::Invalid(Filter::Provider.name()));
    };
    let mut statement = db.conn().prepare(
        "SELECT office_id FROM provider_office WHERE provider_id = ?1 \
         UNION \
         SELECT office_id FROM resource_reservation \
         WHERE provider_id = ?1 AND role = ?2",
    )?;
    let offices: Vec<String> = statement
        .query_map(params![provider_id, HYGIENIST], |row| row.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let in_office_scope = offices.iter().any(|office| {
        held.contains(office) && office_id.is_none_or(|wanted| wanted == office.as_str())
    });
    if !in_office_scope {
        return Err(ReportError::Invalid(Filter::Provider.name()));
    }
    Ok(name)
}

fn load(
    db: &Db,
    office_id: Option<&str>,
    provider_id: Option<&str>,
    period: &Period,
) -> Result<Vec<Stored>, ReportError> {
    let mut statement = db.conn().prepare(
        "SELECT appointment.id, appointment.office_id, appointment.chart_id, chart.patient_id, \
                person.first_name, person.last_name, appointment.starts_local, \
                appointment.ends_local \
         FROM appointment \
         JOIN chart ON chart.id = appointment.chart_id \
         JOIN patient ON patient.id = chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         WHERE appointment.status = ?1 \
           AND substr(appointment.starts_local, 1, 10) BETWEEN ?4 AND ?5 \
           AND (?6 IS NULL OR appointment.office_id = ?6) \
           AND EXISTS ( \
             SELECT 1 FROM resource_reservation \
             WHERE resource_reservation.appointment_id = appointment.id \
               AND resource_reservation.role = ?2 \
               AND (?3 IS NULL OR resource_reservation.provider_id = ?3))",
    )?;
    let from = dates::date_text(period.from);
    let to = dates::date_text(period.to);
    let rows = statement
        .query_map(
            params![COMPLETED, HYGIENIST, provider_id, from, to, office_id],
            |row| {
                Ok(Stored {
                    appointment_id: row.get(0)?,
                    office_id: row.get(1)?,
                    chart_id: row.get(2)?,
                    patient_id: row.get(3)?,
                    first_name: row.get(4)?,
                    last_name: row.get(5)?,
                    starts_local: row.get(6)?,
                    ends_local: row.get(7)?,
                })
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

fn hygienist_name(
    db: &Db,
    appointment_id: &str,
    provider_id: Option<&str>,
) -> rusqlite::Result<String> {
    db.conn().query_row(
        "SELECT provider.name FROM resource_reservation \
         JOIN provider ON provider.id = resource_reservation.provider_id \
         WHERE resource_reservation.appointment_id = ?1 \
           AND resource_reservation.role = ?2 \
           AND (?3 IS NULL OR resource_reservation.provider_id = ?3) \
         ORDER BY resource_reservation.released_at IS NOT NULL, resource_reservation.id \
         LIMIT 1",
        params![appointment_id, HYGIENIST, provider_id],
        |row| row.get(0),
    )
}

fn next_hygiene(
    db: &Db,
    chart_id: &str,
    starts_local: &str,
    visit_on: NaiveDate,
) -> Result<Option<NextVisit>, ReportError> {
    let mut statement = db.conn().prepare(
        "SELECT appointment.starts_local, event.occurred_at \
         FROM appointment \
         JOIN resource_reservation reservation \
           ON reservation.appointment_id = appointment.id AND reservation.role = ?2 \
         JOIN appointment_event event \
           ON event.appointment_id = appointment.id AND event.type = ?3 \
         WHERE appointment.chart_id = ?1 AND appointment.starts_local > ?4 \
         ORDER BY appointment.starts_local, appointment.id, event.occurred_at",
    )?;
    let rows = statement
        .query_map(params![chart_id, HYGIENIST, BOOKED, starts_local], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, SqlInstant>(1)?.0))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (later_starts, occurred_at) in rows {
        let booked_on = local_time::the_practice_date_at(db, occurred_at)?;
        if booked_on > visit_on {
            continue;
        }
        return Ok(Some(NextVisit {
            on: date_of(&later_starts)?,
            booked_on,
        }));
    }
    Ok(None)
}

fn in_scope(
    held: &BTreeSet<String>,
    office_id: Option<&str>,
    period: &Period,
    row_office_id: &str,
    visit_on: NaiveDate,
) -> bool {
    held.contains(row_office_id)
        && office_id.is_none_or(|office| office == row_office_id)
        && (period.from..=period.to).contains(&visit_on)
}

fn hygiene_visits(
    db: &Db,
    held: &BTreeSet<String>,
    office_id: Option<&str>,
    provider_id: Option<&str>,
    period: &Period,
) -> Result<Vec<Visit>, ReportError> {
    let mut visits = Vec::new();
    for row in load(db, office_id, provider_id, period)? {
        let visit_on = date_of(&row.starts_local)?;
        if !in_scope(held, office_id, period, &row.office_id, visit_on) {
            continue;
        }
        let minutes = duration_minutes(&row.starts_local, &row.ends_local)?;
        visits.push(Visit {
            next: next_hygiene(db, &row.chart_id, &row.starts_local, visit_on)?,
            hygienist: hygienist_name(db, &row.appointment_id, provider_id)?,
            appointment_id: row.appointment_id,
            patient_id: row.patient_id,
            patient: patients::display_name(&row.first_name, &row.last_name),
            visit_on,
            minutes,
        });
    }
    visits.sort_by(|left, right| {
        (left.visit_on, left.appointment_id.as_str())
            .cmp(&(right.visit_on, right.appointment_id.as_str()))
    });
    Ok(visits)
}

fn hygienist_provider_ids(db: &Db, practice_id: &str) -> rusqlite::Result<BTreeSet<String>> {
    let mut statement = db
        .conn()
        .prepare("SELECT id FROM provider WHERE practice_id = ?1 AND provider_role = ?2")?;
    statement
        .query_map(params![practice_id, HYGIENIST], |row| row.get(0))?
        .collect()
}

fn production_net_cents(
    db: &Db,
    held: &BTreeSet<String>,
    office_id: Option<&str>,
    provider_id: Option<&str>,
    period: &Period,
) -> Result<(i64, i64), ReportError> {
    let practice_id = local_time::the_practice_id(db)?;
    let hygienists = hygienist_provider_ids(db, &practice_id)?;
    let scope = ReportScope {
        practice_id: &practice_id,
        as_of: period.to,
        office_id,
    };
    let mut hygiene_net = 0;
    let mut practice_net = 0;
    for (selection, sign) in PRODUCTION_SIDES {
        let lines = lines_at(
            selected_lines(db, &scope, Some(period.from), selection)?,
            held,
        );
        for line in lines {
            let signed = line.amount_cents * sign;
            practice_net += signed;
            let matches_hygiene = match provider_id {
                Some(wanted) => line.provider_id.as_deref() == Some(wanted),
                None => line
                    .provider_id
                    .as_deref()
                    .is_some_and(|provider| hygienists.contains(provider)),
            };
            if matches_hygiene {
                hygiene_net += signed;
            }
        }
    }
    Ok((hygiene_net, practice_net))
}

fn failed_appointment_counts(
    db: &Db,
    held: &BTreeSet<String>,
    office_id: Option<&str>,
    provider_id: Option<&str>,
    period: &Period,
) -> Result<(i64, i64), ReportError> {
    let mut statement = db.conn().prepare(
        "SELECT appointment.office_id, appointment.starts_local, appointment.status \
         FROM appointment \
         WHERE appointment.status IN (?1, ?2, ?3, ?4) \
           AND substr(appointment.starts_local, 1, 10) BETWEEN ?7 AND ?8 \
           AND (?9 IS NULL OR appointment.office_id = ?9) \
           AND NOT EXISTS ( \
             SELECT 1 FROM appointment replacement \
             WHERE replacement.replaces_appointment_id = appointment.id) \
           AND EXISTS ( \
             SELECT 1 FROM resource_reservation \
             WHERE resource_reservation.appointment_id = appointment.id \
               AND resource_reservation.role = ?5 \
               AND (?6 IS NULL OR resource_reservation.provider_id = ?6))",
    )?;
    let from = dates::date_text(period.from);
    let to = dates::date_text(period.to);
    let rows = statement
        .query_map(
            params![
                SCHEDULED,
                COMPLETED,
                CANCELLED,
                NO_SHOW,
                HYGIENIST,
                provider_id,
                from,
                to,
                office_id
            ],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut failed = 0;
    let mut total = 0;
    for (row_office_id, starts_local, status) in rows {
        let visit_on = date_of(&starts_local)?;
        if !in_scope(held, office_id, period, &row_office_id, visit_on) {
            continue;
        }
        total += 1;
        if status == CANCELLED || status == NO_SHOW {
            failed += 1;
        }
    }
    Ok((failed, total))
}

fn active_hygienists_on(db: &Db, office_id: &str, on: NaiveDate) -> rusqlite::Result<Vec<String>> {
    let mut statement = db.conn().prepare(
        "SELECT DISTINCT provider.id \
         FROM provider \
         JOIN provider_office ON provider_office.provider_id = provider.id \
         JOIN office ON office.id = provider_office.office_id \
         WHERE provider_office.office_id = ?1 \
           AND provider.practice_id = office.practice_id \
           AND provider.provider_role = ?2 \
           AND provider_office.effective_from <= ?3 \
           AND (provider_office.effective_to IS NULL OR ?3 < provider_office.effective_to) \
           AND (provider.terminated_on IS NULL OR provider.terminated_on >= ?3) \
         ORDER BY provider.id",
    )?;
    statement
        .query_map(params![office_id, HYGIENIST, SqlDate(on)], |row| row.get(0))?
        .collect()
}

fn provider_blockouts(
    db: &Db,
    office_id: &str,
    provider_id: &str,
    window_start: NaiveDateTime,
    window_end: NaiveDateTime,
) -> Result<Vec<availability::Segment>, ReportError> {
    let mut statement = db.conn().prepare_cached(
        "SELECT starts_at, ends_at
         FROM resource_reservation
         WHERE appointment_id IS NULL
           AND released_at IS NULL
           AND office_id = ?1
           AND provider_id = ?2
           AND ends_at > ?3
           AND starts_at < ?4
         ORDER BY starts_at, ends_at",
    )?;
    let rows = statement.query_map(
        params![
            office_id,
            provider_id,
            SqlInstant(window_start),
            SqlInstant(window_end)
        ],
        |row| {
            let starts_at: SqlInstant = row.get(0)?;
            let ends_at: SqlInstant = row.get(1)?;
            Ok(availability::Segment {
                starts_at: starts_at.0,
                ends_at: ends_at.0,
            })
        },
    )?;
    let mut segments = Vec::new();
    for row in rows {
        segments.push(row?);
    }
    Ok(segments)
}

fn subtract_one_blockout(
    segments: Vec<availability::Segment>,
    block: &availability::Segment,
) -> Vec<availability::Segment> {
    if block.ends_at <= block.starts_at {
        return segments;
    }
    let mut out = Vec::with_capacity(segments.len());
    for seg in segments {
        if seg.ends_at <= seg.starts_at {
            continue;
        }
        if block.ends_at <= seg.starts_at || block.starts_at >= seg.ends_at {
            out.push(seg);
            continue;
        }
        if seg.starts_at < block.starts_at {
            out.push(availability::Segment {
                starts_at: seg.starts_at,
                ends_at: block.starts_at,
            });
        }
        if block.ends_at < seg.ends_at {
            out.push(availability::Segment {
                starts_at: block.ends_at,
                ends_at: seg.ends_at,
            });
        }
    }
    out
}

fn subtract_intervals(
    available: &[availability::Segment],
    blocked: &[availability::Segment],
) -> Vec<availability::Segment> {
    let mut remaining = available.to_vec();
    for block in blocked {
        remaining = subtract_one_blockout(remaining, block);
    }
    remaining.sort_by_key(|seg| (seg.starts_at, seg.ends_at));
    remaining
}

fn merged_minutes(intervals: &[availability::Segment]) -> i64 {
    let mut total = 0;
    let mut current: Option<(NaiveDateTime, NaiveDateTime)> = None;
    for segment in intervals {
        if segment.ends_at <= segment.starts_at {
            continue;
        }
        match current {
            Some((start, end)) if segment.starts_at <= end => {
                current = Some((start, end.max(segment.ends_at)));
            }
            Some((start, end)) => {
                total += (end - start).num_minutes();
                current = Some((segment.starts_at, segment.ends_at));
            }
            None => current = Some((segment.starts_at, segment.ends_at)),
        }
    }
    if let Some((start, end)) = current {
        total += (end - start).num_minutes();
    }
    total
}

fn provider_day_minutes(
    db: &Db,
    office_id: &str,
    provider_id: &str,
    day: NaiveDate,
) -> Result<i64, ReportError> {
    let intervals = availability::available_intervals(
        db,
        AvailabilityColumn::Provider,
        provider_id,
        office_id,
        day,
    )?;
    let (Some(window_start), Some(window_end)) = (
        intervals.iter().map(|seg| seg.starts_at).min(),
        intervals.iter().map(|seg| seg.ends_at).max(),
    ) else {
        return Ok(0);
    };
    let blocked = provider_blockouts(db, office_id, provider_id, window_start, window_end)?;
    let net = subtract_intervals(&intervals, &blocked);
    Ok(merged_minutes(&net))
}

fn office_available_minutes(
    db: &Db,
    office_id: &str,
    provider_filter: Option<&str>,
    period: &Period,
) -> Result<i64, ReportError> {
    let mut total = 0;
    let mut day = period.from;
    loop {
        if availability::office_open_on(db, office_id, day)? {
            for provider_id in active_hygienists_on(db, office_id, day)? {
                if provider_filter.is_some_and(|wanted| wanted != provider_id.as_str()) {
                    continue;
                }
                total += provider_day_minutes(db, office_id, &provider_id, day)?;
            }
        }
        if day >= period.to {
            break;
        }
        let Some(next) = day.succ_opt() else {
            break;
        };
        day = next;
    }
    Ok(total)
}

fn available_hygienist_minutes(
    db: &Db,
    held: &BTreeSet<String>,
    office_id: Option<&str>,
    provider_id: Option<&str>,
    period: &Period,
) -> Result<i64, ReportError> {
    let mut total = 0;
    for office in held {
        if office_id.is_some_and(|wanted| wanted != office.as_str()) {
            continue;
        }
        total += office_available_minutes(db, office, provider_id, period)?;
    }
    Ok(total)
}

fn format_dollars(cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    let magnitude = cents.unsigned_abs();
    format!("{sign}${}.{:02}", magnitude / 100, magnitude % 100)
}

fn percent_cell(numerator: i64, denominator: i64) -> Cell {
    if denominator <= 0 {
        return Cell::Empty;
    }
    let abs_num = i128::from(numerator).abs();
    let den = i128::from(denominator);
    let tenths = (abs_num * 1000 + den / 2) / den;
    let sign = if numerator < 0 && tenths > 0 { "-" } else { "" };
    Cell::Text(format!("{sign}{}.{}%", tenths / 10, tenths % 10))
}

fn patients_per_hour_cell(visits: i64, available_minutes: i64) -> Cell {
    if available_minutes <= 0 {
        return Cell::Empty;
    }
    let num = i128::from(visits) * 6000;
    let den = i128::from(available_minutes);
    let hundredths = (num + den / 2) / den;
    Cell::Text(format!("{}.{:02} / hr", hundredths / 100, hundredths % 100))
}

fn count_words(count: i64, singular: &str, plural: &str) -> String {
    if count == 1 {
        format!("1 {singular}")
    } else {
        format!("{count} {plural}")
    }
}

fn hours_words(available_minutes: i64) -> String {
    let tenths = (i128::from(available_minutes) * 10 + 30) / 60;
    format!("{}.{} available hygiene hours", tenths / 10, tenths % 10)
}

fn numerator_words(count: i64) -> String {
    format!("{count} of those visits where the patient left with a later hygiene visit booked")
}

fn denominator_words(count: i64) -> String {
    format!("{count} completed hygiene visits in the period")
}

fn summary_row(
    key: &str,
    measure: &str,
    value: Cell,
    numerator: String,
    denominator: String,
    drill: Option<&str>,
) -> Row {
    Row {
        key: key.to_string(),
        cells: vec![
            Cell::Text(measure.to_string()),
            value,
            Cell::Text(numerator),
            Cell::Text(denominator),
        ],
        drill: drill.map(str::to_string),
        patient_id: None,
    }
}

fn summary_rows(metrics: &SummaryMetrics) -> Vec<Row> {
    vec![
        summary_row(
            PRODUCTION_SHARE,
            "Hygiene production share",
            percent_cell(metrics.hygiene_net_cents, metrics.practice_net_cents),
            format!(
                "{} hygiene net production",
                format_dollars(metrics.hygiene_net_cents)
            ),
            format!(
                "{} total practice net production",
                format_dollars(metrics.practice_net_cents)
            ),
            None,
        ),
        summary_row(
            RATE,
            "Reappointment rate",
            percent_cell(metrics.reappointed, metrics.completed_visits),
            numerator_words(metrics.reappointed),
            denominator_words(metrics.completed_visits),
            Some(RATE),
        ),
        summary_row(
            FAILED,
            "Failed appointments",
            percent_cell(
                metrics.failed_appointments,
                metrics.non_replaced_appointments,
            ),
            count_words(
                metrics.failed_appointments,
                "cancelled or no-show hygiene appointment",
                "cancelled or no-show hygiene appointments",
            ),
            count_words(
                metrics.non_replaced_appointments,
                "non-replaced hygiene appointment",
                "non-replaced hygiene appointments",
            ),
            None,
        ),
        summary_row(
            UTILIZATION,
            "Chair utilization",
            percent_cell(metrics.completed_minutes, metrics.available_minutes),
            count_words(
                metrics.completed_minutes,
                "completed hygiene minute",
                "completed hygiene minutes",
            ),
            count_words(
                metrics.available_minutes,
                "available hygiene minute",
                "available hygiene minutes",
            ),
            None,
        ),
        summary_row(
            PATIENTS_PER_HOUR,
            "Patients per available hygiene hour",
            patients_per_hour_cell(metrics.completed_visits, metrics.available_minutes),
            count_words(
                metrics.completed_visits,
                "completed hygiene visit",
                "completed hygiene visits",
            ),
            hours_words(metrics.available_minutes),
            None,
        ),
    ]
}

fn date_cell(date: Option<NaiveDate>) -> Cell {
    date.map(|day| Cell::Text(dates::date_text(day)))
        .unwrap_or(Cell::Empty)
}

fn drill_row(visit: &Visit) -> Row {
    let yes = visit.next.is_some();
    Row {
        key: visit.appointment_id.clone(),
        cells: vec![
            Cell::Text(visit.patient.clone()),
            Cell::Text(dates::date_text(visit.visit_on)),
            Cell::Text(visit.hygienist.clone()),
            Cell::Text(if yes { "Yes" } else { "No" }.to_string()),
            date_cell(visit.next.as_ref().map(|next| next.on)),
            date_cell(visit.next.as_ref().map(|next| next.booked_on)),
        ],
        drill: None,
        patient_id: Some(visit.patient_id.clone()),
    }
}

fn summary_metrics(
    db: &Db,
    held: &BTreeSet<String>,
    office_id: Option<&str>,
    provider_id: Option<&str>,
    period: &Period,
    visits: &[Visit],
) -> Result<SummaryMetrics, ReportError> {
    let (hygiene_net_cents, practice_net_cents) =
        production_net_cents(db, held, office_id, provider_id, period)?;
    let (failed_appointments, non_replaced_appointments) =
        failed_appointment_counts(db, held, office_id, provider_id, period)?;
    let available_minutes = available_hygienist_minutes(db, held, office_id, provider_id, period)?;
    Ok(SummaryMetrics {
        hygiene_net_cents,
        practice_net_cents,
        reappointed: visits.iter().filter(|visit| visit.next.is_some()).count() as i64,
        completed_visits: visits.len() as i64,
        failed_appointments,
        non_replaced_appointments,
        completed_minutes: visits.iter().map(|visit| visit.minutes).sum(),
        available_minutes,
    })
}

fn run(
    db: &Db,
    _reader: &Reader,
    held: &BTreeSet<String>,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    if let Some(token) = &request.drill
        && token != RATE
    {
        return Err(ReportError::Invalid("drill"));
    }
    let period = request
        .resolve_period(db, DEF.default_period)?
        .ok_or(ReportError::InvalidDate)?;
    let office_id = request.office_id.as_deref();
    let provider_id = request.provider_id.as_deref();
    let filters = match provider_id {
        Some(id) => {
            let label = validate_hygienist_provider(db, held, office_id, id)?;
            vec![AppliedFilter {
                name: Filter::Provider.name().to_string(),
                value: id.to_string(),
                label,
            }]
        }
        None => Vec::new(),
    };
    let visits = hygiene_visits(db, held, office_id, provider_id, &period)?;
    let drilled = request.drill.is_some();
    let rows = if drilled {
        visits.iter().map(drill_row).collect()
    } else {
        summary_rows(&summary_metrics(
            db,
            held,
            office_id,
            provider_id,
            &period,
            &visits,
        )?)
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
        filters,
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
