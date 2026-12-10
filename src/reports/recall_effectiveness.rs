use std::collections::{BTreeMap, BTreeSet};

use chrono::{Days, NaiveDate};
use rusqlite::params;
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ValueRef};

use crate::commands::Reader;
use crate::dates::{SqlDate, SqlInstant, date_text};
use crate::db::Db;
use crate::history::ACTIVE_STATUS;
use crate::local_time;
use crate::outreach::ContactOutcome;
use crate::patients::display_name;
use crate::permissions::{self, Permission};
use crate::schedule::BOOKED_EVENT;
use crate::visit_state::AppointmentStatus;

use super::model::{
    AppliedFilter, Cell, Column, ColumnKind, DefaultPeriod, Definition, Filter, Period, Report,
    ReportError, ReportRequest, Row,
};
use super::recall_outreach::{
    DEF, EFFECTIVENESS, EFFECTIVENESS_LABEL, capitalized, in_scope, outcome_label,
};
use super::{
    DISCOUNT_LINES, PRODUCTION_LINES, ReportScope, WRITE_OFF_LINES, lines_at, selected_lines,
};

const WINDOW_DAYS: u64 = 30;
const ALL: &str = "all";
const COMPLETED_PROCEDURE: &str = "completed";
const NET_BASIS: &str = "net production";
const DRILL: &str = "drill";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Recall,
    Treatment,
    Reactivation,
}

const KINDS: [Kind; 3] = [Kind::Recall, Kind::Treatment, Kind::Reactivation];

impl Kind {
    fn token(self) -> &'static str {
        match self {
            Kind::Recall => "recall",
            Kind::Treatment => "treatment",
            Kind::Reactivation => "reactivation",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Kind::Recall => "Overdue for hygiene",
            Kind::Treatment => "Unscheduled treatment",
            Kind::Reactivation => "Reactivation",
        }
    }

    fn parse(text: &str) -> Option<Kind> {
        KINDS.into_iter().find(|kind| kind.token() == text)
    }
}

impl FromSql for Kind {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        value
            .as_str()
            .and_then(|text| Kind::parse(text).ok_or(FromSqlError::InvalidType))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Token {
    All,
    Kind(Kind),
}

impl Token {
    fn parse(text: &str) -> Option<Token> {
        if text == ALL {
            return Some(Token::All);
        }
        Kind::parse(text).map(Token::Kind)
    }

    fn includes(self, kind: Kind) -> bool {
        match self {
            Token::All => true,
            Token::Kind(only) => only == kind,
        }
    }

    fn title(self) -> Option<&'static str> {
        match self {
            Token::All => None,
            Token::Kind(kind) => Some(kind.label()),
        }
    }
}

#[derive(Clone)]
struct Contact {
    patient_id: String,
    patient: String,
    home_office_id: String,
    kind: Kind,
    outcome: ContactOutcome,
    contacted_on: NaiveDate,
    user: String,
    counted: bool,
}

struct Visit {
    office_id: String,
    chart_id: String,
    day: NaiveDate,
    status: String,
    booked_on: NaiveDate,
}

impl Visit {
    fn completed(&self) -> bool {
        self.status == AppointmentStatus::Completed.as_str()
    }
}

struct Candidate {
    contacts: Vec<Contact>,
    visits: Vec<Visit>,
    procedures: BTreeSet<String>,
}

struct Patient {
    first: Contact,
    contacts: Vec<Contact>,
    headline: Option<Visit>,
    production_cents: i64,
}

impl Patient {
    fn counted(&self, token: Token) -> impl DoubleEndedIterator<Item = &Contact> {
        self.contacts
            .iter()
            .filter(move |contact| contact.counted && token.includes(contact.kind))
    }

    fn has(&self, token: Token) -> bool {
        self.counted(token).next().is_some()
    }

    fn last_outcome(&self, token: Token) -> Option<ContactOutcome> {
        self.counted(token)
            .next_back()
            .map(|contact| contact.outcome)
    }

    fn scheduled(&self) -> bool {
        self.headline.is_some()
    }

    fn completed(&self) -> bool {
        self.headline.as_ref().is_some_and(Visit::completed)
    }
}

fn tally(patients: &[&Patient]) -> Vec<Cell> {
    let count =
        |kept: fn(&Patient) -> bool| patients.iter().filter(|patient| kept(patient)).count();
    [
        patients.len() as i64,
        count(Patient::scheduled) as i64,
        count(Patient::completed) as i64,
        patients
            .iter()
            .map(|patient| patient.production_cents)
            .sum(),
    ]
    .into_iter()
    .map(Cell::Number)
    .collect()
}

fn contacts_in(
    db: &Db,
    period: &Period,
    user_id: Option<&str>,
) -> Result<Vec<Contact>, ReportError> {
    let mut statement = db.conn().prepare(
        "SELECT contact.patient_id, person.first_name, person.last_name, patient.home_office_id, \
                contact.purpose, contact.outcome, contact.contacted_on, user.name, command.user_id \
         FROM recall_contact contact \
         JOIN patient ON patient.id = contact.patient_id \
         JOIN person ON person.id = patient.person_id \
         JOIN command ON command.id = contact.command_id \
         JOIN user ON user.id = command.user_id \
         WHERE patient.record_state = ?1 AND contact.contacted_on BETWEEN ?2 AND ?3 \
         ORDER BY contact.contacted_on, contact.position",
    )?;
    let contacts = statement
        .query_map(
            params![ACTIVE_STATUS, SqlDate(period.from), SqlDate(period.to)],
            |row| {
                let caller: String = row.get(8)?;
                Ok(Contact {
                    patient_id: row.get(0)?,
                    patient: display_name(&row.get::<_, String>(1)?, &row.get::<_, String>(2)?),
                    home_office_id: row.get(3)?,
                    kind: row.get(4)?,
                    outcome: row.get(5)?,
                    contacted_on: row.get::<_, SqlDate>(6)?.0,
                    user: row.get(7)?,
                    counted: user_id.is_none_or(|wanted| wanted == caller),
                })
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(contacts)
}

fn by_patient(
    contacts: Vec<Contact>,
    offices: &BTreeSet<String>,
    office_id: Option<&str>,
) -> Vec<Vec<Contact>> {
    let mut groups: BTreeMap<String, Vec<Contact>> = BTreeMap::new();
    for contact in contacts
        .into_iter()
        .filter(|contact| in_scope(&contact.home_office_id, offices, office_id))
    {
        groups
            .entry(contact.patient_id.clone())
            .or_default()
            .push(contact);
    }
    groups
        .into_values()
        .filter(|group| group.iter().any(|contact| contact.counted))
        .collect()
}

fn booked_visits(db: &Db, patient_id: &str) -> Result<Vec<Visit>, ReportError> {
    let mut statement = db.conn().prepare(&format!(
        "SELECT appointment.office_id, appointment.chart_id, \
                substr(appointment.starts_local, 1, 10), appointment.status, \
                (SELECT booked.occurred_at FROM appointment_event booked \
                 WHERE booked.appointment_id = appointment.id AND booked.type = '{BOOKED_EVENT}' \
                 ORDER BY booked.position LIMIT 1) \
         FROM appointment JOIN chart ON chart.id = appointment.chart_id \
         WHERE chart.patient_id = ?1 AND chart.role = 'office' AND appointment.status <> ?2 \
         ORDER BY appointment.starts_local, appointment.id"
    ))?;
    let stored = statement
        .query_map(
            params![patient_id, AppointmentStatus::Cancelled.as_str()],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, SqlDate>(2)?.0,
                    row.get::<_, String>(3)?,
                    row.get::<_, Option<SqlInstant>>(4)?,
                ))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    stored
        .into_iter()
        .filter_map(|(office_id, chart_id, day, status, booked_at)| {
            let booked_at = booked_at?;
            Some(
                local_time::local_date_at(db, &office_id, booked_at.0)
                    .map(|booked_on| Visit {
                        office_id,
                        chart_id,
                        day,
                        status,
                        booked_on,
                    })
                    .map_err(ReportError::from),
            )
        })
        .collect()
}

fn completed_procedures(db: &Db, visit: &Visit) -> rusqlite::Result<Vec<String>> {
    let mut statement = db.conn().prepare(
        "SELECT id FROM procedure \
         WHERE chart_id = ?1 AND office_id = ?2 AND service_date = ?3 AND status = ?4 \
         ORDER BY id",
    )?;
    statement
        .query_map(
            params![
                visit.chart_id,
                visit.office_id,
                SqlDate(visit.day),
                COMPLETED_PROCEDURE
            ],
            |row| row.get(0),
        )?
        .collect()
}

fn candidate(
    db: &Db,
    contacts: Vec<Contact>,
    offices: &BTreeSet<String>,
    office_id: Option<&str>,
) -> Result<Option<Candidate>, ReportError> {
    let Some(first) = contacts.first() else {
        return Ok(None);
    };
    let window_end = first
        .contacted_on
        .checked_add_days(Days::new(WINDOW_DAYS))
        .unwrap_or(NaiveDate::MAX);
    let visits: Vec<Visit> = booked_visits(db, &first.patient_id)?
        .into_iter()
        .filter(|visit| (first.contacted_on..=window_end).contains(&visit.booked_on))
        .filter(|visit| in_scope(&visit.office_id, offices, office_id))
        .collect();
    let mut procedures = BTreeSet::new();
    for visit in visits.iter().filter(|visit| visit.completed()) {
        procedures.extend(completed_procedures(db, visit)?);
    }
    Ok(Some(Candidate {
        contacts,
        visits,
        procedures,
    }))
}

fn net_by_procedure(
    db: &Db,
    offices: &BTreeSet<String>,
    office_id: Option<&str>,
    wanted: &BTreeSet<String>,
) -> Result<BTreeMap<String, i64>, ReportError> {
    let mut net = BTreeMap::new();
    if wanted.is_empty() {
        return Ok(net);
    }
    let practice_id = local_time::the_practice_id(db)?;
    let scope = ReportScope {
        practice_id: &practice_id,
        as_of: local_time::the_practice_today(db)?,
        office_id,
    };
    for (selection, sign) in [
        (&PRODUCTION_LINES, 1),
        (&WRITE_OFF_LINES, -1),
        (&DISCOUNT_LINES, -1),
    ] {
        for line in lines_at(selected_lines(db, &scope, None, selection)?, offices) {
            if let Some(procedure_id) = line.procedure_id.filter(|id| wanted.contains(id)) {
                *net.entry(procedure_id).or_insert(0) += sign * line.amount_cents;
            }
        }
    }
    Ok(net)
}

fn patient_of(candidate: Candidate, net: &BTreeMap<String, i64>) -> Option<Patient> {
    let first = candidate.contacts.first()?.clone();
    let mut visits = candidate.visits;
    let headline = visits
        .iter()
        .position(Visit::completed)
        .or((!visits.is_empty()).then_some(0))
        .map(|index| visits.swap_remove(index));
    Some(Patient {
        first,
        contacts: candidate.contacts,
        headline,
        production_cents: candidate
            .procedures
            .iter()
            .map(|id| net.get(id).copied().unwrap_or(0))
            .sum(),
    })
}

fn patients_in(
    db: &Db,
    offices: &BTreeSet<String>,
    request: &ReportRequest,
    period: &Period,
) -> Result<Vec<Patient>, ReportError> {
    let office_id = request.office_id.as_deref();
    let contacts = contacts_in(db, period, request.user_id.as_deref())?;
    let mut candidates = Vec::new();
    for group in by_patient(contacts, offices, office_id) {
        candidates.extend(candidate(db, group, offices, office_id)?);
    }
    let wanted: BTreeSet<String> = candidates
        .iter()
        .flat_map(|candidate| candidate.procedures.iter().cloned())
        .collect();
    let net = net_by_procedure(db, offices, office_id, &wanted)?;
    Ok(candidates
        .into_iter()
        .filter_map(|candidate| patient_of(candidate, &net))
        .collect())
}

fn visible_offices(
    db: &Db,
    reader: &Reader,
    held: &BTreeSet<String>,
) -> rusqlite::Result<BTreeSet<String>> {
    let production =
        permissions::offices_permitting(db, reader.user_id, Permission::ReportProduction)?;
    Ok(held.intersection(&production).cloned().collect())
}

fn user_label(db: &Db, user_id: &str) -> rusqlite::Result<String> {
    let name: Option<String> = rusqlite::OptionalExtension::optional(db.conn().query_row(
        "SELECT name FROM user WHERE id = ?1",
        [user_id],
        |row| row.get(0),
    ))?;
    Ok(name.unwrap_or_else(|| user_id.to_string()))
}

fn applied_filters(db: &Db, request: &ReportRequest) -> rusqlite::Result<Vec<AppliedFilter>> {
    let mut filters = vec![AppliedFilter {
        name: Filter::GroupBy.name().to_string(),
        value: EFFECTIVENESS.to_string(),
        label: EFFECTIVENESS_LABEL.to_string(),
    }];
    if let Some(user_id) = request.user_id.as_deref() {
        filters.push(AppliedFilter {
            name: Filter::User.name().to_string(),
            value: user_id.to_string(),
            label: user_label(db, user_id)?,
        });
    }
    Ok(filters)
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

fn definitions() -> Vec<Definition> {
    [
        (
            "Contacted",
            "Active patients with a call of that kind recorded in the period, made by the staff member chosen in the User filter when one is chosen. A patient called about both is counted in both rows and once in the total.",
        ),
        (
            "Scheduled",
            "Contacted patients with a visit on the office chart, not cancelled, whose first booking was made, in office time, from the day of their first contact in the period up to 30 days after it. The visit itself may be on any day, and a visit booked before the first contact never counts. A visit that is moved keeps its first booking date, and a booking undone with Undo leaves its visit cancelled. The first contact is the earliest call in the period of either kind by any staff member, so both rows share a patient's visits. A no-show still counts as scheduled. A patient counts once however many visits were booked in the window.",
        ),
        (
            "Completed",
            "Scheduled patients with a completed visit among those booked visits, counted once per patient.",
        ),
        (
            "Production",
            "Fees less write-offs and discounts, as posted to date, for the procedures completed on the chart at the visit's office on the date of each completed visit among those booked visits. Each procedure counts once.",
        ),
        (
            "Booked outcome",
            "The Booked outcome recorded after a booking from the Recall list is a call like any other. Scheduled, Completed and Production are counted from the visits and the ledger, so a booking that was then undone or cancelled counts as Contacted only.",
        ),
        (
            "Two staff members",
            "When two staff members call the same patient, each is credited in the view filtered to that staff member, for the visits booked in the 30 days from the patient's first call by anyone. The view with no User filter counts the patient once. Choosing a staff member narrows who counts as contacted and never adds a visit the unfiltered view lacks.",
        ),
    ]
    .into_iter()
    .map(|(term, text)| Definition {
        term: term.to_string(),
        text: text.to_string(),
    })
    .collect()
}

fn summary(report: &mut Report, patients: &[Patient], visible: bool) {
    report.columns = vec![
        column("kind", "Calls about", ColumnKind::Text, None, false),
        column("contacted", "Contacted", ColumnKind::Count, None, false),
        column("scheduled", "Scheduled", ColumnKind::Count, None, false),
        column("completed", "Completed", ColumnKind::Count, None, false),
        column(
            "production",
            "Production",
            ColumnKind::Money,
            Some(NET_BASIS),
            false,
        ),
    ];
    if !visible {
        return;
    }
    report.rows = KINDS
        .into_iter()
        .map(|kind| {
            let of_kind: Vec<&Patient> = patients
                .iter()
                .filter(|patient| patient.has(Token::Kind(kind)))
                .collect();
            Row {
                key: kind.token().to_string(),
                cells: std::iter::once(Cell::Text(kind.label().to_string()))
                    .chain(tally(&of_kind))
                    .collect(),
                drill: Some(kind.token().to_string()),
                patient_id: None,
            }
        })
        .collect();
    let everyone: Vec<&Patient> = patients.iter().collect();
    report.totals = Some(
        std::iter::once(Cell::Empty)
            .chain(tally(&everyone))
            .collect(),
    );
    report.totals_drill = Some(ALL.to_string());
}

fn optional_date(date: Option<NaiveDate>) -> Cell {
    date.map_or(Cell::Empty, |date| Cell::Text(date_text(date)))
}

fn drill_row(patient: &Patient, token: Token) -> Row {
    let visit = patient.headline.as_ref();
    Row {
        key: patient.first.patient_id.clone(),
        cells: vec![
            Cell::Text(patient.first.patient.clone()),
            Cell::Text(date_text(patient.first.contacted_on)),
            Cell::Text(patient.first.user.clone()),
            patient.last_outcome(token).map_or(Cell::Empty, |outcome| {
                Cell::Text(outcome_label(outcome).to_string())
            }),
            optional_date(visit.map(|visit| visit.booked_on)),
            optional_date(visit.map(|visit| visit.day)),
            visit.map_or(Cell::Empty, |visit| Cell::Text(capitalized(&visit.status))),
            Cell::Number(patient.production_cents),
        ],
        drill: None,
        patient_id: Some(patient.first.patient_id.clone()),
    }
}

fn drill(report: &mut Report, token: Token, patients: &[Patient]) {
    let mut shown: Vec<&Patient> = patients
        .iter()
        .filter(|patient| patient.has(token))
        .collect();
    shown.sort_by(|left, right| {
        (
            left.first.contacted_on,
            &left.first.patient,
            &left.first.patient_id,
        )
            .cmp(&(
                right.first.contacted_on,
                &right.first.patient,
                &right.first.patient_id,
            ))
    });
    if let Some(title) = token.title() {
        report.title = format!("{} · {title}", DEF.title);
    }
    report.drilled = true;
    report.columns = vec![
        column("patient", "Patient", ColumnKind::Text, None, true),
        column(
            "first_contact",
            "First contact",
            ColumnKind::Date,
            None,
            false,
        ),
        column(
            "contacted_by",
            "Contacted by",
            ColumnKind::Text,
            None,
            false,
        ),
        column(
            "last_outcome",
            "Last outcome",
            ColumnKind::Text,
            None,
            false,
        ),
        column("booked_on", "Booked on", ColumnKind::Date, None, false),
        column("visit", "Visit", ColumnKind::Date, None, false),
        column("status", "Status", ColumnKind::Text, None, false),
        column(
            "production",
            "Production",
            ColumnKind::Money,
            Some(NET_BASIS),
            false,
        ),
    ];
    report.rows = shown
        .into_iter()
        .map(|patient| drill_row(patient, token))
        .collect();
}

pub(super) fn run(
    db: &Db,
    reader: &Reader,
    held: &BTreeSet<String>,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    let token = request
        .drill
        .as_deref()
        .map(|text| Token::parse(text).ok_or(ReportError::Invalid(DRILL)))
        .transpose()?;
    let period = request
        .resolve_period(db, DefaultPeriod::LastMonth)?
        .ok_or(ReportError::InvalidDate)?;
    let offices = visible_offices(db, reader, held)?;
    let patients = patients_in(db, &offices, request, &period)?;
    let mut report = Report {
        name: DEF.name.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period: Some(period),
        office_id: request.office_id.clone(),
        filters: applied_filters(db, request)?,
        columns: Vec::new(),
        rows: Vec::new(),
        totals: None,
        totals_drill: None,
        definitions: definitions(),
        drilled: false,
    };
    match token {
        Some(token) => drill(&mut report, token, &patients),
        None => summary(&mut report, &patients, !offices.is_empty()),
    }
    Ok(report)
}
