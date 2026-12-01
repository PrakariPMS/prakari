use std::cmp::Reverse;
use std::collections::BTreeSet;

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};

use crate::chart_events;
use crate::commands::Reader;
use crate::dates::{SqlInstant, date_text};
use crate::db::Db;
use crate::fee_catalog;
use crate::history::ACTIVE_STATUS;
use crate::local_time;
use crate::permissions::Permission;
use crate::plans::ACCEPTED_STATUS;
use crate::visit_state::AppointmentStatus;

use super::model::{
    AppliedFilter, Cell, Column, ColumnKind, DefaultPeriod, Definition, Filter, Period, Report,
    ReportDef, ReportError, ReportGroup, ReportRequest, Row,
};

const NAME: &str = "unscheduled_treatment";
const CURRENT_VERSION: &str = "current";
const UNSCHEDULED_BASIS: &str = "accepted unscheduled plan item fees";
const SCHEDULED_VISIT: &str = AppointmentStatus::Scheduled.as_str();
const COMPLETED_VISIT: &str = AppointmentStatus::Completed.as_str();

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: 's',
    title: "Unscheduled treatment",
    group: ReportGroup::Worklist,
    permission: Permission::ReportProduction,
    default_period: DefaultPeriod::None,
    filters: &[
        Filter::Provider,
        Filter::Patient,
        Filter::User,
        Filter::ProcedureCode,
        Filter::MinDays,
    ],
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
    provider_of_record_id: Option<String>,
    follow_up_user_id: Option<String>,
}

struct Accepted {
    on: NaiveDate,
    at: SqlInstant,
    by: String,
}

struct Listed {
    patient_id: String,
    patient: String,
    owner_id: String,
    owner: String,
    unscheduled_value: i64,
    accepted_on: NaiveDate,
    days_since_acceptance: i64,
    items: i64,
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
        column(
            "unscheduled_value",
            "Unscheduled value",
            ColumnKind::Money,
            Some(UNSCHEDULED_BASIS),
            false,
        ),
        column(
            "accepted_on",
            "Date accepted",
            ColumnKind::Date,
            None,
            false,
        ),
        column(
            "days_since_acceptance",
            "Days since acceptance",
            ColumnKind::Count,
            None,
            false,
        ),
        column("items", "Items", ColumnKind::Count, None, false),
        column(
            "follow_up_owner",
            "Follow-up owner",
            ColumnKind::Text,
            None,
            false,
        ),
    ]
}

fn definitions() -> Vec<Definition> {
    [
        (
            "Unscheduled treatment",
            "Active patients with at least one accepted plan item on the current treatment plan version that has not been completed and is not linked to a non-replaced scheduled or completed appointment.",
        ),
        (
            "Unscheduled value",
            "Sum of current fees at the patient's home office for accepted unscheduled plan items in scope. An item with no fee counts as zero dollars and still counts as an item.",
        ),
        (
            "Date accepted",
            "Earliest office-local acceptance date among the patient's accepted unscheduled plan items in scope.",
        ),
        (
            "Days since acceptance",
            "Whole days from the earliest acceptance date to today at the patient's home office.",
        ),
        (
            "Follow-up owner",
            "The staff member assigned as the patient's treatment follow-up owner. With none assigned, the staff member who recorded the earliest acceptance among the items in scope.",
        ),
        (
            "Provider filter",
            "Narrows to patients whose provider of record matches the chosen provider.",
        ),
        (
            "Owner filter",
            "Narrows to patients whose follow-up owner, as shown, is the chosen staff member.",
        ),
        (
            "Procedure filter",
            "Counts only the accepted unscheduled items of the chosen procedure code, so value, date accepted, days and items all follow those items.",
        ),
        (
            "Days filter",
            "Keeps patients whose days since acceptance, after any procedure filter, are at least the number given.",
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

fn user_label(db: &Db, user_id: &str) -> rusqlite::Result<String> {
    let name: Option<String> = db
        .conn()
        .query_row("SELECT name FROM user WHERE id = ?1", [user_id], |row| {
            row.get(0)
        })
        .optional()?;
    Ok(name.unwrap_or_else(|| user_id.to_string()))
}

fn procedure_code_label(db: &Db, code_id: &str) -> rusqlite::Result<String> {
    let code: Option<String> = db
        .conn()
        .query_row(
            "SELECT code FROM procedurecode WHERE id = ?1",
            [code_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(code.unwrap_or_else(|| code_id.to_string()))
}

fn patient_label(
    db: &Db,
    held: &BTreeSet<String>,
    office_id: Option<&str>,
    patient_id: &str,
) -> rusqlite::Result<String> {
    let found: Option<(String, String)> = db
        .conn()
        .query_row(
            "SELECT person.last_name || ', ' || person.first_name, patient.home_office_id \
             FROM patient \
             JOIN person ON person.id = patient.person_id \
             WHERE patient.id = ?1 AND patient.record_state = ?2",
            params![patient_id, ACTIVE_STATUS],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    Ok(found
        .filter(|(_, home_office_id)| {
            held.contains(home_office_id) && office_id.is_none_or(|office| office == home_office_id)
        })
        .map(|(name, _)| name)
        .unwrap_or_else(|| patient_id.to_string()))
}

fn applied_filters(
    db: &Db,
    held: &BTreeSet<String>,
    request: &ReportRequest,
) -> Result<Vec<AppliedFilter>, ReportError> {
    let mut filters = Vec::new();
    if let Some(provider_id) = request.provider_id.as_deref() {
        filters.push(AppliedFilter {
            name: Filter::Provider.name().to_string(),
            value: provider_id.to_string(),
            label: provider_label(db, provider_id)?,
        });
    }
    if let Some(patient_id) = request.patient_id.as_deref() {
        filters.push(AppliedFilter {
            name: Filter::Patient.name().to_string(),
            value: patient_id.to_string(),
            label: patient_label(db, held, request.office_id.as_deref(), patient_id)?,
        });
    }
    if let Some(user_id) = request.user_id.as_deref() {
        filters.push(AppliedFilter {
            name: Filter::User.name().to_string(),
            value: user_id.to_string(),
            label: user_label(db, user_id)?,
        });
    }
    if let Some(code_id) = request.procedure_code_id.as_deref() {
        filters.push(AppliedFilter {
            name: Filter::ProcedureCode.name().to_string(),
            value: code_id.to_string(),
            label: procedure_code_label(db, code_id)?,
        });
    }
    if let Some(days) = request.min_days {
        filters.push(AppliedFilter {
            name: Filter::MinDays.name().to_string(),
            value: days.to_string(),
            label: format!("{days} or more days"),
        });
    }
    Ok(filters)
}

fn candidates(db: &Db) -> rusqlite::Result<Vec<Candidate>> {
    let mut statement = db.conn().prepare(
        "SELECT patient.id, chart.id, person.last_name || ', ' || person.first_name, \
                patient.home_office_id, patient.provider_of_record_id, \
                patient.treatment_follow_up_user_id \
         FROM patient \
         JOIN person ON person.id = patient.person_id \
         JOIN chart ON chart.patient_id = patient.id \
                   AND chart.role = 'office' \
                   AND chart.record_state = ?1 \
         WHERE patient.record_state = ?1 \
           AND person.deceased_on IS NULL",
    )?;
    statement
        .query_map(params![ACTIVE_STATUS], |row| {
            Ok(Candidate {
                patient_id: row.get(0)?,
                chart_id: row.get(1)?,
                patient: row.get(2)?,
                home_office_id: row.get(3)?,
                provider_of_record_id: row.get(4)?,
                follow_up_user_id: row.get(5)?,
            })
        })?
        .collect()
}

fn in_scope(candidate: &Candidate, held: &BTreeSet<String>, request: &ReportRequest) -> bool {
    held.contains(&candidate.home_office_id)
        && request
            .office_id
            .as_deref()
            .is_none_or(|office| candidate.home_office_id == office)
        && request
            .provider_id
            .as_deref()
            .is_none_or(|provider| candidate.provider_of_record_id.as_deref() == Some(provider))
        && request
            .patient_id
            .as_deref()
            .is_none_or(|patient| candidate.patient_id == patient)
}

fn has_active_visit(db: &Db, plan_item_id: &str) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS ( \
           SELECT 1 FROM appointment_item \
           JOIN appointment ON appointment.id = appointment_item.appointment_id \
           WHERE appointment_item.plan_item_id = ?1 \
             AND appointment.status IN (?2, ?3) \
             AND NOT EXISTS ( \
                 SELECT 1 FROM appointment replacement \
                 WHERE replacement.replaces_appointment_id = appointment.id))",
        params![plan_item_id, SCHEDULED_VISIT, COMPLETED_VISIT],
        |row| row.get(0),
    )
}

fn accepted_unscheduled(
    db: &Db,
    office_id: &str,
    plan_item_id: &str,
    period: Option<&Period>,
) -> Result<Option<Accepted>, ReportError> {
    let Some(decision) = chart_events::plan::latest_decision(db, plan_item_id)? else {
        return Ok(None);
    };
    if decision.decision != ACCEPTED_STATUS {
        return Ok(None);
    }
    if chart_events::procedure::plan_item_has_live_procedure(db, plan_item_id)?
        || has_active_visit(db, plan_item_id)?
    {
        return Ok(None);
    }
    let decided_on = local_time::local_date_at(db, office_id, decision.decided_at.0)?;
    if period.is_some_and(|range| !(range.from..=range.to).contains(&decided_on)) {
        return Ok(None);
    }
    Ok(Some(Accepted {
        on: decided_on,
        at: decision.decided_at,
        by: decision.decided_by,
    }))
}

fn summarize_patient(
    db: &Db,
    candidate: &Candidate,
    request: &ReportRequest,
    period: Option<&Period>,
) -> Result<Option<Listed>, ReportError> {
    let Some(version_id) =
        chart_events::plan::latest_current_version_id(db, &candidate.chart_id, CURRENT_VERSION)?
    else {
        return Ok(None);
    };
    let today = local_time::local_today(db, &candidate.home_office_id)?;
    let mut unscheduled_value = 0_i64;
    let mut earliest_accepted: Option<Accepted> = None;
    let mut items = 0_i64;
    for item in chart_events::plan::version_items(db, &version_id)? {
        if request
            .procedure_code_id
            .as_deref()
            .is_some_and(|code| item.procedure_code_id != code)
        {
            continue;
        }
        let Some(accepted) = accepted_unscheduled(db, &candidate.home_office_id, &item.id, period)?
        else {
            continue;
        };
        let item_date =
            local_time::local_date_at(db, &candidate.home_office_id, item.recorded_at.0)?;
        let fee_cents = fee_catalog::plan_item_fee_cents(
            db,
            &candidate.chart_id,
            &item.procedure_code_id,
            &candidate.home_office_id,
            today,
            item_date,
        )?
        .unwrap_or(0);
        unscheduled_value += fee_cents;
        earliest_accepted = Some(match earliest_accepted {
            Some(earliest) if earliest.at.0 <= accepted.at.0 => earliest,
            _ => accepted,
        });
        items += 1;
    }
    let Some(earliest) = earliest_accepted else {
        return Ok(None);
    };
    let owner_id = candidate.follow_up_user_id.clone().unwrap_or(earliest.by);
    Ok(Some(Listed {
        patient_id: candidate.patient_id.clone(),
        patient: candidate.patient.clone(),
        owner: user_label(db, &owner_id)?,
        owner_id,
        unscheduled_value,
        accepted_on: earliest.on,
        days_since_acceptance: (today - earliest.on).num_days(),
        items,
    }))
}

fn kept(listed: &Listed, request: &ReportRequest) -> bool {
    request
        .user_id
        .as_deref()
        .is_none_or(|user| listed.owner_id == user)
        && request
            .min_days
            .is_none_or(|days| listed.days_since_acceptance >= i64::from(days))
}

fn listed_rows(
    db: &Db,
    held: &BTreeSet<String>,
    request: &ReportRequest,
    period: Option<&Period>,
) -> Result<Vec<Listed>, ReportError> {
    let mut rows = Vec::new();
    for candidate in candidates(db)? {
        if !in_scope(&candidate, held, request) {
            continue;
        }
        if let Some(listed) = summarize_patient(db, &candidate, request, period)?
            && kept(&listed, request)
        {
            rows.push(listed);
        }
    }
    rows.sort_by(|left, right| {
        (
            Reverse(left.unscheduled_value),
            Reverse(left.days_since_acceptance),
            left.patient.as_str(),
            left.patient_id.as_str(),
        )
            .cmp(&(
                Reverse(right.unscheduled_value),
                Reverse(right.days_since_acceptance),
                right.patient.as_str(),
                right.patient_id.as_str(),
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
            Cell::Number(listed.unscheduled_value),
            Cell::Text(date_text(listed.accepted_on)),
            Cell::Number(listed.days_since_acceptance),
            Cell::Number(listed.items),
            Cell::Text(listed.owner),
        ],
        drill: None,
        patient_id: Some(patient_id),
    }
}

fn totals(rows: &[Listed]) -> Vec<Cell> {
    vec![
        Cell::Empty,
        Cell::Number(rows.iter().map(|row| row.unscheduled_value).sum()),
        Cell::Empty,
        Cell::Empty,
        Cell::Number(rows.iter().map(|row| row.items).sum()),
        Cell::Empty,
    ]
}

fn run(
    db: &Db,
    _reader: &Reader,
    held: &BTreeSet<String>,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    if request.drill.is_some() {
        return Err(ReportError::Invalid("drill"));
    }
    let period = request.resolve_period(db, DEF.default_period)?;
    let listed = listed_rows(db, held, request, period.as_ref())?;
    Ok(Report {
        name: NAME.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period,
        office_id: request.office_id.clone(),
        filters: applied_filters(db, held, request)?,
        columns: columns(),
        totals: Some(totals(&listed)),
        totals_drill: None,
        definitions: definitions(),
        drilled: false,
        rows: listed.into_iter().map(row).collect(),
    })
}
