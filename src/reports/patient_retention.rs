use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Days, Months, NaiveDate, NaiveDateTime};
use rusqlite::{OptionalExtension, params};

use crate::commands::Reader;
use crate::dates::{self, SqlDate, date_text};
use crate::db::Db;
use crate::history::ACTIVE_STATUS;
use crate::local_time;
use crate::outreach::OutreachReason;
use crate::patients::display_name;
use crate::permissions::Permission;
use crate::visit_state::AppointmentStatus;

use super::common::{BASIS_POINTS_SCALE, basis_points_cell};
use super::model::{
    AppliedFilter, Cell, Column, ColumnKind, DefaultPeriod, Definition, Filter, Report, ReportDef,
    ReportError, ReportGroup, ReportRequest, Row,
};

const NAME: &str = "patient_retention";
const DRILL_PREFIX: &str = "bucket:";
const DENTIST: &str = "dentist";
const HYGIENIST: &str = "hygienist";
const ACTIVE_MONTHS: u32 = 12;
const LAPSED_MONTHS: u32 = 18;

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: '0',
    title: "Patient retention",
    group: ReportGroup::Schedule,
    permission: Permission::ReportProduction,
    default_period: DefaultPeriod::None,
    filters: &[Filter::Provider],
    required_filters: &[],
    row_audit_table: Some("patient"),
    group_by: &[],
    run,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Segment {
    Active,
    Danger,
    Lapsed,
    Departed,
    ProviderSwitch,
}

impl Segment {
    const ALL: [Segment; 5] = [
        Segment::Active,
        Segment::Danger,
        Segment::Lapsed,
        Segment::Departed,
        Segment::ProviderSwitch,
    ];

    fn key(self) -> &'static str {
        match self {
            Segment::Active => "active",
            Segment::Danger => "danger",
            Segment::Lapsed => "lapsed",
            Segment::Departed => "departed",
            Segment::ProviderSwitch => "provider_switch",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Segment::Active => "Active (0–12 mo)",
            Segment::Danger => "Due / danger zone (12–18 mo)",
            Segment::Lapsed => "Lapsed (>18 mo)",
            Segment::Departed => "Confirmed departures",
            Segment::ProviderSwitch => "Intra-practice provider switch",
        }
    }

    fn is_retention_bucket(self) -> bool {
        matches!(self, Segment::Active | Segment::Danger | Segment::Lapsed)
    }

    fn parse_token(token: &str) -> Option<Segment> {
        let key = token.strip_prefix(DRILL_PREFIX)?;
        Segment::ALL.into_iter().find(|seg| seg.key() == key)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ProviderRef {
    id: String,
    name: String,
}

struct PatientRow {
    patient_id: String,
    chart_id: String,
    patient: String,
    home_office_id: String,
    outreach_stop: Option<OutreachReason>,
    deceased_on: Option<NaiveDate>,
}

struct ClassifiedPatient {
    patient_id: String,
    patient: String,
    retention_bucket: Option<Segment>,
    departed: bool,
    provider_switched: bool,
    last_visit: Option<NaiveDate>,
    last_provider: Option<ProviderRef>,
    prior_provider: Option<ProviderRef>,
    future_visit: Option<NaiveDate>,
    status_note: Option<String>,
}

impl ClassifiedPatient {
    fn in_segment(&self, segment: Segment) -> bool {
        match segment {
            Segment::Active | Segment::Danger | Segment::Lapsed => {
                self.retention_bucket == Some(segment)
            }
            Segment::Departed => self.departed,
            Segment::ProviderSwitch => self.provider_switched,
        }
    }
}

fn summary_columns() -> Vec<Column> {
    vec![
        Column::new("segment", "Segment", ColumnKind::Text, None, false),
        Column::new("patients", "Patients", ColumnKind::Count, None, false),
        Column::new(
            "share",
            "Retention share",
            ColumnKind::Percent,
            Some("share of active, danger-zone, and lapsed living patients"),
            false,
        ),
        Column::new(
            "future_booked",
            "Future visit booked",
            ColumnKind::Count,
            None,
            false,
        ),
    ]
}

fn drill_columns() -> Vec<Column> {
    vec![
        Column::new("patient", "Patient", ColumnKind::Text, None, true),
        Column::new("last_visit", "Last visit", ColumnKind::Date, None, false),
        Column::new(
            "last_provider",
            "Last provider",
            ColumnKind::Text,
            None,
            false,
        ),
        Column::new(
            "prior_provider",
            "Prior provider",
            ColumnKind::Text,
            None,
            false,
        ),
        Column::new(
            "future_visit",
            "Future visit",
            ColumnKind::Date,
            None,
            false,
        ),
        Column::new("status_note", "Status", ColumnKind::Text, None, false),
    ]
}

fn definitions() -> Vec<Definition> {
    [
        (
            "Active (0–12 mo)",
            "Active, living patients not flagged as departed whose latest completed visit occurred within the last 12 months of the office's local date.",
        ),
        (
            "Due / danger zone (12–18 mo)",
            "Active, living patients not flagged as departed whose latest completed visit was at least 12 months ago and up to 18 months ago.",
        ),
        (
            "Lapsed (>18 mo)",
            "Active, living patients not flagged as departed whose latest completed visit was more than 18 months ago.",
        ),
        (
            "Confirmed departures",
            "Active patient records with a deceased date or outreach stop for moved, deceased, or do not contact. Declining recall alone is not treated as departure.",
        ),
        (
            "Intra-practice provider switch",
            "Non-departed patients seen in the last 18 months whose prior completed visit in the preceding 18 months had a different primary provider, distinguishing internal handoffs from attrition.",
        ),
    ]
    .into_iter()
    .map(|(term, text)| Definition {
        term: term.to_string(),
        text: text.to_string(),
    })
    .collect()
}

fn validate_provider(db: &Db, provider_id: &str) -> Result<String, ReportError> {
    let practice_id = local_time::the_practice_id(db)?;
    let name: Option<String> = db
        .conn()
        .query_row(
            "SELECT name FROM provider WHERE id = ?1 AND practice_id = ?2",
            params![provider_id, practice_id],
            |row| row.get(0),
        )
        .optional()?;
    name.ok_or(ReportError::Invalid(Filter::Provider.name()))
}

fn load_patients(db: &Db) -> rusqlite::Result<Vec<PatientRow>> {
    let mut statement = db.conn().prepare(
        "SELECT patient.id, chart.id, person.first_name, person.last_name, \
                patient.home_office_id, patient.outreach_stop, person.deceased_on \
         FROM patient \
         JOIN person ON person.id = patient.person_id \
         JOIN chart ON chart.patient_id = patient.id \
                   AND chart.role = 'office' \
                   AND chart.record_state = ?1 \
         WHERE patient.record_state = ?1",
    )?;
    statement
        .query_map(params![ACTIVE_STATUS], |row| {
            let stop: Option<OutreachReason> = row.get(5)?;
            let deceased: Option<SqlDate> = row.get(6)?;
            Ok(PatientRow {
                patient_id: row.get(0)?,
                chart_id: row.get(1)?,
                patient: display_name(&row.get::<_, String>(2)?, &row.get::<_, String>(3)?),
                home_office_id: row.get(4)?,
                outreach_stop: stop,
                deceased_on: deceased.map(|date| date.0),
            })
        })?
        .collect()
}

fn load_completed_visits_by_chart(
    db: &Db,
) -> rusqlite::Result<BTreeMap<String, Vec<(String, NaiveDate)>>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT appointment.chart_id, appointment.id, substr(appointment.starts_local, 1, 10) \
         FROM appointment \
         JOIN chart ON chart.id = appointment.chart_id \
                   AND chart.role = 'office' \
                   AND chart.record_state = ?1 \
         WHERE appointment.status = ?2 \
         ORDER BY appointment.chart_id, appointment.starts_local DESC, appointment.id DESC",
    )?;
    let mut rows = statement.query(params![
        ACTIVE_STATUS,
        AppointmentStatus::Completed.as_str()
    ])?;
    let mut by_chart: BTreeMap<String, Vec<(String, NaiveDate)>> = BTreeMap::new();
    while let Some(row) = rows.next()? {
        let chart_id: String = row.get(0)?;
        let appointment_id: String = row.get(1)?;
        let date_str: String = row.get(2)?;
        if let Some(day) = dates::parse_date(&date_str) {
            by_chart
                .entry(chart_id)
                .or_default()
                .push((appointment_id, day));
        }
    }
    Ok(by_chart)
}

fn load_completed_primary_providers(
    db: &Db,
) -> rusqlite::Result<BTreeMap<String, ProviderRef>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT r.appointment_id, p.id, p.name \
         FROM resource_reservation r \
         JOIN provider p ON p.id = r.provider_id \
         JOIN appointment a ON a.id = r.appointment_id \
         WHERE a.status = ?1 \
           AND r.released_at IS NULL \
           AND r.role IN (?2, ?3) \
         ORDER BY r.appointment_id, \
                  CASE r.role WHEN ?2 THEN 0 ELSE 1 END, \
                  p.id",
    )?;
    let mut rows = statement.query(params![
        AppointmentStatus::Completed.as_str(),
        DENTIST,
        HYGIENIST
    ])?;
    let mut providers: BTreeMap<String, ProviderRef> = BTreeMap::new();
    while let Some(row) = rows.next()? {
        let appointment_id: String = row.get(0)?;
        let provider_id: String = row.get(1)?;
        let provider_name: String = row.get(2)?;
        providers.entry(appointment_id).or_insert(ProviderRef {
            id: provider_id,
            name: provider_name,
        });
    }
    Ok(providers)
}

fn load_next_visits_by_chart(
    db: &Db,
    now_utc: NaiveDateTime,
) -> rusqlite::Result<BTreeMap<String, (NaiveDateTime, String, NaiveDate)>> {
    let min_local_day = date_text(now_utc.date() - Days::new(1));
    let mut statement = db.conn().prepare_cached(
        "SELECT target.id, a.id, a.starts_local, a.starts_local || a.start_utc_offset \
         FROM appointment a \
         JOIN chart source ON source.id = a.chart_id \
         JOIN chart target ON target.patient_id = source.patient_id \
           AND target.role = 'office' AND target.record_state = ?1 \
         WHERE (source.role = 'office' OR (source.role = 'merged' AND source.record_state = ?1)) \
           AND a.status NOT IN (?2, ?3) \
           AND a.starts_local >= ?4",
    )?;
    let mut rows = statement.query(params![
        ACTIVE_STATUS,
        AppointmentStatus::Cancelled.as_str(),
        AppointmentStatus::NoShow.as_str(),
        min_local_day,
    ])?;
    let mut next_by_chart: BTreeMap<String, (NaiveDateTime, String, NaiveDate)> = BTreeMap::new();
    while let Some(row) = rows.next()? {
        let chart_id: String = row.get(0)?;
        let appointment_id: String = row.get(1)?;
        let starts_local: String = row.get(2)?;
        let starts_rfc3339: String = row.get(3)?;
        let starts_utc = DateTime::parse_from_rfc3339(&starts_rfc3339)
            .map(|instant| instant.naive_utc())
            .map_err(|failure| {
                rusqlite::Error::FromSqlConversionFailure(
                    3,
                    rusqlite::types::Type::Text,
                    Box::new(failure),
                )
            })?;
        if starts_utc < now_utc {
            continue;
        }
        let local_day = dates::parse_local_datetime(&starts_local)
            .map(|dt| dt.date())
            .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        let entry = next_by_chart
            .entry(chart_id)
            .or_insert((starts_utc, appointment_id.clone(), local_day));
        if (&starts_utc, &appointment_id) < (&entry.0, &entry.1) {
            *entry = (starts_utc, appointment_id, local_day);
        }
    }
    Ok(next_by_chart)
}

fn departure_note(
    deceased_on: Option<NaiveDate>,
    outreach_stop: Option<OutreachReason>,
) -> Option<String> {
    if let Some(date) = deceased_on {
        return Some(format!("Deceased ({})", date_text(date)));
    }
    match outreach_stop {
        Some(OutreachReason::Moved) => Some("Moved".to_string()),
        Some(OutreachReason::Deceased) => Some("Deceased".to_string()),
        Some(OutreachReason::DoNotContact) => Some("Do not contact".to_string()),
        Some(OutreachReason::DeclinedRecall) | None => None,
    }
}

fn office_today(
    db: &Db,
    cache: &mut BTreeMap<String, NaiveDate>,
    office_id: &str,
) -> Result<NaiveDate, ReportError> {
    if let Some(today) = cache.get(office_id) {
        return Ok(*today);
    }
    let today = local_time::local_today(db, office_id)?;
    cache.entry(office_id.to_string()).or_insert(today);
    Ok(today)
}

struct RetentionLookups<'a> {
    completed_visits: &'a BTreeMap<String, Vec<(String, NaiveDate)>>,
    primary_providers: &'a BTreeMap<String, ProviderRef>,
    next_visits: &'a BTreeMap<String, (NaiveDateTime, String, NaiveDate)>,
}

fn classify_patient(
    lookups: &RetentionLookups<'_>,
    row: PatientRow,
    today: NaiveDate,
    provider_filter: Option<&str>,
) -> Result<Option<ClassifiedPatient>, ReportError> {
    let note = departure_note(row.deceased_on, row.outreach_stop);
    let departed = note.is_some();
    let completed = lookups
        .completed_visits
        .get(&row.chart_id)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let latest = completed.first().cloned();
    if !departed && latest.is_none() {
        return Ok(None);
    }

    let last_provider = latest
        .as_ref()
        .and_then(|(appt_id, _)| lookups.primary_providers.get(appt_id).cloned());
    if let Some(wanted) = provider_filter
        && last_provider.as_ref().map(|p| p.id.as_str()) != Some(wanted)
    {
        return Ok(None);
    }

    let last_visit = latest.as_ref().map(|(_, date)| *date);
    let retention_bucket = if departed {
        None
    } else if let Some(visit_date) = last_visit {
        let Some(active_cutoff) = today.checked_sub_months(Months::new(ACTIVE_MONTHS)) else {
            return Err(ReportError::InvalidDate);
        };
        let Some(lapsed_cutoff) = today.checked_sub_months(Months::new(LAPSED_MONTHS)) else {
            return Err(ReportError::InvalidDate);
        };
        if visit_date >= active_cutoff {
            Some(Segment::Active)
        } else if visit_date >= lapsed_cutoff {
            Some(Segment::Danger)
        } else {
            Some(Segment::Lapsed)
        }
    } else {
        None
    };

    let mut prior_provider = None;
    let mut provider_switched = false;
    if !departed
        && matches!(retention_bucket, Some(Segment::Active | Segment::Danger))
        && let (Some(latest_day), Some(latest_prov)) = (last_visit, &last_provider)
    {
        let Some(prior_window_start) = latest_day.checked_sub_months(Months::new(LAPSED_MONTHS))
        else {
            return Err(ReportError::InvalidDate);
        };
        for (prev_appt_id, prev_day) in completed.iter().skip(1) {
            if *prev_day >= latest_day || *prev_day < prior_window_start {
                continue;
            }
            if let Some(prev_prov) = lookups.primary_providers.get(prev_appt_id) {
                prior_provider = Some(prev_prov.clone());
                provider_switched = prev_prov.id != latest_prov.id;
                break;
            }
        }
    }

    let future_visit = lookups
        .next_visits
        .get(&row.chart_id)
        .map(|(_, _, day)| *day);
    let status_note = note.or_else(|| {
        if row.outreach_stop == Some(OutreachReason::DeclinedRecall) {
            Some("Declined recall".to_string())
        } else {
            None
        }
    });

    Ok(Some(ClassifiedPatient {
        patient_id: row.patient_id,
        patient: row.patient,
        retention_bucket,
        departed,
        provider_switched,
        last_visit,
        last_provider,
        prior_provider,
        future_visit,
        status_note,
    }))
}

fn summary_report(
    db: &Db,
    request: &ReportRequest,
    filters: Vec<AppliedFilter>,
    patients: &[ClassifiedPatient],
) -> Report {
    let mut retention_total = 0i64;
    let mut retention_future = 0i64;
    for seg in [Segment::Active, Segment::Danger, Segment::Lapsed] {
        retention_total += patients.iter().filter(|p| p.in_segment(seg)).count() as i64;
        retention_future += patients
            .iter()
            .filter(|p| p.in_segment(seg) && p.future_visit.is_some())
            .count() as i64;
    }
    let rows = Segment::ALL
        .into_iter()
        .map(|seg| {
            let matches: Vec<&ClassifiedPatient> =
                patients.iter().filter(|p| p.in_segment(seg)).collect();
            let count = matches.len() as i64;
            let future = matches.iter().filter(|p| p.future_visit.is_some()).count() as i64;
            let share = if seg.is_retention_bucket() {
                basis_points_cell(count, retention_total)
            } else {
                Cell::Empty
            };
            Row {
                key: seg.key().to_string(),
                cells: vec![
                    Cell::Text(seg.label().to_string()),
                    Cell::Number(count),
                    share,
                    Cell::Number(future),
                ],
                drill: Some(format!("{DRILL_PREFIX}{}", seg.key())),
                patient_id: None,
            }
        })
        .collect();
    let total_share = if retention_total > 0 {
        Cell::Number(BASIS_POINTS_SCALE as i64)
    } else {
        Cell::Empty
    };
    Report {
        name: NAME.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period: None,
        office_id: request.office_id.clone(),
        filters,
        columns: summary_columns(),
        rows,
        totals: Some(vec![
            Cell::Empty,
            Cell::Number(retention_total),
            total_share,
            Cell::Number(retention_future),
        ]),
        totals_drill: None,
        definitions: definitions(),
        drilled: false,
    }
}

fn drill_report(
    db: &Db,
    request: &ReportRequest,
    filters: Vec<AppliedFilter>,
    segment: Segment,
    patients: &[ClassifiedPatient],
) -> Report {
    let mut listed: Vec<&ClassifiedPatient> =
        patients.iter().filter(|p| p.in_segment(segment)).collect();
    listed.sort_by(|left, right| {
        (left.last_visit, &left.patient, &left.patient_id).cmp(&(
            right.last_visit,
            &right.patient,
            &right.patient_id,
        ))
    });
    let rows = listed
        .into_iter()
        .map(|p| Row {
            key: p.patient_id.clone(),
            cells: vec![
                Cell::Text(p.patient.clone()),
                p.last_visit
                    .map_or(Cell::Empty, |d| Cell::Text(date_text(d))),
                p.last_provider
                    .as_ref()
                    .map_or(Cell::Empty, |prov| Cell::Text(prov.name.clone())),
                p.prior_provider
                    .as_ref()
                    .map_or(Cell::Empty, |prov| Cell::Text(prov.name.clone())),
                p.future_visit
                    .map_or(Cell::Empty, |d| Cell::Text(date_text(d))),
                p.status_note
                    .as_ref()
                    .map_or(Cell::Empty, |note| Cell::Text(note.clone())),
            ],
            drill: None,
            patient_id: Some(p.patient_id.clone()),
        })
        .collect();
    Report {
        name: NAME.to_string(),
        title: format!("{} · {}", DEF.title, segment.label()),
        generated_at: db.now_utc(),
        period: None,
        office_id: request.office_id.clone(),
        filters,
        columns: drill_columns(),
        rows,
        totals: None,
        totals_drill: None,
        definitions: definitions(),
        drilled: true,
    }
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
        .map(|token| Segment::parse_token(token).ok_or(ReportError::Invalid("drill")))
        .transpose()?;
    let filters = match request.provider_id.as_deref() {
        Some(provider_id) => vec![AppliedFilter {
            name: Filter::Provider.name().to_string(),
            value: provider_id.to_string(),
            label: validate_provider(db, provider_id)?,
        }],
        None => Vec::new(),
    };
    let completed_visits = load_completed_visits_by_chart(db)?;
    let primary_providers = load_completed_primary_providers(db)?;
    let next_visits = load_next_visits_by_chart(db, db.now_utc())?;
    let lookups = RetentionLookups {
        completed_visits: &completed_visits,
        primary_providers: &primary_providers,
        next_visits: &next_visits,
    };
    let mut today_cache = BTreeMap::new();
    let mut classified = Vec::new();
    for row in load_patients(db)? {
        if !held.contains(&row.home_office_id)
            || request
                .office_id
                .as_deref()
                .is_some_and(|wanted| row.home_office_id != wanted)
        {
            continue;
        }
        let today = office_today(db, &mut today_cache, &row.home_office_id)?;
        if let Some(item) = classify_patient(&lookups, row, today, request.provider_id.as_deref())?
        {
            classified.push(item);
        }
    }
    Ok(match drill {
        Some(segment) => drill_report(db, request, filters, segment, &classified),
        None => summary_report(db, request, filters, &classified),
    })
}
