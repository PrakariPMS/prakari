use chrono::NaiveDateTime;
use rusqlite::{OptionalExtension, params};

use crate::commands::{self, CommandError, CommandRequest, ReadTarget, Reader};
use crate::credentials;
use crate::dates::SqlInstant;
use crate::db::Db;
use crate::ids::new_ulid;
use crate::permissions::{Access, Permission, SECURITY_ADMIN};

const END_SESSION: &str = "end_session";
const LIST_ACTIVE_SESSIONS: &str = "list_active_sessions";
const USER_SESSION_TABLE: &str = "user_session";
const REVOKED_REASON: &str = "revoked";
const MANAGE_USERS: Access = Access {
    permission: Permission::UsersManage,
    office_id: None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemEndReason {
    SignedOut,
    Idle,
    Deactivated,
    PasswordChanged,
    ServerRestart,
}

impl SystemEndReason {
    pub fn as_str(self) -> &'static str {
        match self {
            SystemEndReason::SignedOut => "signed_out",
            SystemEndReason::Idle => "idle",
            SystemEndReason::Deactivated => "deactivated",
            SystemEndReason::PasswordChanged => "password_changed",
            SystemEndReason::ServerRestart => "server_restart",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionAction {
    End,
}

#[derive(Debug)]
pub enum SessionError {
    UnknownSession,
    AlreadyEnded,
    OwnSession,
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for SessionError {
    fn from(failure: rusqlite::Error) -> Self {
        SessionError::Database(failure)
    }
}

impl From<SessionError> for CommandError {
    fn from(failure: SessionError) -> Self {
        match failure {
            SessionError::Database(failure) => CommandError::Database(failure),
            other => CommandError::Session(other),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewSession<'a> {
    pub user_id: &'a str,
    pub address: &'a str,
    pub device: &'a str,
    pub outside_office: bool,
    pub second_factor: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveSession {
    pub id: String,
    pub user_id: String,
    pub user_name: String,
    pub started_at: NaiveDateTime,
    pub address: String,
    pub device: String,
    pub outside_office: bool,
    pub second_factor: bool,
    pub is_current: bool,
    pub allowed_actions: Vec<SessionAction>,
}

struct StoredSession {
    id: String,
    user_id: String,
    ended_at: Option<NaiveDateTime>,
}

pub fn open_session(db: &Db, session: &NewSession) -> rusqlite::Result<String> {
    let id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO user_session \
         (id, position, user_id, started_at, address, device, outside_office, second_factor) \
         VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM user_session), \
                 ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            id,
            session.user_id,
            SqlInstant(db.now_utc()),
            session.address,
            session.device,
            i64::from(session.outside_office),
            i64::from(session.second_factor),
        ],
    )?;
    Ok(id)
}

pub fn end_session_system(
    db: &Db,
    session_id: &str,
    reason: SystemEndReason,
) -> rusqlite::Result<()> {
    db.conn().execute(
        "UPDATE user_session SET ended_at = ?1, end_reason = ?2 \
         WHERE id = ?3 AND ended_at IS NULL",
        params![SqlInstant(db.now_utc()), reason.as_str(), session_id],
    )?;
    Ok(())
}

pub fn close_orphaned_sessions(db: &Db) -> rusqlite::Result<usize> {
    db.conn().execute(
        "UPDATE user_session SET ended_at = ?1, end_reason = ?2 WHERE ended_at IS NULL",
        params![
            SqlInstant(db.now_utc()),
            SystemEndReason::ServerRestart.as_str(),
        ],
    )
}

pub(crate) fn end_user_sessions_in_tx(
    db: &Db,
    user_id: &str,
    reason: SystemEndReason,
) -> rusqlite::Result<()> {
    db.conn().execute(
        "UPDATE user_session SET ended_at = ?1, end_reason = ?2 \
         WHERE user_id = ?3 AND ended_at IS NULL",
        params![SqlInstant(db.now_utc()), reason.as_str(), user_id],
    )?;
    Ok(())
}

pub fn list_active_sessions(
    db: &Db,
    reader: &Reader,
    current_session_id: Option<&str>,
) -> Result<Vec<ActiveSession>, CommandError> {
    commands::read(
        db,
        reader,
        LIST_ACTIVE_SESSIONS,
        MANAGE_USERS,
        ReadTarget::Query,
        |db| active_sessions(db, reader.user_id, current_session_id),
    )
}

pub fn end_session(
    db: &Db,
    request: &CommandRequest,
    session_id: &str,
    caller_session_id: Option<&str>,
) -> Result<String, CommandError> {
    commands::run_refusable(
        db,
        END_SESSION,
        request,
        MANAGE_USERS,
        None,
        |db, command_id| -> Result<String, CommandError> {
            let session = load_session(db, session_id)?.ok_or(SessionError::UnknownSession)?;
            require_can_end(db, request.user_id, caller_session_id, &session)?;
            db.conn().execute(
                "UPDATE user_session \
                 SET ended_at = ?1, ended_by = ?2, end_reason = ?3 \
                 WHERE id = ?4",
                params![
                    SqlInstant(db.now_utc()),
                    request.user_id,
                    REVOKED_REASON,
                    session_id,
                ],
            )?;
            commands::audit_success(
                db,
                request,
                END_SESSION,
                USER_SESSION_TABLE,
                session_id,
                None,
                command_id,
            )?;
            Ok(session_id.to_string())
        },
    )
}

fn active_sessions(
    db: &Db,
    reader_id: &str,
    current_session_id: Option<&str>,
) -> Result<Vec<ActiveSession>, CommandError> {
    let rows = load_open_rows(db)?;
    let mut listed = Vec::with_capacity(rows.len());
    for row in rows {
        let stored = StoredSession {
            id: row.id.clone(),
            user_id: row.user_id.clone(),
            ended_at: None,
        };
        let allowed_actions = offered_actions(db, reader_id, current_session_id, &stored)?;
        let is_current = current_session_id == Some(row.id.as_str());
        listed.push(ActiveSession {
            id: row.id,
            user_id: row.user_id,
            user_name: row.user_name,
            started_at: row.started_at,
            address: row.address,
            device: row.device,
            outside_office: row.outside_office,
            second_factor: row.second_factor,
            is_current,
            allowed_actions,
        });
    }
    Ok(listed)
}

struct OpenRow {
    id: String,
    user_id: String,
    user_name: String,
    started_at: NaiveDateTime,
    address: String,
    device: String,
    outside_office: bool,
    second_factor: bool,
}

fn load_open_rows(db: &Db) -> rusqlite::Result<Vec<OpenRow>> {
    let mut statement = db.conn().prepare(
        "SELECT user_session.id, user_session.user_id, user.name, user_session.started_at, \
                user_session.address, user_session.device, \
                user_session.outside_office, user_session.second_factor \
         FROM user_session \
         JOIN user ON user.id = user_session.user_id \
         WHERE user_session.ended_at IS NULL \
         ORDER BY user_session.position DESC",
    )?;
    let queried = statement.query_map([], |row| {
        let started_at: SqlInstant = row.get(3)?;
        let outside_office: i64 = row.get(6)?;
        let second_factor: i64 = row.get(7)?;
        Ok(OpenRow {
            id: row.get(0)?,
            user_id: row.get(1)?,
            user_name: row.get(2)?,
            started_at: started_at.0,
            address: row.get(4)?,
            device: row.get(5)?,
            outside_office: outside_office != 0,
            second_factor: second_factor != 0,
        })
    })?;
    queried.collect()
}

fn load_session(db: &Db, session_id: &str) -> rusqlite::Result<Option<StoredSession>> {
    db.conn()
        .query_row(
            "SELECT id, user_id, ended_at FROM user_session WHERE id = ?1",
            [session_id],
            |row| {
                let ended_at: Option<SqlInstant> = row.get(2)?;
                Ok(StoredSession {
                    id: row.get(0)?,
                    user_id: row.get(1)?,
                    ended_at: ended_at.map(|instant| instant.0),
                })
            },
        )
        .optional()
}

fn require_can_end(
    db: &Db,
    actor_id: &str,
    caller_session_id: Option<&str>,
    session: &StoredSession,
) -> Result<(), CommandError> {
    if credentials::holds_protected_access(db, &session.user_id)? {
        commands::require_permission(db, actor_id, &SECURITY_ADMIN)?;
    }
    if caller_session_id == Some(session.id.as_str()) {
        return Err(SessionError::OwnSession.into());
    }
    if session.ended_at.is_some() {
        return Err(SessionError::AlreadyEnded.into());
    }
    Ok(())
}

fn offered_actions(
    db: &Db,
    reader_id: &str,
    caller_session_id: Option<&str>,
    session: &StoredSession,
) -> Result<Vec<SessionAction>, CommandError> {
    match require_can_end(db, reader_id, caller_session_id, session) {
        Ok(()) => Ok(vec![SessionAction::End]),
        Err(
            CommandError::Forbidden {
                permission: Permission::SecurityAdmin,
            }
            | CommandError::Session(SessionError::OwnSession | SessionError::AlreadyEnded),
        ) => Ok(Vec::new()),
        Err(failure) => Err(failure),
    }
}
