use std::collections::BTreeSet;

use chrono::NaiveDate;
use rusqlite::params;

use crate::commands::Reader;
use crate::dates::{SqlDate, SqlInstant, date_text, parse_date};
use crate::db::Db;
use crate::history::ACTIVE_STATUS;
use crate::local_time;
use crate::online_intake::WebIntakeRequestState;
use crate::patients::display_name;
use crate::permissions::Permission;
use crate::visit_state::AppointmentStatus;

use super::model::{
    Cell, Column, ColumnKind, DefaultPeriod, Definition, Period, Report, ReportDef, ReportError,
    ReportGroup, ReportRequest, Row,
};

const NAME: &str = "inquiry_conversion";
const DRILL_PREFIX: &str = "channel:";
const RATE_SCALE: i128 = 10_000;

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: 'A',
    title: "Inquiry conversion",
    group: ReportGroup::Schedule,
    permission: Permission::ReportProduction,
    default_period: DefaultPeriod::LastMonth,
    filters: &[],
    required_filters: &[],
    row_audit_table: Some("patient"),
    group_by: &[],
    run,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Channel {
    WebIntake,
    IncomingReferral,
}

impl Channel {
    const ALL: [Channel; 2] = [Channel::WebIntake, Channel::IncomingReferral];

    fn key(self) -> &'static str {
        match self {
            Channel::WebIntake => "web_intake",
            Channel::IncomingReferral => "incoming_referral",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Channel::WebIntake => "Online intake requests",
            Channel::IncomingReferral => "Incoming referrals",
        }
    }

    fn parse_token(token: &str) -> Option<Self> {
        let key = token.strip_prefix(DRILL_PREFIX)?;
        Self::ALL.into_iter().find(|ch| ch.key() == key)
    }
}

struct InquiryItem {
    id: String,
    patient_id: Option<String>,
    lead: String,
    received_on: NaiveDate,
    source_detail: String,
    booked: bool,
    attended: bool,
    declined: bool,
    pending: bool,
    stage: &'static str,
    visit_date: Option<NaiveDate>,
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
        column("channel", "Channel", ColumnKind::Text, None, false),
        column("inquiries", "Inquiries", ColumnKind::Count, None, false),
        column("booked", "Booked", ColumnKind::Count, None, false),
        column("attended", "Attended", ColumnKind::Count, None, false),
        column("declined", "Declined", ColumnKind::Count, None, false),
        column("pending", "Pending", ColumnKind::Count, None, false),
        column(
            "book_rate",
            "Booked %",
            ColumnKind::Percent,
            Some("booked divided by inquiries"),
            false,
        ),
        column(
            "attend_rate",
            "Attended %",
            ColumnKind::Percent,
            Some("attended divided by inquiries"),
            false,
        ),
    ]
}

fn drill_columns() -> Vec<Column> {
    vec![
        column("lead", "Patient / Lead", ColumnKind::Text, None, true),
        column("received_on", "Received", ColumnKind::Date, None, false),
        column("source", "Detail", ColumnKind::Text, None, false),
        column("stage", "Stage", ColumnKind::Text, None, false),
        column("visit_date", "Visit date", ColumnKind::Date, None, false),
    ]
}

fn definitions() -> Vec<Definition> {
    [
        (
            "Online intake requests",
            "Patient-submitted web intake requests received on the office's local date inside the period.",
        ),
        (
            "Incoming referrals",
            "Active incoming specialist or colleague referrals whose received date fell inside the period.",
        ),
        (
            "Booked / Attended",
            "Accepted requests or referrals linked to a non-cancelled appointment (Booked) or completed visit (Attended).",
        ),
    ]
    .into_iter()
    .map(|(term, text)| Definition {
        term: term.to_string(),
        text: text.to_string(),
    })
    .collect()
}

fn rate_basis_points(numerator: i64, denominator: i64) -> Cell {
    if denominator <= 0 {
        return Cell::Empty;
    }
    Cell::Number(
        ((i128::from(numerator) * RATE_SCALE + i128::from(denominator) / 2)
            / i128::from(denominator)) as i64,
    )
}

fn patient_visit_after(
    db: &Db,
    patient_id: &str,
    office_id: &str,
    from_date: NaiveDate,
) -> Result<(bool, bool, Option<NaiveDate>), ReportError> {
    let from_text = date_text(from_date);
    let mut statement = db.conn().prepare(
        "SELECT appointment.status, substr(appointment.starts_local, 1, 10) \
         FROM appointment \
         JOIN chart ON chart.id = appointment.chart_id \
         WHERE chart.patient_id = ?1 \
           AND chart.role = 'office' \
           AND appointment.office_id = ?2 \
           AND appointment.status <> ?3 \
           AND substr(appointment.starts_local, 1, 10) >= ?4 \
         ORDER BY appointment.starts_local, appointment.id",
    )?;
    let rows: Vec<(String, String)> = statement
        .query_map(
            params![
                patient_id,
                office_id,
                AppointmentStatus::Cancelled.as_str(),
                from_text
            ],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?
        .collect::<rusqlite::Result<_>>()?;
    let mut first_booked: Option<NaiveDate> = None;
    for (status, day_text) in rows {
        let Some(day) = parse_date(&day_text) else {
            continue;
        };
        if status == AppointmentStatus::Completed.as_str() {
            return Ok((true, true, Some(day)));
        }
        if first_booked.is_none() {
            first_booked = Some(day);
        }
    }
    Ok((first_booked.is_some(), false, first_booked))
}

fn load_web_intake(
    db: &Db,
    held: &BTreeSet<String>,
    office_id: Option<&str>,
    period: &Period,
) -> Result<Vec<InquiryItem>, ReportError> {
    let mut statement = db.conn().prepare(
        "SELECT w.id, w.office_id, w.first_name, w.last_name, w.submitted_at, \
                w.status, w.patient_id, w.appointment_id, at.name, \
                a.status, substr(a.starts_local, 1, 10) \
         FROM web_intake_request w \
         JOIN appointment_type at ON at.id = w.requested_appointment_type_id \
         LEFT JOIN appointment a ON a.id = w.appointment_id \
         WHERE (?1 IS NULL OR w.office_id = ?1) \
         ORDER BY w.submitted_at, w.id",
    )?;
    struct Raw {
        id: String,
        office_id: String,
        lead: String,
        submitted_at: SqlInstant,
        status: WebIntakeRequestState,
        patient_id: Option<String>,
        type_name: String,
        appt_status: Option<String>,
        appt_day: Option<String>,
    }
    let raw: Vec<Raw> = statement
        .query_map(params![office_id], |row| {
            let status_raw: String = row.get(5)?;
            let status =
                WebIntakeRequestState::parse(&status_raw).ok_or(rusqlite::Error::InvalidQuery)?;
            Ok(Raw {
                id: row.get(0)?,
                office_id: row.get(1)?,
                lead: display_name(&row.get::<_, String>(2)?, &row.get::<_, String>(3)?),
                submitted_at: row.get(4)?,
                status,
                patient_id: row.get(6)?,
                type_name: row.get(8)?,
                appt_status: row.get(9)?,
                appt_day: row.get(10)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;

    let mut items = Vec::new();
    for row in raw {
        if !held.contains(&row.office_id) {
            continue;
        }
        let received_on = local_time::local_date_at(db, &row.office_id, row.submitted_at.0)?;
        if !(period.from..=period.to).contains(&received_on) {
            continue;
        }
        let mut booked = row.status == WebIntakeRequestState::Accepted;
        let mut attended =
            booked && row.appt_status.as_deref() == Some(AppointmentStatus::Completed.as_str());
        let mut visit_date = row.appt_day.as_deref().and_then(parse_date);
        if booked
            && !attended
            && let Some(pid) = row.patient_id.as_deref()
        {
            let (any_booked, any_attended, found_day) =
                patient_visit_after(db, pid, &row.office_id, received_on)?;
            booked |= any_booked;
            attended |= any_attended;
            if visit_date.is_none() || attended {
                visit_date = found_day.or(visit_date);
            }
        }
        let declined = row.status == WebIntakeRequestState::Declined;
        let pending = row.status == WebIntakeRequestState::Pending;
        let stage = if attended {
            "Attended"
        } else if booked {
            "Booked"
        } else if declined {
            "Declined"
        } else {
            "Pending"
        };
        items.push(InquiryItem {
            id: row.id,
            patient_id: row.patient_id,
            lead: row.lead,
            received_on,
            source_detail: row.type_name,
            booked,
            attended,
            declined,
            pending,
            stage,
            visit_date,
        });
    }
    Ok(items)
}

fn load_incoming_referrals(
    db: &Db,
    held: &BTreeSet<String>,
    office_id: Option<&str>,
    period: &Period,
) -> Result<Vec<InquiryItem>, ReportError> {
    let mut statement = db.conn().prepare(
        "SELECT r.id, r.patient_id, r.office_id, person.first_name, person.last_name, \
                r.received_on, rp.name \
         FROM incoming_referral r \
         JOIN patient ON patient.id = r.patient_id \
         JOIN person ON person.id = patient.person_id \
         JOIN referral_provider rp ON rp.id = r.referring_provider_id \
         WHERE patient.record_state = ?1 \
           AND r.received_on BETWEEN ?2 AND ?3 \
           AND (?4 IS NULL OR r.office_id = ?4) \
         ORDER BY r.received_on, r.id",
    )?;
    struct Raw {
        id: String,
        patient_id: String,
        office_id: String,
        lead: String,
        received_on: NaiveDate,
        referring_provider: String,
    }
    let raw: Vec<Raw> = statement
        .query_map(
            params![
                ACTIVE_STATUS,
                SqlDate(period.from),
                SqlDate(period.to),
                office_id
            ],
            |row| {
                Ok(Raw {
                    id: row.get(0)?,
                    patient_id: row.get(1)?,
                    office_id: row.get(2)?,
                    lead: display_name(&row.get::<_, String>(3)?, &row.get::<_, String>(4)?),
                    received_on: row.get::<_, SqlDate>(5)?.0,
                    referring_provider: row.get(6)?,
                })
            },
        )?
        .collect::<rusqlite::Result<_>>()?;

    let mut items = Vec::new();
    for row in raw {
        if !held.contains(&row.office_id) {
            continue;
        }
        let (booked, attended, visit_date) =
            patient_visit_after(db, &row.patient_id, &row.office_id, row.received_on)?;
        let stage = if attended {
            "Attended"
        } else if booked {
            "Booked"
        } else {
            "Pending"
        };
        items.push(InquiryItem {
            id: row.id,
            patient_id: Some(row.patient_id),
            lead: row.lead,
            received_on: row.received_on,
            source_detail: row.referring_provider,
            booked,
            attended,
            declined: false,
            pending: !booked,
            stage,
            visit_date,
        });
    }
    Ok(items)
}

fn counts_row(key: &str, label: &str, drill: Option<String>, items: &[InquiryItem]) -> Row {
    let inquiries = items.len() as i64;
    let booked = items.iter().filter(|i| i.booked).count() as i64;
    let attended = items.iter().filter(|i| i.attended).count() as i64;
    let declined = items.iter().filter(|i| i.declined).count() as i64;
    let pending = items.iter().filter(|i| i.pending).count() as i64;
    Row {
        key: key.to_string(),
        cells: vec![
            Cell::Text(label.to_string()),
            Cell::Number(inquiries),
            Cell::Number(booked),
            Cell::Number(attended),
            Cell::Number(declined),
            Cell::Number(pending),
            rate_basis_points(booked, inquiries),
            rate_basis_points(attended, inquiries),
        ],
        drill,
        patient_id: None,
    }
}

fn summary_totals(web: &[InquiryItem], referrals: &[InquiryItem]) -> Vec<Cell> {
    let inquiries = (web.len() + referrals.len()) as i64;
    let booked = web.iter().chain(referrals).filter(|i| i.booked).count() as i64;
    let attended = web.iter().chain(referrals).filter(|i| i.attended).count() as i64;
    let declined = web.iter().chain(referrals).filter(|i| i.declined).count() as i64;
    let pending = web.iter().chain(referrals).filter(|i| i.pending).count() as i64;
    vec![
        Cell::Empty,
        Cell::Number(inquiries),
        Cell::Number(booked),
        Cell::Number(attended),
        Cell::Number(declined),
        Cell::Number(pending),
        rate_basis_points(booked, inquiries),
        rate_basis_points(attended, inquiries),
    ]
}

fn drill_rows(mut items: Vec<InquiryItem>) -> Vec<Row> {
    items.sort_by(|left, right| {
        (left.received_on, &left.lead, &left.id).cmp(&(right.received_on, &right.lead, &right.id))
    });
    items
        .into_iter()
        .map(|item| Row {
            key: item.id,
            cells: vec![
                Cell::Text(item.lead),
                Cell::Text(date_text(item.received_on)),
                Cell::Text(item.source_detail),
                Cell::Text(item.stage.to_string()),
                item.visit_date
                    .map_or(Cell::Empty, |day| Cell::Text(date_text(day))),
            ],
            drill: None,
            patient_id: item.patient_id,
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
        .map(|token| Channel::parse_token(token).ok_or(ReportError::Invalid("drill")))
        .transpose()?;
    let period = request
        .resolve_period(db, DEF.default_period)?
        .ok_or(ReportError::InvalidDate)?;
    let web = load_web_intake(db, held, request.office_id.as_deref(), &period)?;
    let referrals = load_incoming_referrals(db, held, request.office_id.as_deref(), &period)?;
    let (title, columns, rows, totals) = match drill {
        Some(Channel::WebIntake) => (
            format!("{} · {}", DEF.title, Channel::WebIntake.label()),
            drill_columns(),
            drill_rows(web),
            None,
        ),
        Some(Channel::IncomingReferral) => (
            format!("{} · {}", DEF.title, Channel::IncomingReferral.label()),
            drill_columns(),
            drill_rows(referrals),
            None,
        ),
        None => (
            DEF.title.to_string(),
            summary_columns(),
            vec![
                counts_row(
                    Channel::WebIntake.key(),
                    Channel::WebIntake.label(),
                    Some(format!("{DRILL_PREFIX}{}", Channel::WebIntake.key())),
                    &web,
                ),
                counts_row(
                    Channel::IncomingReferral.key(),
                    Channel::IncomingReferral.label(),
                    Some(format!("{DRILL_PREFIX}{}", Channel::IncomingReferral.key())),
                    &referrals,
                ),
            ],
            Some(summary_totals(&web, &referrals)),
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
