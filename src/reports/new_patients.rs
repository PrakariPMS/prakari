use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};

use crate::commands::Reader;
use crate::dates::{SqlInstant, date_text, parse_date};
use crate::db::Db;
use crate::history::ACTIVE_STATUS;
use crate::local_time;
use crate::patients::display_name;
use crate::permissions::Permission;
use crate::schedule::BOOKED_EVENT;
use crate::visit_state::AppointmentStatus;

use super::model::{
    AppliedFilter, Cell, Column, ColumnKind, DefaultPeriod, Definition, Filter, GroupByOption,
    Period, Report, ReportDef, ReportError, ReportGroup, ReportRequest, Row,
};
use super::{
    DISCOUNT_LINES, LineSelection, PRODUCTION_LINES, ReportScope, WRITE_OFF_LINES, lines_at,
    selected_lines,
};

const NAME: &str = "new_patients";
const SOURCE_PREFIX: &str = "source:";
const PROVIDER_PREFIX: &str = "provider:";
const NONE_KEY: &str = "none";
const NOT_RECORDED: &str = "Not recorded";
const UNASSIGNED: &str = "Unassigned";
const GROUP_PROVIDER: &str = "provider";
const GROUP_PROVIDER_LABEL: &str = "By provider";
const DENTIST: &str = "dentist";
const HYGIENIST: &str = "hygienist";
const RATE_SCALE: i128 = 10_000;
const PRODUCTION_SIDES: [(&LineSelection, i64); 3] = [
    (&PRODUCTION_LINES, 1),
    (&WRITE_OFF_LINES, -1),
    (&DISCOUNT_LINES, -1),
];

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: 'j',
    title: "New patients",
    group: ReportGroup::Schedule,
    permission: Permission::ReportProduction,
    default_period: DefaultPeriod::LastMonth,
    filters: &[Filter::GroupBy],
    required_filters: &[],
    row_audit_table: Some("patient"),
    group_by: &[GroupByOption {
        value: GROUP_PROVIDER,
        label: GROUP_PROVIDER_LABEL,
    }],
    run,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Grouping {
    Source,
    Provider,
}

impl Grouping {
    fn parse(text: Option<&str>) -> Result<Self, ReportError> {
        match text {
            None => Ok(Self::Source),
            Some(GROUP_PROVIDER) => Ok(Self::Provider),
            Some(_) => Err(ReportError::Invalid(Filter::GroupBy.name())),
        }
    }
}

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
    first_visit: NaiveDate,
    provider_id: Option<String>,
    provider_name: Option<String>,
    net_production_cents: i64,
    pre_appointed: bool,
}

enum Target {
    Source(String),
    NoSource,
    Provider(String),
    NoProvider,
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

fn summary_columns(grouping: Grouping) -> Vec<Column> {
    let first = match grouping {
        Grouping::Source => column("source", "Source", ColumnKind::Text, None, false),
        Grouping::Provider => column("provider", "Provider", ColumnKind::Text, None, false),
    };
    vec![
        first,
        column(
            "new_patients",
            "New patients",
            ColumnKind::Count,
            None,
            false,
        ),
        column(
            "net_production",
            "Net production",
            ColumnKind::Money,
            Some(
                "fees less contractual write-offs and discounts posted in period for these new patients",
            ),
            false,
        ),
        column(
            "avg_production",
            "Avg / new patient",
            ColumnKind::Money,
            Some("net production divided by new patients"),
            false,
        ),
        column(
            "pre_appointed",
            "Pre-appointed",
            ColumnKind::Count,
            Some("follow-up non-cancelled visit booked on or before the first visit date"),
            false,
        ),
        column(
            "pre_appointed_rate",
            "Pre-appointed %",
            ColumnKind::Percent,
            None,
            false,
        ),
    ]
}

fn drill_columns() -> Vec<Column> {
    vec![
        column("patient", "Patient", ColumnKind::Text, None, true),
        column("first_visit", "First visit", ColumnKind::Date, None, false),
        column("provider", "Provider", ColumnKind::Text, None, false),
        column(
            "net_production",
            "Net production",
            ColumnKind::Money,
            None,
            false,
        ),
        column(
            "pre_appointed",
            "Pre-appointed",
            ColumnKind::Text,
            None,
            false,
        ),
        column(
            "also_mentioned",
            "Also mentioned",
            ColumnKind::Text,
            None,
            false,
        ),
    ]
}

fn definitions() -> Vec<Definition> {
    [
        (
            "New patient",
            "First completed visit falls in the period, whenever the record was created.",
        ),
        ("Source", "The one source on the patient's record."),
        (
            "Net production",
            "Fees less contractual write-offs and discounts posted in the period for these new patients.",
        ),
        (
            "Pre-appointed",
            "New patients who had a later non-cancelled appointment booked on or before their first completed visit date.",
        ),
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

struct StoredNewcomer {
    patient_id: String,
    chart_id: String,
    patient: String,
    source: Option<Source>,
    note: Option<String>,
    office_id: String,
    first_appointment_id: String,
    first_starts_local: String,
    first_visit: NaiveDate,
}

fn stored_newcomer(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredNewcomer> {
    let visit_day: String = row.get(9)?;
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
    Ok(StoredNewcomer {
        patient_id: row.get(0)?,
        chart_id: row.get(10)?,
        patient: display_name(&row.get::<_, String>(1)?, &row.get::<_, String>(2)?),
        source,
        note: row.get(6)?,
        office_id: row.get(7)?,
        first_appointment_id: row.get(8)?,
        first_starts_local: row.get(11)?,
        first_visit: parse_date(&visit_day).ok_or_else(|| invalid_column(9, "starts_local"))?,
    })
}

fn first_visits(
    db: &Db,
    office_id: Option<&str>,
    period: &Period,
) -> rusqlite::Result<Vec<StoredNewcomer>> {
    let from = date_text(period.from);
    let to = date_text(period.to);
    let mut statement = db.conn().prepare(
        "SELECT patient.id, person.first_name, person.last_name, \
                patient.referral_source_id, referral_source.name, referral_source.position, \
                patient.referral_note, first.office_id, first.id, \
                substr(first.starts_local, 1, 10), chart.id, first.starts_local \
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
         WHERE patient.record_state = ?1 \
           AND (?3 IS NULL OR first.office_id = ?3) \
           AND substr(first.starts_local, 1, 10) BETWEEN ?4 AND ?5",
    )?;
    statement
        .query_map(
            params![
                ACTIVE_STATUS,
                AppointmentStatus::Completed.as_str(),
                office_id,
                from,
                to
            ],
            stored_newcomer,
        )?
        .collect()
}

fn reserved_provider(
    db: &Db,
    appointment_id: &str,
    role: &str,
) -> rusqlite::Result<Option<(String, String)>> {
    db.conn()
        .query_row(
            "SELECT provider.id, provider.name \
             FROM resource_reservation \
             JOIN provider ON provider.id = resource_reservation.provider_id \
             WHERE resource_reservation.appointment_id = ?1 \
               AND resource_reservation.released_at IS NULL \
               AND resource_reservation.role = ?2 \
             ORDER BY provider.id LIMIT 1",
            params![appointment_id, role],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
}

fn primary_provider(db: &Db, appointment_id: &str) -> rusqlite::Result<Option<(String, String)>> {
    if let Some(dentist) = reserved_provider(db, appointment_id, DENTIST)? {
        return Ok(Some(dentist));
    }
    reserved_provider(db, appointment_id, HYGIENIST)
}

fn is_pre_appointed(
    db: &Db,
    chart_id: &str,
    first_starts_local: &str,
    first_visit: NaiveDate,
) -> Result<bool, ReportError> {
    let mut statement = db.conn().prepare(&format!(
        "SELECT event.occurred_at \
         FROM appointment \
         JOIN appointment_event event \
           ON event.appointment_id = appointment.id AND event.type = '{BOOKED_EVENT}' \
         WHERE appointment.chart_id = ?1 \
           AND appointment.starts_local > ?2 \
           AND appointment.status <> ?3"
    ))?;
    let times: Vec<SqlInstant> = statement
        .query_map(
            params![
                chart_id,
                first_starts_local,
                AppointmentStatus::Cancelled.as_str()
            ],
            |row| row.get(0),
        )?
        .collect::<rusqlite::Result<_>>()?;
    for occurred_at in times {
        let booked_on = local_time::the_practice_date_at(db, occurred_at.0)?;
        if booked_on <= first_visit {
            return Ok(true);
        }
    }
    Ok(false)
}

fn procedure_patients(db: &Db) -> rusqlite::Result<BTreeMap<String, String>> {
    let mut statement = db.conn().prepare(
        "SELECT procedure.id, chart.patient_id \
         FROM procedure \
         JOIN chart ON chart.id = procedure.chart_id AND chart.role = 'office'",
    )?;
    statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect()
}

fn net_production_by_patient(
    db: &Db,
    held: &BTreeSet<String>,
    office_id: Option<&str>,
    period: &Period,
) -> Result<BTreeMap<String, i64>, ReportError> {
    let practice_id = local_time::the_practice_id(db)?;
    let scope = ReportScope {
        practice_id: &practice_id,
        as_of: period.to,
        office_id,
    };
    let patients = procedure_patients(db)?;
    let mut totals: BTreeMap<String, i64> = BTreeMap::new();
    for (selection, sign) in PRODUCTION_SIDES {
        let lines = lines_at(
            selected_lines(db, &scope, Some(period.from), selection)?,
            held,
        );
        for line in lines {
            let Some(proc_id) = line.procedure_id.as_deref() else {
                continue;
            };
            let Some(patient_id) = patients.get(proc_id) else {
                continue;
            };
            *totals.entry(patient_id.clone()).or_default() += line.amount_cents * sign;
        }
    }
    Ok(totals)
}

fn target(db: &Db, token: &str, grouping: Grouping) -> Result<(Target, String), ReportError> {
    match grouping {
        Grouping::Source => {
            let Some(id) = token.strip_prefix(SOURCE_PREFIX) else {
                return Err(ReportError::Invalid("drill"));
            };
            if id == NONE_KEY {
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
        Grouping::Provider => {
            let Some(id) = token.strip_prefix(PROVIDER_PREFIX) else {
                return Err(ReportError::Invalid("drill"));
            };
            if id == NONE_KEY {
                return Ok((Target::NoProvider, UNASSIGNED.to_string()));
            }
            let practice_id = local_time::the_practice_id(db)?;
            let name: Option<String> = db
                .conn()
                .query_row(
                    "SELECT name FROM provider WHERE id = ?1 AND practice_id = ?2",
                    [id, &practice_id],
                    |row| row.get(0),
                )
                .optional()?;
            name.map(|name| (Target::Provider(id.to_string()), name))
                .ok_or(ReportError::Invalid("drill"))
        }
    }
}

fn matches(newcomer: &Newcomer, target: &Target) -> bool {
    match (&newcomer.source, &newcomer.provider_id, target) {
        (None, _, Target::NoSource) => true,
        (Some(source), _, Target::Source(id)) => &source.id == id,
        (_, None, Target::NoProvider) => true,
        (_, Some(provider_id), Target::Provider(id)) => provider_id == id,
        _ => false,
    }
}

fn avg_cents(total_cents: i64, count: i64) -> Cell {
    if count <= 0 {
        return Cell::Empty;
    }
    let num = i128::from(total_cents);
    let den = i128::from(count);
    let rounded = if num >= 0 {
        (num + den / 2) / den
    } else {
        -((-num + den / 2) / den)
    };
    Cell::Number(rounded as i64)
}

fn rate_basis_points(count: i64, total: i64) -> Cell {
    if total <= 0 {
        return Cell::Empty;
    }
    Cell::Number(
        ((i128::from(count) * RATE_SCALE + i128::from(total) / 2) / i128::from(total)) as i64,
    )
}

#[derive(Default)]
struct GroupAgg<'a> {
    label: &'a str,
    count: i64,
    net_cents: i64,
    pre_appointed: i64,
}

fn summary_row(id: &str, prefix: &str, agg: &GroupAgg<'_>) -> Row {
    Row {
        key: id.to_string(),
        cells: vec![
            Cell::Text(agg.label.to_string()),
            Cell::Number(agg.count),
            Cell::Number(agg.net_cents),
            avg_cents(agg.net_cents, agg.count),
            Cell::Number(agg.pre_appointed),
            rate_basis_points(agg.pre_appointed, agg.count),
        ],
        drill: Some(format!("{prefix}{id}")),
        patient_id: None,
    }
}

fn summary_rows(newcomers: &[Newcomer], grouping: Grouping) -> Vec<Row> {
    match grouping {
        Grouping::Source => {
            let mut by_source: BTreeMap<(i64, &str), GroupAgg<'_>> = BTreeMap::new();
            let mut unrecorded = GroupAgg {
                label: NOT_RECORDED,
                ..Default::default()
            };
            for newcomer in newcomers {
                let agg = match &newcomer.source {
                    Some(source) => by_source
                        .entry((source.position, source.id.as_str()))
                        .or_insert_with(|| GroupAgg {
                            label: source.name.as_str(),
                            ..Default::default()
                        }),
                    None => &mut unrecorded,
                };
                agg.count += 1;
                agg.net_cents += newcomer.net_production_cents;
                if newcomer.pre_appointed {
                    agg.pre_appointed += 1;
                }
            }
            let mut rows: Vec<Row> = by_source
                .into_iter()
                .map(|((_, id), agg)| summary_row(id, SOURCE_PREFIX, &agg))
                .collect();
            if unrecorded.count > 0 {
                rows.push(summary_row(NONE_KEY, SOURCE_PREFIX, &unrecorded));
            }
            rows
        }
        Grouping::Provider => {
            let mut by_provider: BTreeMap<(&str, &str), GroupAgg<'_>> = BTreeMap::new();
            let mut unassigned = GroupAgg {
                label: UNASSIGNED,
                ..Default::default()
            };
            for newcomer in newcomers {
                let agg = match (&newcomer.provider_id, &newcomer.provider_name) {
                    (Some(id), Some(name)) => by_provider
                        .entry((name.as_str(), id.as_str()))
                        .or_insert_with(|| GroupAgg {
                            label: name.as_str(),
                            ..Default::default()
                        }),
                    _ => &mut unassigned,
                };
                agg.count += 1;
                agg.net_cents += newcomer.net_production_cents;
                if newcomer.pre_appointed {
                    agg.pre_appointed += 1;
                }
            }
            let mut rows: Vec<Row> = by_provider
                .into_iter()
                .map(|((_, id), agg)| summary_row(id, PROVIDER_PREFIX, &agg))
                .collect();
            if unassigned.count > 0 {
                rows.push(summary_row(NONE_KEY, PROVIDER_PREFIX, &unassigned));
            }
            rows
        }
    }
}

fn summary_totals(newcomers: &[Newcomer]) -> Vec<Cell> {
    let count = newcomers.len() as i64;
    let net_cents: i64 = newcomers.iter().map(|n| n.net_production_cents).sum();
    let pre_appointed = newcomers.iter().filter(|n| n.pre_appointed).count() as i64;
    vec![
        Cell::Empty,
        Cell::Number(count),
        Cell::Number(net_cents),
        avg_cents(net_cents, count),
        Cell::Number(pre_appointed),
        rate_basis_points(pre_appointed, count),
    ]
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
                newcomer
                    .provider_name
                    .clone()
                    .map_or(Cell::Empty, Cell::Text),
                Cell::Number(newcomer.net_production_cents),
                Cell::Text(if newcomer.pre_appointed { "Yes" } else { "No" }.to_string()),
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
    let grouping = Grouping::parse(request.group_by.as_deref())?;
    let drill = request
        .drill
        .as_deref()
        .map(|token| target(db, token, grouping))
        .transpose()?;
    let period = request
        .resolve_period(db, DEF.default_period)?
        .ok_or(ReportError::InvalidDate)?;
    let filters = match grouping {
        Grouping::Source => Vec::new(),
        Grouping::Provider => vec![AppliedFilter {
            name: Filter::GroupBy.name().to_string(),
            value: GROUP_PROVIDER.to_string(),
            label: GROUP_PROVIDER_LABEL.to_string(),
        }],
    };
    let net_map = net_production_by_patient(db, held, request.office_id.as_deref(), &period)?;
    let mut newcomers = Vec::new();
    for stored in first_visits(db, request.office_id.as_deref(), &period)? {
        if !held.contains(&stored.office_id) {
            continue;
        }
        let provider = primary_provider(db, &stored.first_appointment_id)?;
        let pre_appointed = is_pre_appointed(
            db,
            &stored.chart_id,
            &stored.first_starts_local,
            stored.first_visit,
        )?;
        let net_production_cents = net_map.get(&stored.patient_id).copied().unwrap_or(0);
        newcomers.push(Newcomer {
            patient_id: stored.patient_id,
            patient: stored.patient,
            source: stored.source,
            note: stored.note,
            first_visit: stored.first_visit,
            provider_id: provider.as_ref().map(|(id, _)| id.clone()),
            provider_name: provider.map(|(_, name)| name),
            net_production_cents,
            pre_appointed,
        });
    }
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
            summary_columns(grouping),
            summary_rows(&newcomers, grouping),
            Some(summary_totals(&newcomers)),
        ),
    };
    Ok(Report {
        name: NAME.to_string(),
        title,
        generated_at: db.now_utc(),
        period: Some(period),
        office_id: request.office_id.clone(),
        filters,
        columns,
        rows,
        totals,
        totals_drill: None,
        definitions: definitions(),
        drilled: drill.is_some(),
    })
}
