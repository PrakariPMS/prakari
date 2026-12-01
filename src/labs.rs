use std::collections::BTreeSet;

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};

use crate::commands::{self, CommandError, CommandRequest, ReadTarget, Reader};
use crate::dates::{SqlDate, add_business_days, date_text};
use crate::db::Db;
use crate::ids::new_ulid;
use crate::local_time;
use crate::organization::SetupError;
use crate::permissions::{Access, Permission};

const LAB_DIRECTORY: &str = "lab_directory";
const SET_LAB: &str = "set_lab";
const SET_HOLIDAY: &str = "set_holiday";
const REMOVE_HOLIDAY: &str = "remove_holiday";
const LAB_TABLE: &str = "lab";
const HOLIDAY_TABLE: &str = "holiday";
const MIN_TURNAROUND_DAYS: i64 = 1;
const MAX_TURNAROUND_DAYS: i64 = 60;
const RECORD: Access = Access {
    permission: Permission::ChartRecord,
    office_id: None,
};
const CATALOG: Access = Access {
    permission: Permission::SetupCatalog,
    office_id: None,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lab {
    pub id: String,
    pub name: String,
    pub phone: Option<String>,
    pub turnaround_business_days: i64,
    pub due_on: NaiveDate,
}

pub fn lab_directory(db: &Db, reader: &Reader) -> Result<Vec<Lab>, CommandError> {
    if !commands::read_permitted(db, reader, CATALOG, ReadTarget::Query)? {
        commands::authorize_read(db, reader, LAB_DIRECTORY, RECORD, ReadTarget::Query)?;
    }
    let today = local_time::the_practice_today(db)?;
    let holidays = load_holidays(db)?;
    let mut statement = db
        .conn()
        .prepare("SELECT id, name, phone, turnaround_business_days FROM lab ORDER BY name, id")?;
    let labs = statement
        .query_map([], |row| {
            let turnaround_business_days: i64 = row.get(3)?;
            let days = u32::try_from(turnaround_business_days).unwrap_or(0);
            Ok(Lab {
                id: row.get(0)?,
                name: row.get(1)?,
                phone: row.get(2)?,
                turnaround_business_days,
                due_on: add_business_days(today, days, &holidays),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(labs)
}

pub fn set_lab(
    db: &Db,
    request: &CommandRequest,
    name: &str,
    phone: Option<&str>,
    turnaround_business_days: i64,
) -> Result<String, CommandError> {
    commands::run_refusable(
        db,
        SET_LAB,
        request,
        CATALOG,
        None,
        |db, command_id| -> Result<String, CommandError> {
            let trimmed_name = name.trim();
            if trimmed_name.is_empty() {
                return Err(SetupError::LabNeedsName.into());
            }
            if !(MIN_TURNAROUND_DAYS..=MAX_TURNAROUND_DAYS).contains(&turnaround_business_days) {
                return Err(SetupError::LabTurnaroundOutOfRange.into());
            }
            let trimmed_phone = phone.map(str::trim).filter(|value| !value.is_empty());
            let practice_id = local_time::the_practice_id(db)?;
            let existing: Option<String> = db
                .conn()
                .query_row(
                    "SELECT id FROM lab WHERE practice_id = ?1 AND name = ?2",
                    params![&practice_id, trimmed_name],
                    |row| row.get(0),
                )
                .optional()?;
            let id = match existing {
                Some(id) => {
                    db.conn().execute(
                        "UPDATE lab SET phone = ?1, turnaround_business_days = ?2 WHERE id = ?3",
                        params![trimmed_phone, turnaround_business_days, &id],
                    )?;
                    id
                }
                None => {
                    let id = new_ulid(db)?;
                    db.conn().execute(
                        "INSERT INTO lab (id, practice_id, name, phone, turnaround_business_days) \
                         VALUES (?1, ?2, ?3, ?4, ?5)",
                        params![
                            &id,
                            &practice_id,
                            trimmed_name,
                            trimmed_phone,
                            turnaround_business_days
                        ],
                    )?;
                    id
                }
            };
            commands::audit_success(db, request, SET_LAB, LAB_TABLE, &id, None, command_id)?;
            Ok(id)
        },
    )
}

pub fn set_holiday(
    db: &Db,
    request: &CommandRequest,
    on_date: NaiveDate,
    name: &str,
) -> Result<String, CommandError> {
    commands::run_refusable(
        db,
        SET_HOLIDAY,
        request,
        CATALOG,
        None,
        |db, command_id| -> Result<String, CommandError> {
            let trimmed_name = name.trim();
            if trimmed_name.is_empty() {
                return Err(SetupError::HolidayNeedsName.into());
            }
            let practice_id = local_time::the_practice_id(db)?;
            let on_text = date_text(on_date);
            db.conn().execute(
                "INSERT INTO holiday (practice_id, on_date, name) VALUES (?1, ?2, ?3) \
                 ON CONFLICT (practice_id, on_date) DO UPDATE SET name = excluded.name",
                params![&practice_id, &on_text, trimmed_name],
            )?;
            commands::audit_success(
                db,
                request,
                SET_HOLIDAY,
                HOLIDAY_TABLE,
                &on_text,
                None,
                command_id,
            )?;
            Ok(on_text)
        },
    )
}

pub fn remove_holiday(
    db: &Db,
    request: &CommandRequest,
    on_date: NaiveDate,
) -> Result<String, CommandError> {
    commands::run_refusable(
        db,
        REMOVE_HOLIDAY,
        request,
        CATALOG,
        None,
        |db, command_id| -> Result<String, CommandError> {
            let practice_id = local_time::the_practice_id(db)?;
            let on_text = date_text(on_date);
            let removed = db.conn().execute(
                "DELETE FROM holiday WHERE practice_id = ?1 AND on_date = ?2",
                params![&practice_id, &on_text],
            )?;
            if removed == 0 {
                return Err(SetupError::HolidayNotFound.into());
            }
            commands::audit_success(
                db,
                request,
                REMOVE_HOLIDAY,
                HOLIDAY_TABLE,
                &on_text,
                None,
                command_id,
            )?;
            Ok(on_text)
        },
    )
}

pub(crate) fn load_holidays(db: &Db) -> rusqlite::Result<BTreeSet<NaiveDate>> {
    let mut statement = db.conn().prepare("SELECT on_date FROM holiday")?;
    let rows = statement
        .query_map([], |row| Ok(row.get::<_, SqlDate>(0)?.0))?
        .collect::<rusqlite::Result<BTreeSet<_>>>()?;
    Ok(rows)
}
