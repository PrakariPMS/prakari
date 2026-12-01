use std::collections::BTreeSet;

use chrono::{Months, NaiveDate};
use rusqlite::{OptionalExtension, params};

use crate::clinical::procedure_lifecycle::COMPLETED_STATUS;
use crate::commands::{self, CommandError, CommandRequest, ReadTarget, Reader};
use crate::dates::SqlDate;
use crate::db::Db;
use crate::ids::new_ulid;
use crate::lists;
use crate::local_time;
use crate::permissions::{Access, Permission};

const CREATE_RECALL_TYPE: &str = "create_recall_type";
const SET_RECALL_TYPE_ACTIVE: &str = "set_recall_type_active";
const SET_RECALL_TYPE_TRIGGERS: &str = "set_recall_type_triggers";
const SET_PATIENT_RECALL: &str = "set_patient_recall";
const RECALL_DUE_BY_TYPE: &str = "recall_due_by_type";

const RECALL_TYPE_TABLE: &str = "recall_type";
const PATIENT_RECALL_TABLE: &str = "patient_recall";
const CHART_TABLE: &str = "chart";
const OFFICE_SCOPE: &str = "office";
const OFFICE_CHART_ROLE: &str = "office";
const ACTIVE_STATE: &str = "active";

pub const MIN_RECALL_TYPE_INTERVAL_MONTHS: u32 = 1;
pub const MAX_RECALL_TYPE_INTERVAL_MONTHS: u32 = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewRecallType<'a> {
    pub name: &'a str,
    pub default_interval_months: u32,
    pub trigger_code_ids: &'a [&'a str],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PatientRecallInput<'a> {
    pub chart_id: &'a str,
    pub recall_type_id: &'a str,
    pub interval_months_override: Option<u32>,
    pub disabled: bool,
    pub disabled_reason: Option<&'a str>,
    pub note: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecallDueByType {
    pub patient_id: String,
    pub chart_id: String,
    pub recall_type_id: String,
    pub recall_type_name: String,
    pub interval_months: u32,
    pub last_service_date: NaiveDate,
    pub due_on: NaiveDate,
    pub has_future_appointment: bool,
}

#[derive(Debug)]
pub enum RecallTypeError {
    NameRequired,
    DuplicateName,
    IntervalOutOfRange,
    UnknownRecallType,
    UnknownProcedureCode,
    UnknownChart,
    ChartNotActive,
    DisabledReasonRequired,
    DisabledReasonNotAllowed,
    UnknownOffice,
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for RecallTypeError {
    fn from(failure: rusqlite::Error) -> Self {
        RecallTypeError::Database(failure)
    }
}

impl From<RecallTypeError> for CommandError {
    fn from(failure: RecallTypeError) -> Self {
        match failure {
            RecallTypeError::Database(inner) => CommandError::Database(inner),
            other => CommandError::RecallType(other),
        }
    }
}

struct ChartScope {
    patient_id: String,
    home_office_id: String,
}

struct ActiveChart {
    patient_id: String,
    practice_id: String,
}

struct DueCandidate {
    patient_id: String,
    chart_id: String,
    recall_type_id: String,
    recall_type_name: String,
    interval_months: u32,
    last_service_date: NaiveDate,
}

pub fn create_recall_type(
    db: &Db,
    request: &CommandRequest,
    input: &NewRecallType,
) -> Result<String, CommandError> {
    commands::run_refusable_practice_wide(
        db,
        CREATE_RECALL_TYPE,
        request,
        Permission::SetupCatalog,
        None,
        |db, command| -> Result<String, CommandError> {
            let trimmed_name = input.name.trim();
            if trimmed_name.is_empty() {
                return Err(RecallTypeError::NameRequired.into());
            }
            validate_interval(input.default_interval_months)?;
            let practice_id = local_time::the_practice_id(db)?;
            let duplicate: bool = db.conn().query_row(
                "SELECT EXISTS(SELECT 1 FROM recall_type WHERE practice_id = ?1 AND name = ?2)",
                params![&practice_id, trimmed_name],
                |row| row.get(0),
            )?;
            if duplicate {
                return Err(RecallTypeError::DuplicateName.into());
            }
            let unique_codes: BTreeSet<&str> = input.trigger_code_ids.iter().copied().collect();
            validate_procedure_codes(db, &practice_id, &unique_codes)?;
            let id = new_ulid(db)?;
            db.conn().execute(
                "INSERT INTO recall_type \
                 (id, practice_id, name, default_interval_months, active, command_id) \
                 VALUES (?1, ?2, ?3, ?4, 1, ?5)",
                params![
                    &id,
                    &practice_id,
                    trimmed_name,
                    input.default_interval_months,
                    command.id(),
                ],
            )?;
            for code_id in unique_codes {
                db.conn().execute(
                    "INSERT INTO recall_type_trigger_code (recall_type_id, procedure_code_id) \
                     VALUES (?1, ?2)",
                    params![&id, code_id],
                )?;
            }
            commands::audit_success(
                db,
                request,
                CREATE_RECALL_TYPE,
                RECALL_TYPE_TABLE,
                &id,
                None,
                command.id(),
            )?;
            Ok(id)
        },
    )
}

pub fn set_recall_type_active(
    db: &Db,
    request: &CommandRequest,
    recall_type_id: &str,
    active: bool,
) -> Result<String, CommandError> {
    commands::run_refusable_practice_wide(
        db,
        SET_RECALL_TYPE_ACTIVE,
        request,
        Permission::SetupCatalog,
        None,
        |db, command| -> Result<String, CommandError> {
            let practice_id = local_time::the_practice_id(db)?;
            require_recall_type_in_practice(db, recall_type_id, &practice_id)?;
            db.conn().execute(
                "UPDATE recall_type SET active = ?2, command_id = ?3 WHERE id = ?1",
                params![recall_type_id, i64::from(active), command.id()],
            )?;
            commands::audit_success(
                db,
                request,
                SET_RECALL_TYPE_ACTIVE,
                RECALL_TYPE_TABLE,
                recall_type_id,
                None,
                command.id(),
            )?;
            Ok(recall_type_id.to_string())
        },
    )
}

pub fn set_recall_type_triggers(
    db: &Db,
    request: &CommandRequest,
    recall_type_id: &str,
    procedure_code_ids: &[&str],
) -> Result<String, CommandError> {
    commands::run_refusable_practice_wide(
        db,
        SET_RECALL_TYPE_TRIGGERS,
        request,
        Permission::SetupCatalog,
        None,
        |db, command| -> Result<String, CommandError> {
            let practice_id = local_time::the_practice_id(db)?;
            require_recall_type_in_practice(db, recall_type_id, &practice_id)?;
            let unique_codes: BTreeSet<&str> = procedure_code_ids.iter().copied().collect();
            validate_procedure_codes(db, &practice_id, &unique_codes)?;
            db.conn().execute(
                "DELETE FROM recall_type_trigger_code WHERE recall_type_id = ?1",
                [recall_type_id],
            )?;
            for code_id in unique_codes {
                db.conn().execute(
                    "INSERT INTO recall_type_trigger_code (recall_type_id, procedure_code_id) \
                     VALUES (?1, ?2)",
                    params![recall_type_id, code_id],
                )?;
            }
            db.conn().execute(
                "UPDATE recall_type SET command_id = ?2 WHERE id = ?1",
                params![recall_type_id, command.id()],
            )?;
            commands::audit_success(
                db,
                request,
                SET_RECALL_TYPE_TRIGGERS,
                RECALL_TYPE_TABLE,
                recall_type_id,
                None,
                command.id(),
            )?;
            Ok(recall_type_id.to_string())
        },
    )
}

pub fn set_patient_recall(
    db: &Db,
    request: &CommandRequest,
    input: &PatientRecallInput,
) -> Result<String, CommandError> {
    let scope = chart_scope(db, input.chart_id)?;
    let offices = match &scope {
        Some(chart) => vec![chart.home_office_id.clone()],
        None => all_office_ids(db)?,
    };
    commands::run_refusable_at_offices(
        db,
        SET_PATIENT_RECALL,
        request,
        Permission::PatientEdit,
        &offices,
        scope.as_ref().map(|chart| chart.patient_id.as_str()),
        |db, command| -> Result<String, RecallTypeError> {
            let chart = require_active_office_chart(db, input.chart_id)?;
            require_recall_type_in_practice(db, input.recall_type_id, &chart.practice_id)?;
            if let Some(months) = input.interval_months_override {
                validate_interval(months)?;
            }
            let disabled_reason = trim_optional(input.disabled_reason);
            if input.disabled && disabled_reason.is_none() {
                return Err(RecallTypeError::DisabledReasonRequired);
            }
            if !input.disabled && disabled_reason.is_some() {
                return Err(RecallTypeError::DisabledReasonNotAllowed);
            }
            let note = trim_optional(input.note);
            let existing: Option<String> = db
                .conn()
                .query_row(
                    "SELECT id FROM patient_recall \
                     WHERE chart_id = ?1 AND recall_type_id = ?2",
                    params![input.chart_id, input.recall_type_id],
                    |row| row.get(0),
                )
                .optional()?;
            let id = match existing {
                Some(existing_id) => {
                    db.conn().execute(
                        "UPDATE patient_recall \
                         SET interval_months_override = ?2, \
                             disabled = ?3, \
                             disabled_reason = ?4, \
                             note = ?5, \
                             command_id = ?6 \
                         WHERE id = ?1",
                        params![
                            &existing_id,
                            input.interval_months_override,
                            i64::from(input.disabled),
                            disabled_reason,
                            note,
                            command.id(),
                        ],
                    )?;
                    existing_id
                }
                None => {
                    let id = new_ulid(db)?;
                    db.conn().execute(
                        "INSERT INTO patient_recall \
                         (id, chart_id, recall_type_id, interval_months_override, \
                          disabled, disabled_reason, note, command_id) \
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                        params![
                            &id,
                            input.chart_id,
                            input.recall_type_id,
                            input.interval_months_override,
                            i64::from(input.disabled),
                            disabled_reason,
                            note,
                            command.id(),
                        ],
                    )?;
                    id
                }
            };
            commands::audit_success(
                db,
                request,
                SET_PATIENT_RECALL,
                PATIENT_RECALL_TABLE,
                &id,
                Some(&chart.patient_id),
                command.id(),
            )?;
            Ok(id)
        },
    )
}

pub fn recall_due_by_type(
    db: &Db,
    reader: &Reader,
    office_id: &str,
    recall_type_id: Option<&str>,
    as_of: NaiveDate,
) -> Result<Vec<RecallDueByType>, CommandError> {
    commands::read(
        db,
        reader,
        RECALL_DUE_BY_TYPE,
        Access {
            permission: Permission::ScheduleView,
            office_id: Some(office_id),
        },
        ReadTarget::Scope {
            table: OFFICE_SCOPE,
            id: office_id,
        },
        |db| -> Result<Vec<RecallDueByType>, RecallTypeError> {
            let practice_id = office_practice_id(db, office_id)?;
            if let Some(requested_id) = recall_type_id {
                require_recall_type_in_practice(db, requested_id, &practice_id)?;
            }
            let rows = compute_due_by_type(db, office_id, &practice_id, recall_type_id, as_of)?;
            for row in &rows {
                commands::audit_read_once(
                    db,
                    reader.user_id,
                    RECALL_DUE_BY_TYPE,
                    CHART_TABLE,
                    &row.chart_id,
                    &row.patient_id,
                )?;
            }
            Ok(rows)
        },
    )
}

fn compute_due_by_type(
    db: &Db,
    office_id: &str,
    practice_id: &str,
    recall_type_id: Option<&str>,
    as_of: NaiveDate,
) -> rusqlite::Result<Vec<RecallDueByType>> {
    let candidates = due_candidates(db, office_id, practice_id, recall_type_id)?;
    let now = db.now_utc();
    let mut due = Vec::new();
    for candidate in candidates {
        let Some(due_on) = candidate
            .last_service_date
            .checked_add_months(Months::new(candidate.interval_months))
        else {
            continue;
        };
        if due_on <= as_of {
            let has_future_appointment =
                lists::has_future_appointment(db, &candidate.chart_id, now)?;
            due.push(RecallDueByType {
                patient_id: candidate.patient_id,
                chart_id: candidate.chart_id,
                recall_type_id: candidate.recall_type_id,
                recall_type_name: candidate.recall_type_name,
                interval_months: candidate.interval_months,
                last_service_date: candidate.last_service_date,
                due_on,
                has_future_appointment,
            });
        }
    }
    due.sort_by(|left, right| {
        (
            left.due_on,
            &left.recall_type_name,
            &left.patient_id,
            &left.recall_type_id,
        )
            .cmp(&(
                right.due_on,
                &right.recall_type_name,
                &right.patient_id,
                &right.recall_type_id,
            ))
    });
    Ok(due)
}

fn due_candidates(
    db: &Db,
    office_id: &str,
    practice_id: &str,
    recall_type_id: Option<&str>,
) -> rusqlite::Result<Vec<DueCandidate>> {
    let mut statement = db.conn().prepare(
        "SELECT patient.id, chart.id, recall_type.id, recall_type.name, \
                COALESCE(patient_recall.interval_months_override, recall_type.default_interval_months), \
                MAX(procedure.service_date) \
         FROM chart \
         JOIN patient ON patient.id = chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         JOIN recall_type ON recall_type.practice_id = patient.practice_id \
         JOIN recall_type_trigger_code \
           ON recall_type_trigger_code.recall_type_id = recall_type.id \
         JOIN procedure \
           ON procedure.chart_id = chart.id \
          AND procedure.procedure_code_id = recall_type_trigger_code.procedure_code_id \
         LEFT JOIN patient_recall \
           ON patient_recall.chart_id = chart.id \
          AND patient_recall.recall_type_id = recall_type.id \
         WHERE chart.role = ?1 \
           AND chart.record_state = ?2 \
           AND patient.record_state = ?2 \
           AND person.record_state = ?2 \
           AND person.deceased_on IS NULL \
           AND patient.home_office_id = ?3 \
           AND recall_type.practice_id = ?4 \
           AND recall_type.active = 1 \
           AND (?5 IS NULL OR recall_type.id = ?5) \
           AND procedure.status = ?6 \
           AND COALESCE(patient_recall.disabled, 0) = 0 \
         GROUP BY chart.id, recall_type.id",
    )?;
    statement
        .query_map(
            params![
                OFFICE_CHART_ROLE,
                ACTIVE_STATE,
                office_id,
                practice_id,
                recall_type_id,
                COMPLETED_STATUS,
            ],
            |row| {
                Ok(DueCandidate {
                    patient_id: row.get(0)?,
                    chart_id: row.get(1)?,
                    recall_type_id: row.get(2)?,
                    recall_type_name: row.get(3)?,
                    interval_months: row.get(4)?,
                    last_service_date: row.get::<_, SqlDate>(5)?.0,
                })
            },
        )?
        .collect()
}

fn validate_interval(months: u32) -> Result<(), RecallTypeError> {
    if (MIN_RECALL_TYPE_INTERVAL_MONTHS..=MAX_RECALL_TYPE_INTERVAL_MONTHS).contains(&months) {
        Ok(())
    } else {
        Err(RecallTypeError::IntervalOutOfRange)
    }
}

fn validate_procedure_codes(
    db: &Db,
    practice_id: &str,
    code_ids: &BTreeSet<&str>,
) -> Result<(), RecallTypeError> {
    for code_id in code_ids {
        let exists: bool = db.conn().query_row(
            "SELECT EXISTS(SELECT 1 FROM procedurecode WHERE id = ?1 AND practice_id = ?2)",
            params![code_id, practice_id],
            |row| row.get(0),
        )?;
        if !exists {
            return Err(RecallTypeError::UnknownProcedureCode);
        }
    }
    Ok(())
}

fn require_recall_type_in_practice(
    db: &Db,
    recall_type_id: &str,
    practice_id: &str,
) -> Result<(), RecallTypeError> {
    let exists: bool = db.conn().query_row(
        "SELECT EXISTS(SELECT 1 FROM recall_type WHERE id = ?1 AND practice_id = ?2)",
        params![recall_type_id, practice_id],
        |row| row.get(0),
    )?;
    if exists {
        Ok(())
    } else {
        Err(RecallTypeError::UnknownRecallType)
    }
}

fn office_practice_id(db: &Db, office_id: &str) -> Result<String, RecallTypeError> {
    db.conn()
        .query_row(
            "SELECT practice_id FROM office WHERE id = ?1",
            [office_id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(RecallTypeError::UnknownOffice)
}

fn chart_scope(db: &Db, chart_id: &str) -> rusqlite::Result<Option<ChartScope>> {
    db.conn()
        .query_row(
            "SELECT patient.id, patient.home_office_id \
             FROM chart \
             JOIN patient ON patient.id = chart.patient_id \
             WHERE chart.id = ?1",
            [chart_id],
            |row| {
                Ok(ChartScope {
                    patient_id: row.get(0)?,
                    home_office_id: row.get(1)?,
                })
            },
        )
        .optional()
}

fn require_active_office_chart(db: &Db, chart_id: &str) -> Result<ActiveChart, RecallTypeError> {
    let row: Option<(String, String, String, String, String)> = db
        .conn()
        .query_row(
            "SELECT patient.id, patient.practice_id, chart.role, chart.record_state, patient.record_state \
             FROM chart \
             JOIN patient ON patient.id = chart.patient_id \
             WHERE chart.id = ?1",
            [chart_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
        )
        .optional()?;
    let Some((patient_id, practice_id, role, chart_state, patient_state)) = row else {
        return Err(RecallTypeError::UnknownChart);
    };
    if role == OFFICE_CHART_ROLE && chart_state == ACTIVE_STATE && patient_state == ACTIVE_STATE {
        Ok(ActiveChart {
            patient_id,
            practice_id,
        })
    } else {
        Err(RecallTypeError::ChartNotActive)
    }
}

fn all_office_ids(db: &Db) -> rusqlite::Result<Vec<String>> {
    let mut statement = db.conn().prepare("SELECT id FROM office ORDER BY id")?;
    statement.query_map([], |row| row.get(0))?.collect()
}

fn trim_optional(text: Option<&str>) -> Option<&str> {
    text.map(str::trim).filter(|value| !value.is_empty())
}
