use rusqlite::OptionalExtension;

use crate::commands::{self, CommandError, ReadTarget, Reader};
use crate::credentials::normalized_login;
use crate::dates::SqlDate;
use crate::db::{Db, SYSTEM_USER_ID};
use crate::deactivation::{DEACTIVATION_STATE, DeactivationState};
use crate::lifecycle::closed_list;
use crate::local_time;
use crate::permissions::{Access, OWNER_TEMPLATE, Permission};

const LIST_STAFF: &str = "list_staff";
const ACTIVE_STATE: &str = "active";
const VIEW_PATIENTS: Access = Access {
    permission: Permission::PatientView,
    office_id: None,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub id: String,
    pub name: String,
}

#[derive(Debug)]
pub enum SignInError {
    UnknownUser,
    SystemUser,
    Deactivated,
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for SignInError {
    fn from(failure: rusqlite::Error) -> Self {
        SignInError::Database(failure)
    }
}

pub fn sign_in(db: &Db, user_id: &str) -> Result<User, SignInError> {
    if user_id == SYSTEM_USER_ID {
        return Err(SignInError::SystemUser);
    }
    let mut statement = db
        .conn()
        .prepare_cached("SELECT id, name, deactivation_state FROM user WHERE id = ?1")?;
    let (user, state) = statement
        .query_row([user_id], |row| {
            let state = closed_list(row, 2, DEACTIVATION_STATE, DeactivationState::parse)?;
            Ok((
                User {
                    id: row.get(0)?,
                    name: row.get(1)?,
                },
                state,
            ))
        })
        .optional()?
        .ok_or(SignInError::UnknownUser)?;
    if state == DeactivationState::Deactivated {
        return Err(SignInError::Deactivated);
    }
    Ok(user)
}

pub fn list_staff(db: &Db, reader: &Reader) -> Result<Vec<User>, CommandError> {
    commands::authorize_read(db, reader, LIST_STAFF, VIEW_PATIENTS, ReadTarget::Query)?;
    let mut statement = db.conn().prepare(
        "SELECT id, name FROM user WHERE id <> ?1 AND deactivation_state = ?2 ORDER BY name, id",
    )?;
    let staff = statement
        .query_map(rusqlite::params![SYSTEM_USER_ID, ACTIVE_STATE], |row| {
            Ok(User {
                id: row.get(0)?,
                name: row.get(1)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(staff)
}

pub(crate) fn is_deactivated(db: &Db, user_id: &str) -> rusqlite::Result<bool> {
    let mut statement = db
        .conn()
        .prepare_cached("SELECT deactivation_state FROM user WHERE id = ?1")?;
    Ok(statement
        .query_row([user_id], |row| {
            closed_list(row, 0, DEACTIVATION_STATE, DeactivationState::parse)
        })
        .optional()?
        == Some(DeactivationState::Deactivated))
}

pub fn user_id_for_login(db: &Db, login: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT id FROM user WHERE login = ?1",
            [normalized_login(login)],
            |row| row.get(0),
        )
        .optional()
}

pub fn login_for_user_id(db: &Db, user_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row("SELECT login FROM user WHERE id = ?1", [user_id], |row| {
            row.get(0)
        })
        .optional()
        .map(Option::flatten)
}

pub fn owner_user_id(db: &Db) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT user_role.user_id FROM user_role \
             JOIN role ON role.id = user_role.role_id \
             JOIN user ON user.id = user_role.user_id \
             WHERE role.template_key = ?1 AND user_role.office_id IS NULL \
             AND user_role.effective_from <= ?2 \
             AND (user_role.effective_to IS NULL OR user_role.effective_to > ?2) \
             AND user.deactivation_state = ?3 \
             ORDER BY user_role.user_id LIMIT 1",
            rusqlite::params![
                OWNER_TEMPLATE,
                SqlDate(local_time::the_practice_today(db)?),
                DeactivationState::Active.as_str(),
            ],
            |row| row.get(0),
        )
        .optional()
}
