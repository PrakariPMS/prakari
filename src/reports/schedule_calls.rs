use std::collections::BTreeSet;

use crate::closures::{self, BookedVisit};
use crate::commands::Reader;
use crate::db::Db;
use crate::permissions::Permission;

use super::model::{
    Cell, Column, DefaultPeriod, Definition, Report, ReportDef, ReportError, ReportGroup,
    ReportRequest, Row,
};
use super::unconfirmed::{Contact, call_of, phone_cell, visit_text};

const NAME: &str = "schedule_calls";

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: 'z',
    title: "Schedule change call list",
    group: ReportGroup::Worklist,
    permission: Permission::ScheduleView,
    default_period: DefaultPeriod::None,
    filters: &[],
    required_filters: &[],
    row_audit_table: Some("appointment"),
    group_by: &[],
    run,
};

fn columns() -> Vec<Column> {
    vec![
        Column::phi_text("patient", "Patient"),
        Column::phi_text("call", "Call"),
        Column::phi_text("phone", "Phone"),
        Column::text("visit", "Visit"),
        Column::text("was", "Was"),
        Column::text("why", "Why"),
    ]
}

fn definitions() -> Vec<Definition> {
    [
        (
            "Listed",
            "scheduled visits on a day the office is closed, and visits a provider-running-late shift moved that nobody has confirmed since; a visit leaves the list when it is moved, cancelled, marked no-show or has started, and a shifted visit also leaves it when the shift is undone or the visit is confirmed",
        ),
        (
            "Call",
            "a patient under 18 is reached through the guardian recorded as responsible party",
        ),
        ("Was", "the time the patient last knew for a shifted visit: its start before the earliest shift not confirmed since"),
        ("Why", "the reason the visit needs a call"),
    ]
    .into_iter()
    .map(|(term, text)| Definition {
        term: term.to_string(),
        text: text.to_string(),
    })
    .collect()
}

fn in_scope(visit: &BookedVisit, held: &BTreeSet<String>, office_id: Option<&str>) -> bool {
    held.contains(&visit.office_id)
        && office_id.is_none_or(|office_id| visit.office_id == office_id)
}

fn row(db: &Db, visit: BookedVisit) -> Result<Row, ReportError> {
    let (call, phone) = call_of(
        db,
        &Contact {
            patient_id: &visit.patient_id,
            person_id: &visit.person_id,
            home_office_id: &visit.home_office_id,
            patient: &visit.patient_name,
            birth_date: visit.birth_date,
            mobile_phone: visit.mobile_phone.as_deref(),
        },
    )?;
    let why = [
        visit
            .closure_name
            .map(|closure| format!("Office closed: {closure}")),
        visit
            .moved_minutes
            .map(|minutes| format!("Moved {minutes} min")),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join("; ");
    Ok(Row {
        key: visit.appointment_id,
        cells: vec![
            Cell::Text(visit.patient_name),
            Cell::Text(call),
            phone_cell(phone),
            Cell::Text(visit_text(visit.starts_local)),
            visit
                .was_starts_local
                .map_or(Cell::Empty, |was| Cell::Text(visit_text(was))),
            Cell::Text(why),
        ],
        drill: None,
        patient_id: Some(visit.patient_id),
    })
}

fn run(
    db: &Db,
    _reader: &Reader,
    held: &BTreeSet<String>,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    let mut rows = Vec::new();
    for visit in closures::booked_visits_to_call(db)? {
        if !in_scope(&visit, held, request.office_id.as_deref()) {
            continue;
        }
        rows.push(row(db, visit)?);
    }
    Ok(Report {
        name: NAME.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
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
