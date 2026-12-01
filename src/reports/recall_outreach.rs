use std::collections::BTreeSet;

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};

use crate::commands::{CommandError, Reader};
use crate::communication;
use crate::dates::date_text;
use crate::db::Db;
use crate::history::ACTIVE_STATUS;
use crate::lists::{self, DueRecall};
use crate::outreach::{self, ContactOutcome, LastContact, OutreachStop};
use crate::patients::display_name;
use crate::permissions::Permission;

use super::model::{
    AppliedFilter, Cell, Column, ColumnKind, DefaultPeriod, Definition, Filter, GroupByOption,
    Report, ReportDef, ReportError, ReportGroup, ReportRequest, Row,
};
use super::reactivation::latest_completed;
use super::recall_effectiveness;

const NAME: &str = "recall_outreach";
const STOPPED: &str = "stopped";
const STOPPED_LABEL: &str = "Outreach stopped";
pub(super) const EFFECTIVENESS: &str = "effectiveness";
pub(super) const EFFECTIVENESS_LABEL: &str = "Effectiveness";
const CAMPAIGN: &str = "campaign";
const CAMPAIGN_LABEL: &str = "Campaign eligible";

pub(super) const DEF: ReportDef = ReportDef {
    name: NAME,
    key: 'k',
    title: "Recall outreach",
    group: ReportGroup::Schedule,
    permission: Permission::ScheduleView,
    default_period: DefaultPeriod::None,
    filters: &[Filter::GroupBy, Filter::User],
    required_filters: &[],
    row_audit_table: Some("patient"),
    group_by: &[
        GroupByOption {
            value: STOPPED,
            label: STOPPED_LABEL,
        },
        GroupByOption {
            value: EFFECTIVENESS,
            label: EFFECTIVENESS_LABEL,
        },
        GroupByOption {
            value: CAMPAIGN,
            label: CAMPAIGN_LABEL,
        },
    ],
    run,
};

#[derive(Clone, Copy)]
enum View {
    Contacted,
    Stopped,
    Campaign,
}

impl View {
    fn parse(text: Option<&str>) -> Result<View, ReportError> {
        match text {
            None => Ok(View::Contacted),
            Some(STOPPED) => Ok(View::Stopped),
            Some(CAMPAIGN) => Ok(View::Campaign),
            Some(_) => Err(ReportError::Invalid(Filter::GroupBy.name())),
        }
    }

    fn columns(self) -> Vec<Column> {
        match self {
            View::Contacted => vec![
                column("patient", "Patient", ColumnKind::Text, true),
                column("due", "Due", ColumnKind::Date, false),
                column("last_contact", "Last contact", ColumnKind::Date, false),
                column("outcome", "Outcome", ColumnKind::Text, false),
            ],
            View::Stopped => vec![
                column("patient", "Patient", ColumnKind::Text, true),
                column("reason", "Reason", ColumnKind::Text, false),
                column("stopped", "Stopped", ColumnKind::Date, false),
                column("last_visit", "Last visit", ColumnKind::Date, false),
            ],
            View::Campaign => vec![
                column("patient", "Patient", ColumnKind::Text, true),
                column("due", "Due", ColumnKind::Date, false),
                column("preference", "Preference", ColumnKind::Text, false),
            ],
        }
    }

    fn definitions(self) -> Vec<Definition> {
        let terms: [(&str, &str); 2] = match self {
            View::Contacted => [
                (
                    "Contacted, still due",
                    "A patient on the recall list with a contact recorded since the recall was last counted from.",
                ),
                (
                    "Last contact",
                    "The most recent contact recorded since the recall was last counted from.",
                ),
            ],
            View::Stopped => [
                (
                    STOPPED_LABEL,
                    "An active patient with a stop reason: moved away, deceased, do not contact or declined recall.",
                ),
                (
                    "Last visit",
                    "The latest completed visit on the office chart.",
                ),
            ],
            View::Campaign => [
                (
                    CAMPAIGN_LABEL,
                    "A due recall patient who has not opted out of marketing messages and has no outreach stop.",
                ),
                (
                    "Preference",
                    "The patient's recorded communication channel and voicemail preference.",
                ),
            ],
        };
        terms
            .into_iter()
            .map(|(term, text)| Definition {
                term: term.to_string(),
                text: text.to_string(),
            })
            .collect()
    }
}

fn column(key: &str, label: &str, kind: ColumnKind, phi: bool) -> Column {
    Column {
        key: key.to_string(),
        label: label.to_string(),
        kind,
        basis: None,
        phi,
    }
}

pub(super) fn outcome_label(outcome: ContactOutcome) -> &'static str {
    match outcome {
        ContactOutcome::WillCall => "Will call",
        ContactOutcome::LeftMessage => "Left message",
        ContactOutcome::NoAnswer => "No answer",
        ContactOutcome::Declined => "Declined",
        ContactOutcome::Booked => "Booked",
    }
}

pub(super) fn capitalized(text: &str) -> String {
    let mut letters = text.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default()
}

fn at_office(
    db: &Db,
    patient_id: &str,
    held: &BTreeSet<String>,
    office_id: Option<&str>,
) -> rusqlite::Result<bool> {
    let home: Option<String> = db
        .conn()
        .query_row(
            "SELECT home_office_id FROM patient WHERE id = ?1",
            [patient_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(home.is_some_and(|home| in_scope(&home, held, office_id)))
}

pub(super) fn in_scope(home: &str, held: &BTreeSet<String>, office_id: Option<&str>) -> bool {
    held.contains(home) && office_id.is_none_or(|office_id| home == office_id)
}

fn contacted_rows(
    db: &Db,
    held: &BTreeSet<String>,
    office_id: Option<&str>,
) -> Result<Vec<Row>, ReportError> {
    let due = lists::due_rows(db, held).map_err(CommandError::from)?;
    let mut contacted: Vec<(LastContact, DueRecall)> = Vec::new();
    for entry in due {
        let Some(contact) = entry.last_contact else {
            continue;
        };
        if at_office(db, &entry.patient_id, held, office_id)? {
            contacted.push((contact, entry));
        }
    }
    contacted.sort_by(|(left_contact, left), (right_contact, right)| {
        (
            left_contact.contacted_on,
            &left.patient_name,
            &left.patient_id,
        )
            .cmp(&(
                right_contact.contacted_on,
                &right.patient_name,
                &right.patient_id,
            ))
    });
    Ok(contacted
        .into_iter()
        .map(|(contact, entry)| contacted_row(contact, entry))
        .collect())
}

fn contacted_row(contact: LastContact, entry: DueRecall) -> Row {
    Row {
        key: entry.patient_id.clone(),
        cells: vec![
            Cell::Text(entry.patient_name),
            Cell::Text(date_text(entry.due_date)),
            Cell::Text(date_text(contact.contacted_on)),
            Cell::Text(outcome_label(contact.outcome).to_string()),
        ],
        drill: None,
        patient_id: Some(entry.patient_id),
    }
}

struct Stopped {
    patient_id: String,
    patient: String,
    stop: OutreachStop,
    last_visit: Option<NaiveDate>,
}

fn stop_candidates(db: &Db) -> rusqlite::Result<Vec<(String, String, String)>> {
    let mut statement = db.conn().prepare(
        "SELECT patient.id, person.first_name, person.last_name, patient.home_office_id \
         FROM patient JOIN person ON person.id = patient.person_id \
         WHERE patient.record_state = ?1 AND patient.outreach_stop IS NOT NULL",
    )?;
    statement
        .query_map(params![ACTIVE_STATUS], |row| {
            Ok((
                row.get::<_, String>(0)?,
                display_name(&row.get::<_, String>(1)?, &row.get::<_, String>(2)?),
                row.get::<_, String>(3)?,
            ))
        })?
        .collect()
}

fn stopped_patients(
    db: &Db,
    held: &BTreeSet<String>,
    office_id: Option<&str>,
) -> Result<Vec<Stopped>, ReportError> {
    let mut stopped = Vec::new();
    for (patient_id, patient, _) in stop_candidates(db)?
        .into_iter()
        .filter(|(_, _, home)| in_scope(home, held, office_id))
    {
        let Some(stop) = outreach::stop_of(db, &patient_id)? else {
            continue;
        };
        stopped.push(Stopped {
            last_visit: last_visit(db, &patient_id)?,
            patient_id,
            patient,
            stop,
        });
    }
    Ok(stopped)
}

fn last_visit(db: &Db, patient_id: &str) -> rusqlite::Result<Option<NaiveDate>> {
    let Some(chart_id) = lists::office_chart_id(db, patient_id)? else {
        return Ok(None);
    };
    Ok(latest_completed(db, &chart_id)?.map(|(_, date)| date))
}

fn stopped_rows(
    db: &Db,
    held: &BTreeSet<String>,
    office_id: Option<&str>,
) -> Result<Vec<Row>, ReportError> {
    let mut stopped = stopped_patients(db, held, office_id)?;
    stopped.sort_by(|left, right| {
        (left.stop.stopped_on, &left.patient, &left.patient_id).cmp(&(
            right.stop.stopped_on,
            &right.patient,
            &right.patient_id,
        ))
    });
    Ok(stopped.into_iter().map(stopped_row).collect())
}

fn stopped_row(stopped: Stopped) -> Row {
    Row {
        key: stopped.patient_id.clone(),
        cells: vec![
            Cell::Text(stopped.patient),
            Cell::Text(capitalized(stopped.stop.reason.label())),
            Cell::Text(date_text(stopped.stop.stopped_on)),
            stopped
                .last_visit
                .map_or(Cell::Empty, |date| Cell::Text(date_text(date))),
        ],
        drill: None,
        patient_id: Some(stopped.patient_id),
    }
}

fn campaign_rows(
    db: &Db,
    held: &BTreeSet<String>,
    office_id: Option<&str>,
) -> Result<Vec<Row>, ReportError> {
    let due = lists::due_rows(db, held).map_err(CommandError::from)?;
    let mut eligible: Vec<(DueRecall, Option<String>)> = Vec::new();
    for entry in due {
        if !at_office(db, &entry.patient_id, held, office_id)? {
            continue;
        }
        if communication::is_marketing_opted_out(db, &entry.patient_id)? {
            continue;
        }
        let preference = communication::preference_of(db, &entry.patient_id)?
            .map(|pref| pref.delivery_rule().to_string());
        eligible.push((entry, preference));
    }
    eligible.sort_by(|(left, _), (right, _)| {
        (left.due_date, &left.patient_name, &left.patient_id).cmp(&(
            right.due_date,
            &right.patient_name,
            &right.patient_id,
        ))
    });
    Ok(eligible
        .into_iter()
        .map(|(entry, preference)| Row {
            key: entry.patient_id.clone(),
            cells: vec![
                Cell::Text(entry.patient_name),
                Cell::Text(date_text(entry.due_date)),
                preference.map_or(Cell::Empty, Cell::Text),
            ],
            drill: None,
            patient_id: Some(entry.patient_id),
        })
        .collect())
}

fn applied_filters(view: View) -> Vec<AppliedFilter> {
    match view {
        View::Contacted => Vec::new(),
        View::Stopped => vec![AppliedFilter {
            name: Filter::GroupBy.name().to_string(),
            value: STOPPED.to_string(),
            label: STOPPED_LABEL.to_string(),
        }],
        View::Campaign => vec![AppliedFilter {
            name: Filter::GroupBy.name().to_string(),
            value: CAMPAIGN.to_string(),
            label: CAMPAIGN_LABEL.to_string(),
        }],
    }
}

fn run(
    db: &Db,
    reader: &Reader,
    held: &BTreeSet<String>,
    request: &ReportRequest,
) -> Result<Report, ReportError> {
    if request.group_by.as_deref() == Some(EFFECTIVENESS) {
        return recall_effectiveness::run(db, reader, held, request);
    }
    if request.user_id.is_some() {
        return Err(ReportError::Invalid(Filter::User.name()));
    }
    let view = View::parse(request.group_by.as_deref())?;
    let office_id = request.office_id.as_deref();
    let rows = match view {
        View::Contacted => contacted_rows(db, held, office_id)?,
        View::Stopped => stopped_rows(db, held, office_id)?,
        View::Campaign => campaign_rows(db, held, office_id)?,
    };
    Ok(Report {
        name: NAME.to_string(),
        title: DEF.title.to_string(),
        generated_at: db.now_utc(),
        period: None,
        office_id: request.office_id.clone(),
        filters: applied_filters(view),
        columns: view.columns(),
        rows,
        totals: None,
        totals_drill: None,
        definitions: view.definitions(),
        drilled: false,
    })
}
