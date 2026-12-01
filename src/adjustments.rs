use rusqlite::{OptionalExtension, params};

use crate::commands::{self, CommandError, CommandRequest};
use crate::db::Db;
use crate::ids::new_ulid;
use crate::journal::{self, JournalError, NewEntry, NewLine};
use crate::local_time::{self, ZoneError};
use crate::permissions::{self, Access, Permission};

const POST_PATIENT_ADJUSTMENT: &str = "post_patient_adjustment";
const PATIENT_ADJUSTMENT_TABLE: &str = "patient_adjustment";
const OFFICE_CHART_ROLE: &str = "office";
const ACTIVE_RECORD_STATE: &str = "active";
const ACCOUNTS_RECEIVABLE: &str = "accounts_receivable";
const DISCOUNT: &str = "discount";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewPatientAdjustment<'a> {
    pub patient_id: &'a str,
    pub office_id: &'a str,
    pub amount_cents: i64,
    pub reason: &'a str,
}

#[derive(Debug)]
pub enum AdjustmentError {
    AmountZero,
    AmountOverflow,
    ReasonRequired,
    UnknownOffice,
    UnknownPatient,
    NoOpenResponsibleParty,
    MissingAccount { role: &'static str },
    Zone(ZoneError),
    Journal(JournalError),
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for AdjustmentError {
    fn from(failure: rusqlite::Error) -> Self {
        AdjustmentError::Database(failure)
    }
}

impl From<ZoneError> for AdjustmentError {
    fn from(failure: ZoneError) -> Self {
        match failure {
            ZoneError::Database(inner) => AdjustmentError::Database(inner),
            other => AdjustmentError::Zone(other),
        }
    }
}

impl From<JournalError> for AdjustmentError {
    fn from(failure: JournalError) -> Self {
        match failure {
            JournalError::Database(inner) => AdjustmentError::Database(inner),
            JournalError::Zone(inner) => AdjustmentError::from(inner),
            other => AdjustmentError::Journal(other),
        }
    }
}

impl From<AdjustmentError> for CommandError {
    fn from(failure: AdjustmentError) -> Self {
        match failure {
            AdjustmentError::Database(inner) => CommandError::Database(inner),
            AdjustmentError::Zone(inner) => CommandError::from(inner),
            AdjustmentError::Journal(inner) => inner.into(),
            other => CommandError::Adjustment(other),
        }
    }
}

pub fn post_patient_adjustment(
    db: &Db,
    request: &CommandRequest,
    adjustment: &NewPatientAdjustment,
) -> Result<String, CommandError> {
    let audit_patient_id = existing_patient_id(db, adjustment.patient_id)?;
    commands::run_refusable(
        db,
        POST_PATIENT_ADJUSTMENT,
        request,
        Access {
            permission: Permission::MoneyAdjust,
            office_id: Some(adjustment.office_id),
        },
        audit_patient_id.as_deref(),
        |db, command_id| -> Result<String, CommandError> {
            let front_desk = permissions::money_adjust_is_front_desk_capped(
                db,
                request.user_id,
                adjustment.office_id,
            )?;
            if front_desk {
                let cap_cents = practice_adjustment_cap_cents(db)?;
                if !permissions::front_desk_adjustment_allowed(adjustment.amount_cents, cap_cents) {
                    return Err(CommandError::Forbidden {
                        permission: Permission::MoneyAdjust,
                    });
                }
            }
            if adjustment.amount_cents == 0 {
                return Err(AdjustmentError::AmountZero.into());
            }
            let Some(magnitude) = adjustment.amount_cents.checked_abs() else {
                return Err(AdjustmentError::AmountOverflow.into());
            };
            let reason = adjustment.reason.trim();
            if reason.is_empty() {
                return Err(AdjustmentError::ReasonRequired.into());
            }
            let practice_id = office_practice_id(db, adjustment.office_id)?;
            let chart_id = active_office_chart(db, adjustment.patient_id, &practice_id)?;
            let responsible_person_id = open_responsible_person(db, adjustment.patient_id)?;
            let occurred_on =
                local_time::local_today(db, adjustment.office_id).map_err(AdjustmentError::from)?;
            let discount_account = account_id_for_role(db, &practice_id, DISCOUNT)?;
            let receivable_account = account_id_for_role(db, &practice_id, ACCOUNTS_RECEIVABLE)?;
            let lines = adjustment_lines(
                adjustment.amount_cents,
                magnitude,
                adjustment.office_id,
                &chart_id,
                &responsible_person_id,
                &discount_account,
                &receivable_account,
            );
            let entry_id = journal::post_entry(
                db,
                &NewEntry {
                    practice_id: &practice_id,
                    occurred_on,
                    command_id: command_id.id(),
                    lines: &lines,
                },
            )?;
            let adjustment_id = new_ulid(db)?;
            db.conn().execute(
                "INSERT INTO patient_adjustment \
                 (id, entry_id, patient_id, office_id, amount_cents, reason, front_desk, command_id) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    adjustment_id,
                    entry_id,
                    adjustment.patient_id,
                    adjustment.office_id,
                    adjustment.amount_cents,
                    reason,
                    i64::from(front_desk),
                    command_id.id(),
                ],
            )?;
            commands::audit_success_with_reason(
                db,
                request,
                POST_PATIENT_ADJUSTMENT,
                PATIENT_ADJUSTMENT_TABLE,
                &adjustment_id,
                Some(adjustment.patient_id),
                command_id.id(),
                Some(reason),
            )?;
            Ok(entry_id)
        },
    )
}

fn adjustment_lines<'a>(
    amount_cents: i64,
    magnitude: i64,
    office_id: &'a str,
    chart_id: &'a str,
    responsible_person_id: &'a str,
    discount_account: &'a str,
    receivable_account: &'a str,
) -> [NewLine<'a>; 2] {
    if amount_cents > 0 {
        [
            NewLine {
                chart_id: Some(chart_id),
                ..NewLine::debit(discount_account, office_id, magnitude)
            },
            NewLine {
                chart_id: Some(chart_id),
                responsible_person_id: Some(responsible_person_id),
                ..NewLine::credit(receivable_account, office_id, magnitude)
            },
        ]
    } else {
        [
            NewLine {
                chart_id: Some(chart_id),
                ..NewLine::credit(discount_account, office_id, magnitude)
            },
            NewLine {
                chart_id: Some(chart_id),
                responsible_person_id: Some(responsible_person_id),
                ..NewLine::debit(receivable_account, office_id, magnitude)
            },
        ]
    }
}

fn existing_patient_id(db: &Db, patient_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT id FROM patient WHERE id = ?1",
            [patient_id],
            |row| row.get(0),
        )
        .optional()
}

fn practice_adjustment_cap_cents(db: &Db) -> rusqlite::Result<i64> {
    db.conn().query_row(
        "SELECT front_desk_adjustment_cap_cents FROM practice LIMIT 1",
        [],
        |row| row.get(0),
    )
}

fn office_practice_id(db: &Db, office_id: &str) -> Result<String, AdjustmentError> {
    db.conn()
        .query_row(
            "SELECT practice_id FROM office WHERE id = ?1",
            [office_id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(AdjustmentError::UnknownOffice)
}

fn active_office_chart(
    db: &Db,
    patient_id: &str,
    practice_id: &str,
) -> Result<String, AdjustmentError> {
    db.conn()
        .query_row(
            "SELECT chart.id FROM chart \
             JOIN patient ON patient.id = chart.patient_id \
             WHERE patient.id = ?1 AND patient.practice_id = ?2 \
               AND patient.record_state = ?3 \
               AND chart.role = ?4 AND chart.record_state = ?3",
            params![
                patient_id,
                practice_id,
                ACTIVE_RECORD_STATE,
                OFFICE_CHART_ROLE
            ],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(AdjustmentError::UnknownPatient)
}

fn open_responsible_person(db: &Db, patient_id: &str) -> Result<String, AdjustmentError> {
    db.conn()
        .query_row(
            "SELECT person_id FROM responsible_party \
             WHERE patient_id = ?1 AND effective_to IS NULL",
            [patient_id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(AdjustmentError::NoOpenResponsibleParty)
}

fn account_id_for_role(
    db: &Db,
    practice_id: &str,
    role: &'static str,
) -> Result<String, AdjustmentError> {
    db.conn()
        .query_row(
            "SELECT id FROM account WHERE practice_id = ?1 AND role = ?2",
            params![practice_id, role],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(AdjustmentError::MissingAccount { role })
}
