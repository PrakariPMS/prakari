use std::collections::{BTreeMap, BTreeSet};

use chrono::{Months, NaiveDate};
use rusqlite::{OptionalExtension, params};

use crate::chart_summary;
use crate::commands::Reader;
use crate::dates::{self, SqlDate, date_text};
use crate::db::Db;
use crate::history::ACTIVE_STATUS;
use crate::lists;
use crate::local_time;
use crate::outreach::{ContactOutcome, ContactPurpose};
use crate::permissions::Permission;
use crate::visit_state::AppointmentStatus;

use super::model::{
    Cell, Column, ColumnKind, DefaultPeriod, Definition, Report, ReportDef, ReportError,
    ReportGroup, ReportRequest, Row,
};
use super::{PRODUCTION_LINES, ReportScope, lines_at, selected_lines};

const NAME: &str = "reactivation";
const INACTIVE_MONTHS: u32 = 18;
const LIFETIME_BASIS: &str = "fees posted to production for this patient, all dates";
const UNSCHEDULED_BASIS: &str =
    "fees of accepted plan items not completed and not on a booked visit";
const DENTIST: &str = "dentist";
const HYGIENIST: &str = "hygienist";

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: 'r',
    title: "Reactivation",
    group: ReportGroup::Worklist,
    permission: Permission::MoneyViewLedger,
    default_period: DefaultPeriod::None,
    filters: &[],
    required_filters: &[],
    row_audit_table: Some("patient"),
    group_by: &[],
    run,
};

struct Candidate {
    patient_id: String,
    chart_id: String,
    patient: String,
    home_office_id: String,
}

struct Listed {
    patient_id: String,
    patient: String,
    last_visit: NaiveDate,
    last_provider: Option<String>,
    lifetime_production: i64,
    unscheduled_treatment: i64,
    last_outreach: Option<NaiveDate>,
    last_outcome: Option<ContactOutcome>,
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

fn columns() -> Vec<Column> {
    vec![
        column("patient", "Patient", ColumnKind::Text, None, true),
        column("last_visit", "Last visit", ColumnKind::Date, None, false),
        column(
            "last_provider",
            "Last provider",
            ColumnKind::Text,
            None,
            false,
        ),
        column(
            "lifetime_production",
            "Lifetime production",
            ColumnKind::Money,
            Some(LIFETIME_BASIS),
            false,
        ),
        column(
            "unscheduled_treatment",
            "Unscheduled treatment",
            ColumnKind::Money,
            Some(UNSCHEDULED_BASIS),
            false,
        ),
        column(
            "last_outreach",
            "Last outreach",
            ColumnKind::Date,
            None,
            false,
        ),
        column(
            "last_outcome",
            "Outreach outcome",
            ColumnKind::Text,
            None,
            false,
        ),
    ]
}

fn definitions() -> Vec<Definition> {
    [
        (
            "Inactive",
            "No completed visit in the last 18 months and no visit booked.",
        ),
        (
            "Lifetime production",
            "Fees posted to production for this patient, all dates.",
        ),
        (
            "Unscheduled treatment",
            "Fees of accepted plan items not completed and not on a booked visit.",
        ),
        (
            "Last outreach",
            "Most recent reactivation outreach contact recorded for this patient.",
        ),
    ]
    .into_iter()
    .map(|(term, text)| Definition {
        term: term.to_string(),
        text: text.to_string(),
    })
    .collect()
}

fn candidates(db: &Db) -> rusqlite::Result<Vec<Candidate>> {
    let mut statement = db.conn().prepare(
        "SELECT patient.id, chart.id, person.last_name || ', ' || person.first_name, \
                patient.home_office_id \
         FROM patient \
         JOIN person ON person.id = patient.person_id \
         JOIN chart ON chart.patient_id = patient.id \
                   AND chart.role = 'office' \
                   AND chart.record_state = ?1 \
         WHERE patient.record_state = ?1 \
           AND patient.outreach_stop IS NULL \
           AND person.deceased_on IS NULL",
    )?;
    statement
        .query_map(params![ACTIVE_STATUS], |row| {
            Ok(Candidate {
                patient_id: row.get(0)?,
                chart_id: row.get(1)?,
                patient: row.get(2)?,
                home_office_id: row.get(3)?,
            })
        })?
        .collect()
}

pub(crate) fn latest_completed(
    db: &Db,
    chart_id: &str,
) -> rusqlite::Result<Option<(String, NaiveDate)>> {
    let found: Option<(String, String)> = db
        .conn()
        .query_row(
            "SELECT id, substr(starts_local, 1, 10) FROM appointment \
             WHERE chart_id = ?1 AND status = ?2 \
             ORDER BY starts_local DESC, id DESC LIMIT 1",
            params![chart_id, AppointmentStatus::Completed.as_str()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    Ok(found.and_then(|(id, text)| dates::parse_date(&text).map(|date| (id, date))))
}

pub(crate) fn reserved_name(
    db: &Db,
    appointment_id: &str,
    role: &str,
) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT provider.name FROM resource_reservation \
             JOIN provider ON provider.id = resource_reservation.provider_id \
             WHERE resource_reservation.appointment_id = ?1 \
               AND resource_reservation.released_at IS NULL \
               AND resource_reservation.role = ?2 \
             ORDER BY provider.id LIMIT 1",
            [appointment_id, role],
            |row| row.get(0),
        )
        .optional()
}

fn last_provider(db: &Db, appointment_id: &str) -> rusqlite::Result<Option<String>> {
    if let Some(name) = reserved_name(db, appointment_id, DENTIST)? {
        return Ok(Some(name));
    }
    reserved_name(db, appointment_id, HYGIENIST)
}

fn all_time() -> NaiveDate {
    NaiveDate::from_ymd_opt(9999, 12, 31).expect("9999-12-31")
}

fn procedure_patients(db: &Db) -> rusqlite::Result<BTreeMap<String, String>> {
    let mut statement = db.conn().prepare(
        "SELECT procedure.id, chart.patient_id FROM procedure \
         JOIN chart ON chart.id = procedure.chart_id AND chart.role = 'office'",
    )?;
    statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect()
}

fn lifetime_by_patient(
    db: &Db,
    held: &BTreeSet<String>,
    office_id: Option<&str>,
) -> Result<BTreeMap<String, i64>, ReportError> {
    let practice_id = local_time::the_practice_id(db)?;
    let scope = ReportScope {
        practice_id: &practice_id,
        as_of: all_time(),
        office_id,
    };
    let lines = lines_at(selected_lines(db, &scope, None, &PRODUCTION_LINES)?, held);
    let patients = procedure_patients(db)?;
    let mut totals: BTreeMap<String, i64> = BTreeMap::new();
    for line in lines {
        let Some(procedure_id) = line.procedure_id.as_deref() else {
            continue;
        };
        let Some(patient_id) = patients.get(procedure_id) else {
            continue;
        };
        *totals.entry(patient_id.clone()).or_default() += line.amount_cents;
    }
    Ok(totals)
}

fn unscheduled_treatment(db: &Db, chart_id: &str) -> Result<i64, ReportError> {
    Ok(chart_summary::open_accepted_for_booking(db, chart_id)?
        .iter()
        .map(|item| item.fee_cents.unwrap_or(0))
        .sum())
}

fn latest_reactivation_contact(
    db: &Db,
    patient_id: &str,
) -> Result<Option<(NaiveDate, ContactOutcome)>, ReportError> {
    let found: Option<(SqlDate, ContactOutcome)> = db
        .conn()
        .query_row(
            "SELECT contacted_on, outcome FROM recall_contact \
             WHERE patient_id = ?1 AND purpose = ?2 \
             ORDER BY contacted_on DESC, position DESC LIMIT 1",
            params![patient_id, ContactPurpose::Reactivation],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    Ok(found.map(|(day, outcome)| (day.0, outcome)))
}

fn in_scope(candidate: &Candidate, held: &BTreeSet<String>, office_id: Option<&str>) -> bool {
    held.contains(&candidate.home_office_id)
        && office_id.is_none_or(|office_id| candidate.home_office_id == office_id)
}

fn listed_rows(
    db: &Db,
    held: &BTreeSet<String>,
    office_id: Option<&str>,
) -> Result<Vec<Listed>, ReportError> {
    let production = lifetime_by_patient(db, held, office_id)?;
    let now = db.now_utc();
    let mut rows = Vec::new();
    for candidate in candidates(db)? {
        if !in_scope(&candidate, held, office_id) {
            continue;
        }
        let Some((appointment_id, last_visit)) = latest_completed(db, &candidate.chart_id)? else {
            continue;
        };
        let today = local_time::local_today(db, &candidate.home_office_id)?;
        let Some(cutoff) = today.checked_sub_months(Months::new(INACTIVE_MONTHS)) else {
            return Err(ReportError::InvalidDate);
        };
        if last_visit > cutoff || lists::has_future_appointment(db, &candidate.chart_id, now)? {
            continue;
        }
        let outreach = latest_reactivation_contact(db, &candidate.patient_id)?;
        rows.push(Listed {
            lifetime_production: production.get(&candidate.patient_id).copied().unwrap_or(0),
            unscheduled_treatment: unscheduled_treatment(db, &candidate.chart_id)?,
            last_provider: last_provider(db, &appointment_id)?,
            patient_id: candidate.patient_id,
            patient: candidate.patient,
            last_visit,
            last_outreach: outreach.map(|(day, _)| day),
            last_outcome: outreach.map(|(_, outcome)| outcome),
        });
    }
    rows.sort_by(|left, right| {
        (&left.last_visit, &left.patient, &left.patient_id).cmp(&(
            &right.last_visit,
            &right.patient,
            &right.patient_id,
        ))
    });
    Ok(rows)
}

fn row(listed: Listed) -> Row {
    let patient_id = listed.patient_id.clone();
    Row {
        key: patient_id.clone(),
        cells: vec![
            Cell::Text(listed.patient),
            Cell::Text(date_text(listed.last_visit)),
            listed.last_provider.map_or(Cell::Empty, Cell::Text),
            Cell::Number(listed.lifetime_production),
            Cell::Number(listed.unscheduled_treatment),
            listed
                .last_outreach
                .map_or(Cell::Empty, |day| Cell::Text(date_text(day))),
            listed.last_outcome.map_or(Cell::Empty, |outcome| {
                Cell::Text(super::recall_outreach::outcome_label(outcome).to_string())
            }),
        ],
        drill: None,
        patient_id: Some(patient_id),
    }
}

fn totals(rows: &[Listed]) -> Vec<Cell> {
    vec![
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
        Cell::Number(rows.iter().map(|row| row.lifetime_production).sum()),
        Cell::Number(rows.iter().map(|row| row.unscheduled_treatment).sum()),
        Cell::Empty,
        Cell::Empty,
    ]
}

fn run(
    db: &Db,
    _reader: &Reader,
    held: &BTreeSet<String>,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    let listed = listed_rows(db, held, request.office_id.as_deref())?;
    Ok(Report {
        name: NAME.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period: None,
        office_id: request.office_id.clone(),
        filters: Vec::new(),
        columns: columns(),
        totals: Some(totals(&listed)),
        totals_drill: None,
        definitions: definitions(),
        drilled: false,
        rows: listed.into_iter().map(row).collect(),
    })
}
