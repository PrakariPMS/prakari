use chrono::NaiveDate;
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};
use rusqlite::{OptionalExtension, params};

use crate::commands::{self, Change, CommandError, CommandRequest};
use crate::dates::{SqlDate, SqlInstant};
use crate::db::Db;
use crate::ids::new_ulid;
use crate::lists;
use crate::local_time::{self, ZoneError};
use crate::patients::{PersonError, display_name};
use crate::permissions::{Access, Permission};

const SET_OUTREACH_STOP: &str = "set_outreach_stop";
const RECORD_RECALL_CONTACT: &str = "record_recall_contact";
const PATIENT_TABLE: &str = "patient";
const OUTREACH_STOP_FIELD: &str = "outreach_stop";
const ACTIVE_STATE: &str = "active";
const EDIT: Access = Access {
    permission: Permission::PatientEdit,
    office_id: None,
};
const VIEW_SCHEDULE: Access = Access {
    permission: Permission::ScheduleView,
    office_id: None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutreachReason {
    Moved,
    Deceased,
    DoNotContact,
    DeclinedRecall,
}

impl OutreachReason {
    pub fn as_str(self) -> &'static str {
        match self {
            OutreachReason::Moved => "moved",
            OutreachReason::Deceased => "deceased",
            OutreachReason::DoNotContact => "do_not_contact",
            OutreachReason::DeclinedRecall => "declined_recall",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            OutreachReason::Moved => "moved away",
            OutreachReason::Deceased => "deceased",
            OutreachReason::DoNotContact => "do not contact",
            OutreachReason::DeclinedRecall => "declined recall",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text {
            "moved" => Some(OutreachReason::Moved),
            "deceased" => Some(OutreachReason::Deceased),
            "do_not_contact" => Some(OutreachReason::DoNotContact),
            "declined_recall" => Some(OutreachReason::DeclinedRecall),
            _ => None,
        }
    }

    fn needs_no_visit_booked(self) -> bool {
        matches!(self, OutreachReason::Moved | OutreachReason::Deceased)
    }

    pub(crate) fn refuses_contact_about(self, purpose: ContactPurpose) -> bool {
        matches!(
            purpose,
            ContactPurpose::Recall | ContactPurpose::Reactivation
        ) || self != OutreachReason::DeclinedRecall
    }
}

impl ToSql for OutreachReason {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(self.as_str().into())
    }
}

impl FromSql for OutreachReason {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        value
            .as_str()
            .and_then(|text| Self::parse(text).ok_or(FromSqlError::InvalidType))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContactPurpose {
    Recall,
    Treatment,
    Reactivation,
}

impl ToSql for ContactPurpose {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(match self {
            ContactPurpose::Recall => "recall",
            ContactPurpose::Treatment => "treatment",
            ContactPurpose::Reactivation => "reactivation",
        }
        .into())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContactOutcome {
    WillCall,
    LeftMessage,
    NoAnswer,
    Declined,
    Booked,
}

impl ContactOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            ContactOutcome::WillCall => "will_call",
            ContactOutcome::LeftMessage => "left_message",
            ContactOutcome::NoAnswer => "no_answer",
            ContactOutcome::Declined => "declined",
            ContactOutcome::Booked => "booked",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "will_call" => Some(ContactOutcome::WillCall),
            "left_message" => Some(ContactOutcome::LeftMessage),
            "no_answer" => Some(ContactOutcome::NoAnswer),
            "declined" => Some(ContactOutcome::Declined),
            "booked" => Some(ContactOutcome::Booked),
            _ => None,
        }
    }
}

impl ToSql for ContactOutcome {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(self.as_str().into())
    }
}

impl FromSql for ContactOutcome {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        value
            .as_str()
            .and_then(|text| Self::parse(text).ok_or(FromSqlError::InvalidType))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutreachStop {
    pub reason: OutreachReason,
    pub stopped_on: NaiveDate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LastContact {
    pub contacted_on: NaiveDate,
    pub outcome: ContactOutcome,
}

pub(crate) struct Subject {
    pub(crate) name: String,
    pub(crate) home_office_id: String,
    pub(crate) stop: Option<OutreachReason>,
    pub(crate) deceased_on: Option<NaiveDate>,
}

pub(crate) fn active_subject(db: &Db, patient_id: &str) -> Result<Subject, PersonError> {
    let (subject, state) = db
        .conn()
        .query_row(
            "SELECT person.first_name, person.last_name, patient.home_office_id, \
                    patient.outreach_stop, person.deceased_on, patient.record_state \
             FROM patient JOIN person ON person.id = patient.person_id WHERE patient.id = ?1",
            [patient_id],
            |row| {
                Ok((
                    Subject {
                        name: display_name(&row.get::<_, String>(0)?, &row.get::<_, String>(1)?),
                        home_office_id: row.get(2)?,
                        stop: row.get(3)?,
                        deceased_on: row.get::<_, Option<SqlDate>>(4)?.map(|date| date.0),
                    },
                    row.get::<_, String>(5)?,
                ))
            },
        )
        .optional()?
        .ok_or(PersonError::UnknownPatient)?;
    if state == ACTIVE_STATE {
        Ok(subject)
    } else {
        Err(PersonError::PatientNotActive)
    }
}

pub fn set_outreach_stop(
    db: &Db,
    request: &CommandRequest,
    patient_id: &str,
    reason: Option<OutreachReason>,
) -> Result<String, CommandError> {
    commands::run_refusable(
        db,
        SET_OUTREACH_STOP,
        request,
        EDIT,
        Some(patient_id),
        |db, command_id| {
            commands::require_permission(db, request.user_id, &VIEW_SCHEDULE)?;
            write_stop(db, request, patient_id, reason, command_id)
        },
    )
}

fn write_stop(
    db: &Db,
    request: &CommandRequest,
    patient_id: &str,
    reason: Option<OutreachReason>,
    command_id: &str,
) -> Result<String, CommandError> {
    let subject = active_subject(db, patient_id)?;
    if subject.stop == reason {
        return Err(PersonError::OutreachUnchanged {
            name: subject.name,
            stopped: reason,
        }
        .into());
    }
    if reason.is_some_and(OutreachReason::needs_no_visit_booked)
        && has_visit_booked(db, patient_id)?
    {
        return Err(PersonError::VisitBooked { name: subject.name }.into());
    }
    store_stop(db, patient_id, reason)?;
    commands::record_changes(
        db,
        command_id,
        &[Change::of(
            OUTREACH_STOP_FIELD,
            subject.stop.map(OutreachReason::as_str),
            reason.map(OutreachReason::as_str),
        )],
    )?;
    commands::audit_success(
        db,
        request,
        SET_OUTREACH_STOP,
        PATIENT_TABLE,
        patient_id,
        Some(patient_id),
        command_id,
    )?;
    Ok(patient_id.to_string())
}

fn has_visit_booked(db: &Db, patient_id: &str) -> rusqlite::Result<bool> {
    match lists::office_chart_id(db, patient_id)? {
        Some(chart_id) => lists::has_future_appointment(db, &chart_id, db.now_utc()),
        None => Ok(false),
    }
}

fn store_stop(db: &Db, patient_id: &str, reason: Option<OutreachReason>) -> rusqlite::Result<()> {
    db.conn().execute(
        "UPDATE patient SET outreach_stop = ?2, outreach_stop_at = ?3 WHERE id = ?1",
        params![patient_id, reason, reason.map(|_| SqlInstant(db.now_utc()))],
    )?;
    Ok(())
}

pub fn record_recall_contact(
    db: &Db,
    request: &CommandRequest,
    patient_id: &str,
    purpose: ContactPurpose,
    outcome: ContactOutcome,
) -> Result<String, CommandError> {
    commands::run_refusable(
        db,
        RECORD_RECALL_CONTACT,
        request,
        EDIT,
        Some(patient_id),
        |db, command_id| {
            commands::require_permission(db, request.user_id, &VIEW_SCHEDULE)?;
            write_contact(db, request, patient_id, purpose, outcome, command_id)
        },
    )
}

pub(crate) fn write_contact(
    db: &Db,
    request: &CommandRequest,
    patient_id: &str,
    purpose: ContactPurpose,
    outcome: ContactOutcome,
    command_id: &str,
) -> Result<String, CommandError> {
    let subject = active_subject(db, patient_id)?;
    if let Some(deceased_on) = subject.deceased_on {
        return Err(PersonError::PersonDeceased { deceased_on }.into());
    }
    if let Some(reason) = subject
        .stop
        .filter(|reason| reason.refuses_contact_about(purpose))
    {
        return Err(PersonError::OutreachStopped {
            name: subject.name,
            reason,
        }
        .into());
    }
    let contacted_on = local_time::local_today(db, &subject.home_office_id)?;
    let id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO recall_contact \
         (id, position, patient_id, purpose, outcome, contacted_on, recorded_at, command_id) \
         VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM recall_contact), ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            id,
            patient_id,
            purpose,
            outcome,
            SqlDate(contacted_on),
            SqlInstant(db.now_utc()),
            command_id
        ],
    )?;
    if purpose == ContactPurpose::Recall && outcome == ContactOutcome::Declined {
        store_stop(db, patient_id, Some(OutreachReason::DeclinedRecall))?;
        commands::record_changes(
            db,
            command_id,
            &[Change::of(
                OUTREACH_STOP_FIELD,
                subject.stop.map(OutreachReason::as_str),
                Some(OutreachReason::DeclinedRecall.as_str()),
            )],
        )?;
    }
    commands::audit_success(
        db,
        request,
        RECORD_RECALL_CONTACT,
        PATIENT_TABLE,
        patient_id,
        Some(patient_id),
        command_id,
    )?;
    Ok(id)
}

pub(crate) fn last_contact(
    db: &Db,
    patient_id: &str,
    counted_from: NaiveDate,
) -> rusqlite::Result<Option<LastContact>> {
    let patients = crate::patient_merge::merged_patient_ids_expr("patient_id");
    db.conn()
        .query_row(
            &format!(
                "SELECT contacted_on, outcome FROM recall_contact \
                 WHERE {patients} AND purpose = 'recall' AND contacted_on >= ?2 \
                 ORDER BY position DESC LIMIT 1"
            ),
            params![patient_id, SqlDate(counted_from)],
            |row| {
                Ok(LastContact {
                    contacted_on: row.get::<_, SqlDate>(0)?.0,
                    outcome: row.get(1)?,
                })
            },
        )
        .optional()
}

pub(crate) fn stop_of(db: &Db, patient_id: &str) -> Result<Option<OutreachStop>, ZoneError> {
    let stored: Option<(OutreachReason, SqlInstant, String)> = db
        .conn()
        .query_row(
            "SELECT outreach_stop, outreach_stop_at, home_office_id FROM patient \
             WHERE id = ?1 AND outreach_stop IS NOT NULL",
            [patient_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    stored
        .map(|(reason, stopped_at, office_id)| {
            Ok(OutreachStop {
                reason,
                stopped_on: local_time::local_date_at(db, &office_id, stopped_at.0)?,
            })
        })
        .transpose()
}
