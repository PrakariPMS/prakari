use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use chrono::{Duration, NaiveDateTime};
use rusqlite::{OptionalExtension, params};

use crate::commands::{self, CommandError, CommandRequest};
use crate::dates::{SqlDate, SqlInstant};
use crate::db::Db;
use crate::ids::new_ulid;
use crate::local_time;
use crate::permissions::{self, Access, Permission, SECURITY_ADMIN};
use crate::sessions::{self, SystemEndReason};
use crate::users::{self, User};

pub const MAX_FAILED_ATTEMPTS: i64 = 5;
pub const LOCKOUT_MINUTES: i64 = 15;
pub const MIN_PASSWORD_LENGTH: usize = 8;

const SET_PASSWORD: &str = "set_password";
const SIGN_IN: &str = "sign_in";
const CHANGE_PASSWORD: &str = "change_password";
const USER_TABLE: &str = "user";
const MANAGE_USERS: Access = Access {
    permission: Permission::UsersManage,
    office_id: None,
};

#[derive(Debug)]
pub enum CredentialError {
    Refused,
    Locked,
    EmptyLogin,
    LoginTaken,
    PasswordTooShort,
    PasswordWithoutLogin,
    UnknownUser,
    UserHasNoLogin,
    UnknownTemplate,
    Hashing(String),
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for CredentialError {
    fn from(failure: rusqlite::Error) -> Self {
        CredentialError::Database(failure)
    }
}

impl From<CredentialError> for CommandError {
    fn from(failure: CredentialError) -> Self {
        match failure {
            CredentialError::Database(failure) => CommandError::Database(failure),
            other => CommandError::Credential(other),
        }
    }
}

struct StoredCredential {
    hash: String,
    failed_attempts: i64,
    locked_until: Option<NaiveDateTime>,
}

struct Candidate {
    user: User,
    credential: Option<StoredCredential>,
}

pub(crate) fn normalized_login(login: &str) -> &str {
    login.trim()
}

pub fn verify_sign_in(db: &Db, login: &str, password: &str) -> Result<User, CredentialError> {
    db.in_transaction(|db| attempt(db, SIGN_IN, login, password))?
}

pub fn change_password(
    db: &Db,
    login: &str,
    old_password: &str,
    new_password: &str,
) -> Result<(), CredentialError> {
    require_long_enough(new_password)?;
    db.in_transaction(
        |db| -> Result<Result<(), CredentialError>, CredentialError> {
            match attempt(db, CHANGE_PASSWORD, login, old_password)? {
                Ok(user) => {
                    store_credential(db, &user.id, new_password)?;
                    sessions::end_user_sessions_in_tx(
                        db,
                        &user.id,
                        SystemEndReason::PasswordChanged,
                    )?;
                    Ok(Ok(()))
                }
                Err(refusal) => Ok(Err(refusal)),
            }
        },
    )?
}

pub fn set_password(
    db: &Db,
    request: &CommandRequest,
    user_id: &str,
    password: &str,
) -> Result<String, CommandError> {
    commands::run_refusable(
        db,
        SET_PASSWORD,
        request,
        MANAGE_USERS,
        None,
        |db, command_id| -> Result<String, CommandError> {
            require_user_with_login(db, user_id)?;
            if holds_protected_access(db, user_id)? {
                commands::require_permission(db, request.user_id, &SECURITY_ADMIN)?;
            }
            store_credential(db, user_id, password)?;
            sessions::end_user_sessions_in_tx(db, user_id, SystemEndReason::PasswordChanged)?;
            commands::audit_success(
                db,
                request,
                SET_PASSWORD,
                USER_TABLE,
                user_id,
                None,
                command_id,
            )?;
            Ok(user_id.to_string())
        },
    )
}

pub(crate) fn require_long_enough(password: &str) -> Result<(), CredentialError> {
    if password.chars().count() < MIN_PASSWORD_LENGTH {
        return Err(CredentialError::PasswordTooShort);
    }
    Ok(())
}

pub(crate) fn require_login_free(db: &Db, login: &str) -> Result<(), CredentialError> {
    let taken: bool = db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM user WHERE login = ?1)",
        [login],
        |row| row.get(0),
    )?;
    if taken {
        return Err(CredentialError::LoginTaken);
    }
    Ok(())
}

pub(crate) fn store_credential(
    db: &Db,
    user_id: &str,
    password: &str,
) -> Result<(), CredentialError> {
    require_long_enough(password)?;
    let hash = hash_password(password)?;
    db.conn().execute(
        "INSERT INTO user_credential (user_id, password_hash, changed_at) VALUES (?1, ?2, ?3) \
         ON CONFLICT (user_id) DO UPDATE SET password_hash = excluded.password_hash, \
         failed_attempts = 0, locked_until = NULL, changed_at = excluded.changed_at",
        params![user_id, hash, SqlInstant(db.now_utc())],
    )?;
    Ok(())
}

pub(crate) fn holds_protected_access(db: &Db, user_id: &str) -> rusqlite::Result<bool> {
    let holds_unassignable_role: bool = db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM user_role JOIN role ON role.id = user_role.role_id \
         WHERE user_role.user_id = ?1 AND role.assignable_by_manager = 0 \
           AND user_role.effective_from <= ?2 \
           AND (user_role.effective_to IS NULL OR ?2 < user_role.effective_to))",
        params![user_id, SqlDate(local_time::the_practice_today(db)?)],
        |row| row.get(0),
    )?;
    Ok(holds_unassignable_role || permissions::would_permit(db, user_id, &SECURITY_ADMIN)?)
}

fn require_user_with_login(db: &Db, user_id: &str) -> Result<(), CredentialError> {
    let login: Option<Option<String>> = db
        .conn()
        .query_row("SELECT login FROM user WHERE id = ?1", [user_id], |row| {
            row.get(0)
        })
        .optional()?;
    match login {
        None => Err(CredentialError::UnknownUser),
        Some(None) => Err(CredentialError::UserHasNoLogin),
        Some(Some(_)) => Ok(()),
    }
}

fn hash_password(password: &str) -> Result<String, CredentialError> {
    let hash: PasswordHash = Argon2::default()
        .hash_password(password.as_bytes())
        .map_err(|failure| CredentialError::Hashing(failure.to_string()))?;
    Ok(hash.to_string())
}

fn matches_hash(stored: &str, password: &str) -> bool {
    Argon2::default()
        .verify_password(password.as_bytes(), stored)
        .is_ok()
}

fn find_candidate(db: &Db, login: &str) -> rusqlite::Result<Option<Candidate>> {
    db.conn()
        .query_row(
            "SELECT user.id, user.name, credential.password_hash, \
             credential.failed_attempts, credential.locked_until \
             FROM user LEFT JOIN user_credential AS credential ON credential.user_id = user.id \
             WHERE user.login = ?1",
            [normalized_login(login)],
            |row| {
                let hash: Option<String> = row.get(2)?;
                let failed_attempts: Option<i64> = row.get(3)?;
                let locked_until: Option<SqlInstant> = row.get(4)?;
                Ok(Candidate {
                    user: User {
                        id: row.get(0)?,
                        name: row.get(1)?,
                    },
                    credential: hash.map(|hash| StoredCredential {
                        hash,
                        failed_attempts: failed_attempts.unwrap_or_default(),
                        locked_until: locked_until.map(|instant| instant.0),
                    }),
                })
            },
        )
        .optional()
}

fn attempt(
    db: &Db,
    action: &str,
    login: &str,
    password: &str,
) -> rusqlite::Result<Result<User, CredentialError>> {
    let Some(candidate) = find_candidate(db, login)? else {
        spend_hashing_time(password);
        return Ok(Err(CredentialError::Refused));
    };
    let Some(credential) = candidate.credential else {
        spend_hashing_time(password);
        let outcome = if users::is_deactivated(db, &candidate.user.id)? {
            Outcome::Denied
        } else {
            Outcome::Failed
        };
        audit_attempt(db, action, &candidate.user.id, outcome)?;
        return Ok(Err(CredentialError::Refused));
    };
    let now = db.now_utc();
    let mut failed_attempts = credential.failed_attempts;
    if let Some(locked_until) = credential.locked_until {
        if locked_until > now {
            audit_attempt(db, action, &candidate.user.id, Outcome::Failed)?;
            return Ok(Err(CredentialError::Locked));
        }
        failed_attempts = 0;
    }
    if users::is_deactivated(db, &candidate.user.id)? {
        spend_hashing_time(password);
        audit_attempt(db, action, &candidate.user.id, Outcome::Denied)?;
        return Ok(Err(CredentialError::Refused));
    }
    if matches_hash(&credential.hash, password) {
        record_progress(db, &candidate.user.id, 0, None)?;
        audit_attempt(db, action, &candidate.user.id, Outcome::Success)?;
        return Ok(Ok(candidate.user));
    }
    failed_attempts += 1;
    let locked_until =
        (failed_attempts >= MAX_FAILED_ATTEMPTS).then(|| now + Duration::minutes(LOCKOUT_MINUTES));
    record_progress(db, &candidate.user.id, failed_attempts, locked_until)?;
    audit_attempt(db, action, &candidate.user.id, Outcome::Failed)?;
    Ok(Err(CredentialError::Refused))
}

fn spend_hashing_time(password: &str) {
    let _ = hash_password(password);
}

fn record_progress(
    db: &Db,
    user_id: &str,
    failed_attempts: i64,
    locked_until: Option<NaiveDateTime>,
) -> rusqlite::Result<()> {
    db.conn().execute(
        "UPDATE user_credential SET failed_attempts = ?1, locked_until = ?2 WHERE user_id = ?3",
        params![failed_attempts, locked_until.map(SqlInstant), user_id],
    )?;
    Ok(())
}

#[derive(Debug, Clone, Copy)]
enum Outcome {
    Success,
    Failed,
    Denied,
}

impl Outcome {
    fn as_str(self) -> &'static str {
        match self {
            Outcome::Success => "success",
            Outcome::Failed => "failed",
            Outcome::Denied => "denied",
        }
    }
}

fn audit_attempt(db: &Db, action: &str, user_id: &str, outcome: Outcome) -> rusqlite::Result<()> {
    db.conn().execute(
        "INSERT INTO audit_event \
         (id, position, occurred_at, user_id, action, target_table, target_id, outcome) \
         VALUES (?6, (SELECT COALESCE(MAX(position), 0) + 1 FROM audit_event), ?1, ?2, ?3, ?4, ?2, ?5)",
        params![
            SqlInstant(db.now_utc()),
            user_id,
            action,
            USER_TABLE,
            outcome.as_str(),
            new_ulid(db)?,
        ],
    )?;
    Ok(())
}
