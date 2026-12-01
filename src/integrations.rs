use chrono::NaiveDateTime;
use rusqlite::{OptionalExtension, params};

use crate::breakglass::NotificationKind;
use crate::commands::{self, Command, CommandError, CommandRequest, ReadTarget, Reader};
use crate::dates::{SqlDate, SqlInstant};
use crate::db::{Db, SYSTEM_USER_ID};
use crate::ids::new_ulid;
use crate::lifecycle::closed_list;
use crate::local_time;
use crate::permissions::{Access, Permission};
pub use prakari_rules::integration_lifecycle::{
    IntegrationAction, IntegrationEvent, IntegrationRefusal, IntegrationStatus, SyncRecordAction,
    SyncRecordEvent, SyncRecordRefusal, SyncRecordStatus, allowed_actions,
    sync_record_allowed_actions, sync_record_transition, transition,
};

pub const RERUN_INTEGRATION_SYNC: &str = "rerun_integration_sync";
pub const PAUSE_INTEGRATION: &str = "pause_integration";
pub const RESUME_INTEGRATION: &str = "resume_integration";
const LIST_INTEGRATIONS: &str = "list_integrations";
const INTEGRATION_TABLE: &str = "integration";
const INTEGRATION_STATUS_COLUMN: &str = "integration status";
const SYNC_RECORD_STATUS_COLUMN: &str = "integration sync record status";
const INTEGRATION_KIND_COLUMN: &str = "integration kind";
const ACTIVE_DEACTIVATION_STATE: &str = "active";
const SETUP_OFFICE: Access = Access {
    permission: Permission::SetupOffice,
    office_id: None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntegrationKind {
    Imaging,
    Clearinghouse,
    Payments,
    Messaging,
    Analytics,
}

impl IntegrationKind {
    pub const ALL: [IntegrationKind; 5] = [
        Self::Imaging,
        Self::Clearinghouse,
        Self::Payments,
        Self::Messaging,
        Self::Analytics,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Imaging => "imaging",
            Self::Clearinghouse => "clearinghouse",
            Self::Payments => "payments",
            Self::Messaging => "messaging",
            Self::Analytics => "analytics",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == text)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntegrationAlert {
    pub id: i64,
    pub user_id: String,
    pub user_name: String,
    pub role_name: String,
    pub message: String,
    pub created_at: NaiveDateTime,
    pub read_at: Option<NaiveDateTime>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntegrationSyncRecord {
    pub id: String,
    pub integration_id: String,
    pub entity_type: String,
    pub entity_id: String,
    pub status: SyncRecordStatus,
    pub error_message: Option<String>,
    pub attempts: i64,
    pub last_attempt_at: Option<NaiveDateTime>,
    pub synced_at: Option<NaiveDateTime>,
    pub allowed_actions: Vec<SyncRecordAction>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntegrationSummary {
    pub id: String,
    pub name: String,
    pub kind: IntegrationKind,
    pub alert_role_name: String,
    pub status: IntegrationStatus,
    pub last_success_at: Option<NaiveDateTime>,
    pub last_failure_at: Option<NaiveDateTime>,
    pub last_error: Option<String>,
    pub allowed_actions: Vec<IntegrationAction>,
    pub unsynced_records: Vec<IntegrationSyncRecord>,
    pub active_alerts: Vec<IntegrationAlert>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RerunResult {
    pub integration_id: String,
    pub rerun_count: usize,
    pub status: IntegrationStatus,
    pub last_success_at: NaiveDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailureRecorded {
    pub integration_id: String,
    pub failed_record_ids: Vec<String>,
    pub notified_user_ids: Vec<String>,
}

#[derive(Debug)]
pub enum IntegrationError {
    BlankName,
    BlankAlertRole,
    BlankErrorMessage,
    UnknownIntegration,
    Lifecycle(IntegrationRefusal),
    RecordLifecycle(SyncRecordRefusal),
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for IntegrationError {
    fn from(failure: rusqlite::Error) -> Self {
        Self::Database(failure)
    }
}

impl From<IntegrationRefusal> for IntegrationError {
    fn from(failure: IntegrationRefusal) -> Self {
        Self::Lifecycle(failure)
    }
}

impl From<SyncRecordRefusal> for IntegrationError {
    fn from(failure: SyncRecordRefusal) -> Self {
        Self::RecordLifecycle(failure)
    }
}

impl From<IntegrationError> for CommandError {
    fn from(failure: IntegrationError) -> Self {
        match failure {
            IntegrationError::Database(failure) => CommandError::Database(failure),
            other => CommandError::Integration(other),
        }
    }
}

pub fn list_integrations(
    db: &Db,
    reader: &Reader,
) -> Result<Vec<IntegrationSummary>, CommandError> {
    commands::read(
        db,
        reader,
        LIST_INTEGRATIONS,
        SETUP_OFFICE,
        ReadTarget::Query,
        |db| {
            let practice_id = default_practice_id(db)?;
            list_all_integrations(db, &practice_id)
        },
    )
}

pub fn rerun_unsynced_records(
    db: &Db,
    request: &CommandRequest,
    integration_id: &str,
) -> Result<RerunResult, CommandError> {
    let mut rerun_count = 0usize;
    let id = commands::run_refusable(
        db,
        RERUN_INTEGRATION_SYNC,
        request,
        SETUP_OFFICE,
        None,
        |db, command_id| {
            rerun_count = rerun_in_tx(db, request, integration_id, command_id)?;
            Ok::<String, IntegrationError>(integration_id.to_string())
        },
    )?;
    let (status, last_success_at) = load_status_and_success(db, &id)?;
    Ok(RerunResult {
        integration_id: id,
        rerun_count,
        status,
        last_success_at: last_success_at.unwrap_or_else(|| db.now_utc()),
    })
}

pub fn pause_integration(
    db: &Db,
    request: &CommandRequest,
    integration_id: &str,
) -> Result<IntegrationStatus, CommandError> {
    let id = commands::run_refusable(
        db,
        PAUSE_INTEGRATION,
        request,
        SETUP_OFFICE,
        None,
        |db, command_id| {
            change_integration_state(
                db,
                request,
                integration_id,
                IntegrationEvent::Pause,
                PAUSE_INTEGRATION,
                command_id,
            )
        },
    )?;
    Ok(load_status_and_success(db, &id)?.0)
}

pub fn resume_integration(
    db: &Db,
    request: &CommandRequest,
    integration_id: &str,
) -> Result<IntegrationStatus, CommandError> {
    let id = commands::run_refusable(
        db,
        RESUME_INTEGRATION,
        request,
        SETUP_OFFICE,
        None,
        |db, command_id| {
            change_integration_state(
                db,
                request,
                integration_id,
                IntegrationEvent::Resume,
                RESUME_INTEGRATION,
                command_id,
            )
        },
    )?;
    Ok(load_status_and_success(db, &id)?.0)
}

pub fn register_integration(
    db: &Db,
    practice_id: &str,
    name: &str,
    kind: IntegrationKind,
    alert_role_name: &str,
    last_success_at: Option<NaiveDateTime>,
) -> Result<String, IntegrationError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(IntegrationError::BlankName);
    }
    let alert_role_name = alert_role_name.trim();
    if alert_role_name.is_empty() {
        return Err(IntegrationError::BlankAlertRole);
    }
    let id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO integration \
         (id, practice_id, name, kind, alert_role_name, status, last_success_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            id,
            practice_id,
            name,
            kind.as_str(),
            alert_role_name,
            IntegrationStatus::Healthy.as_str(),
            last_success_at.map(SqlInstant),
        ],
    )?;
    Ok(id)
}

pub fn record_sync_failure(
    db: &Db,
    integration_id: &str,
    error_message: &str,
    failed_entities: &[(&str, &str)],
) -> Result<FailureRecorded, IntegrationError> {
    let error_message = error_message.trim();
    if error_message.is_empty() {
        return Err(IntegrationError::BlankErrorMessage);
    }
    db.in_transaction(|db| {
        let stored = load_integration_row(db, integration_id)?
            .ok_or(IntegrationError::UnknownIntegration)?;
        let next = transition(stored.status, IntegrationEvent::SyncFailed)?;
        let now = db.now_utc();
        db.conn().execute(
            "UPDATE integration SET status = ?1, last_failure_at = ?2, last_error = ?3 \
             WHERE id = ?4",
            params![
                next.as_str(),
                SqlInstant(now),
                error_message,
                integration_id
            ],
        )?;
        let mut failed_record_ids = Vec::with_capacity(failed_entities.len());
        for (entity_type, entity_id) in failed_entities {
            let record_id = upsert_failed_record(
                db,
                integration_id,
                entity_type.trim(),
                entity_id.trim(),
                error_message,
                now,
            )?;
            failed_record_ids.push(record_id);
        }
        let alert_text = format!("{} sync failed: {error_message}", stored.name);
        let notified_user_ids = notify_role_holders(
            db,
            &stored.practice_id,
            integration_id,
            &stored.alert_role_name,
            &alert_text,
            now,
        )?;
        Ok(FailureRecorded {
            integration_id: integration_id.to_string(),
            failed_record_ids,
            notified_user_ids,
        })
    })
}

pub fn record_sync_success(
    db: &Db,
    integration_id: &str,
    synced_entities: &[(&str, &str)],
) -> Result<(), IntegrationError> {
    db.in_transaction(|db| {
        let stored = load_integration_row(db, integration_id)?
            .ok_or(IntegrationError::UnknownIntegration)?;
        let next = transition(stored.status, IntegrationEvent::SyncSucceeded)?;
        let now = db.now_utc();
        db.conn().execute(
            "UPDATE integration SET status = ?1, last_success_at = ?2, last_error = NULL \
             WHERE id = ?3",
            params![next.as_str(), SqlInstant(now), integration_id],
        )?;
        for (entity_type, entity_id) in synced_entities {
            upsert_synced_record(
                db,
                integration_id,
                entity_type.trim(),
                entity_id.trim(),
                now,
            )?;
        }
        mark_integration_notifications_read(db, integration_id, now)?;
        Ok(())
    })
}

pub(crate) fn mark_kind_sync_succeeded(
    db: &Db,
    practice_id: &str,
    kind: IntegrationKind,
    entity_type: &str,
    entity_id: &str,
) -> rusqlite::Result<()> {
    let row: Option<(String, IntegrationStatus)> = db
        .conn()
        .query_row(
            "SELECT id, status FROM integration WHERE practice_id = ?1 AND kind = ?2 \
             ORDER BY name LIMIT 1",
            params![practice_id, kind.as_str()],
            |row| {
                Ok((
                    row.get(0)?,
                    closed_list(row, 1, INTEGRATION_STATUS_COLUMN, IntegrationStatus::parse)?,
                ))
            },
        )
        .optional()?;
    let Some((integration_id, status)) = row else {
        return Ok(());
    };
    let Ok(next) = transition(status, IntegrationEvent::SyncSucceeded) else {
        return Ok(());
    };
    let now = db.now_utc();
    db.conn().execute(
        "UPDATE integration SET status = ?1, last_success_at = ?2, last_error = NULL \
         WHERE id = ?3",
        params![next.as_str(), SqlInstant(now), integration_id],
    )?;
    upsert_synced_record(db, &integration_id, entity_type, entity_id, now)?;
    mark_integration_notifications_read(db, &integration_id, now)?;
    Ok(())
}

pub(crate) fn list_all_integrations(
    db: &Db,
    practice_id: &str,
) -> Result<Vec<IntegrationSummary>, IntegrationError> {
    let mut statement = db.conn().prepare(
        "SELECT id, practice_id, name, kind, alert_role_name, status, last_success_at, \
                last_failure_at, last_error \
         FROM integration WHERE practice_id = ?1 ORDER BY name, id",
    )?;
    let rows = statement
        .query_map([practice_id], |row| {
            let kind = closed_list(row, 3, INTEGRATION_KIND_COLUMN, IntegrationKind::parse)?;
            let status = closed_list(row, 5, INTEGRATION_STATUS_COLUMN, IntegrationStatus::parse)?;
            Ok(StoredIntegration {
                id: row.get(0)?,
                practice_id: row.get(1)?,
                name: row.get(2)?,
                kind,
                alert_role_name: row.get(4)?,
                status,
                last_success_at: row.get::<_, Option<SqlInstant>>(6)?.map(|t| t.0),
                last_failure_at: row.get::<_, Option<SqlInstant>>(7)?.map(|t| t.0),
                last_error: row.get(8)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut summaries = Vec::with_capacity(rows.len());
    for row in rows {
        let unsynced_records = load_unsynced_records(db, &row.id)?;
        let active_alerts = load_active_alerts(db, &row.id, &row.alert_role_name)?;
        let actions = allowed_actions(row.status);
        summaries.push(IntegrationSummary {
            id: row.id,
            name: row.name,
            kind: row.kind,
            alert_role_name: row.alert_role_name,
            status: row.status,
            last_success_at: row.last_success_at,
            last_failure_at: row.last_failure_at,
            last_error: row.last_error,
            allowed_actions: actions,
            unsynced_records,
            active_alerts,
        });
    }
    Ok(summaries)
}

struct StoredIntegration {
    id: String,
    practice_id: String,
    name: String,
    kind: IntegrationKind,
    alert_role_name: String,
    status: IntegrationStatus,
    last_success_at: Option<NaiveDateTime>,
    last_failure_at: Option<NaiveDateTime>,
    last_error: Option<String>,
}

fn load_integration_row(
    db: &Db,
    integration_id: &str,
) -> rusqlite::Result<Option<StoredIntegration>> {
    db.conn()
        .query_row(
            "SELECT id, practice_id, name, kind, alert_role_name, status, last_success_at, \
                    last_failure_at, last_error \
             FROM integration WHERE id = ?1",
            [integration_id],
            |row| {
                let kind = closed_list(row, 3, INTEGRATION_KIND_COLUMN, IntegrationKind::parse)?;
                let status =
                    closed_list(row, 5, INTEGRATION_STATUS_COLUMN, IntegrationStatus::parse)?;
                Ok(StoredIntegration {
                    id: row.get(0)?,
                    practice_id: row.get(1)?,
                    name: row.get(2)?,
                    kind,
                    alert_role_name: row.get(4)?,
                    status,
                    last_success_at: row.get::<_, Option<SqlInstant>>(6)?.map(|t| t.0),
                    last_failure_at: row.get::<_, Option<SqlInstant>>(7)?.map(|t| t.0),
                    last_error: row.get(8)?,
                })
            },
        )
        .optional()
}

fn load_status_and_success(
    db: &Db,
    integration_id: &str,
) -> Result<(IntegrationStatus, Option<NaiveDateTime>), IntegrationError> {
    let row =
        load_integration_row(db, integration_id)?.ok_or(IntegrationError::UnknownIntegration)?;
    Ok((row.status, row.last_success_at))
}

fn rerun_in_tx(
    db: &Db,
    request: &CommandRequest,
    integration_id: &str,
    command_id: &Command,
) -> Result<usize, IntegrationError> {
    let stored =
        load_integration_row(db, integration_id)?.ok_or(IntegrationError::UnknownIntegration)?;
    let next = transition(stored.status, IntegrationEvent::SyncSucceeded)?;
    let now = db.now_utc();
    let unsynced = load_unsynced_records(db, integration_id)?;
    for record in &unsynced {
        let next_record = sync_record_transition(record.status, SyncRecordEvent::Rerun)?;
        db.conn().execute(
            "UPDATE integration_sync_record \
             SET status = ?1, error_message = NULL, attempts = attempts + 1, \
                 last_attempt_at = ?2, synced_at = ?2 \
             WHERE id = ?3",
            params![next_record.as_str(), SqlInstant(now), record.id],
        )?;
    }
    db.conn().execute(
        "UPDATE integration SET status = ?1, last_success_at = ?2, last_error = NULL \
         WHERE id = ?3",
        params![next.as_str(), SqlInstant(now), integration_id],
    )?;
    mark_integration_notifications_read(db, integration_id, now)?;
    commands::audit_success(
        db,
        request,
        RERUN_INTEGRATION_SYNC,
        INTEGRATION_TABLE,
        integration_id,
        None,
        command_id,
    )?;
    Ok(unsynced.len())
}

fn change_integration_state(
    db: &Db,
    request: &CommandRequest,
    integration_id: &str,
    event: IntegrationEvent,
    operation: &str,
    command_id: &Command,
) -> Result<String, IntegrationError> {
    let stored =
        load_integration_row(db, integration_id)?.ok_or(IntegrationError::UnknownIntegration)?;
    let next = transition(stored.status, event)?;
    db.conn().execute(
        "UPDATE integration SET status = ?1 WHERE id = ?2",
        params![next.as_str(), integration_id],
    )?;
    commands::audit_success(
        db,
        request,
        operation,
        INTEGRATION_TABLE,
        integration_id,
        None,
        command_id,
    )?;
    Ok(integration_id.to_string())
}

fn load_unsynced_records(
    db: &Db,
    integration_id: &str,
) -> rusqlite::Result<Vec<IntegrationSyncRecord>> {
    let mut statement = db.conn().prepare(
        "SELECT id, integration_id, entity_type, entity_id, status, error_message, attempts, \
                last_attempt_at, synced_at \
         FROM integration_sync_record \
         WHERE integration_id = ?1 AND status IN (?2, ?3) \
         ORDER BY COALESCE(last_attempt_at, ''), id",
    )?;
    statement
        .query_map(
            params![
                integration_id,
                SyncRecordStatus::Pending.as_str(),
                SyncRecordStatus::Failed.as_str(),
            ],
            |row| {
                let status =
                    closed_list(row, 4, SYNC_RECORD_STATUS_COLUMN, SyncRecordStatus::parse)?;
                Ok(IntegrationSyncRecord {
                    id: row.get(0)?,
                    integration_id: row.get(1)?,
                    entity_type: row.get(2)?,
                    entity_id: row.get(3)?,
                    status,
                    error_message: row.get(5)?,
                    attempts: row.get(6)?,
                    last_attempt_at: row.get::<_, Option<SqlInstant>>(7)?.map(|t| t.0),
                    synced_at: row.get::<_, Option<SqlInstant>>(8)?.map(|t| t.0),
                    allowed_actions: sync_record_allowed_actions(status),
                })
            },
        )?
        .collect()
}

fn load_active_alerts(
    db: &Db,
    integration_id: &str,
    role_name: &str,
) -> rusqlite::Result<Vec<IntegrationAlert>> {
    let mut statement = db.conn().prepare(
        "SELECT notification.id, notification.user_id, user.name, notification.message, \
                notification.created_at, notification.read_at \
         FROM notification \
         JOIN user ON user.id = notification.user_id \
         WHERE notification.kind = ?1 AND notification.integration_id = ?2 \
           AND notification.read_at IS NULL \
         ORDER BY notification.id",
    )?;
    statement
        .query_map(
            params![
                NotificationKind::IntegrationFailure.as_str(),
                integration_id,
            ],
            |row| {
                Ok(IntegrationAlert {
                    id: row.get(0)?,
                    user_id: row.get(1)?,
                    user_name: row.get(2)?,
                    role_name: role_name.to_string(),
                    message: row.get::<_, Option<String>>(3)?.unwrap_or_default(),
                    created_at: row.get::<_, SqlInstant>(4)?.0,
                    read_at: row.get::<_, Option<SqlInstant>>(5)?.map(|t| t.0),
                })
            },
        )?
        .collect()
}

fn upsert_failed_record(
    db: &Db,
    integration_id: &str,
    entity_type: &str,
    entity_id: &str,
    error_message: &str,
    now: NaiveDateTime,
) -> Result<String, IntegrationError> {
    let existing: Option<(String, SyncRecordStatus)> = db
        .conn()
        .query_row(
            "SELECT id, status FROM integration_sync_record \
             WHERE integration_id = ?1 AND entity_type = ?2 AND entity_id = ?3 \
               AND status IN (?4, ?5) \
             ORDER BY id LIMIT 1",
            params![
                integration_id,
                entity_type,
                entity_id,
                SyncRecordStatus::Pending.as_str(),
                SyncRecordStatus::Failed.as_str(),
            ],
            |row| {
                Ok((
                    row.get(0)?,
                    closed_list(row, 1, SYNC_RECORD_STATUS_COLUMN, SyncRecordStatus::parse)?,
                ))
            },
        )
        .optional()?;
    if let Some((record_id, status)) = existing {
        let next = sync_record_transition(status, SyncRecordEvent::SyncFailed)?;
        db.conn().execute(
            "UPDATE integration_sync_record \
             SET status = ?1, error_message = ?2, attempts = attempts + 1, \
                 last_attempt_at = ?3, synced_at = NULL \
             WHERE id = ?4",
            params![next.as_str(), error_message, SqlInstant(now), record_id],
        )?;
        return Ok(record_id);
    }
    let record_id = new_ulid(db)?;
    let next = sync_record_transition(SyncRecordStatus::Pending, SyncRecordEvent::SyncFailed)?;
    db.conn().execute(
        "INSERT INTO integration_sync_record \
         (id, integration_id, entity_type, entity_id, status, error_message, attempts, last_attempt_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1, ?7)",
        params![
            record_id,
            integration_id,
            entity_type,
            entity_id,
            next.as_str(),
            error_message,
            SqlInstant(now),
        ],
    )?;
    Ok(record_id)
}

fn upsert_synced_record(
    db: &Db,
    integration_id: &str,
    entity_type: &str,
    entity_id: &str,
    now: NaiveDateTime,
) -> rusqlite::Result<()> {
    let existing: Option<String> = db
        .conn()
        .query_row(
            "SELECT id FROM integration_sync_record \
             WHERE integration_id = ?1 AND entity_type = ?2 AND entity_id = ?3 \
               AND status IN (?4, ?5) \
             ORDER BY id LIMIT 1",
            params![
                integration_id,
                entity_type,
                entity_id,
                SyncRecordStatus::Pending.as_str(),
                SyncRecordStatus::Failed.as_str(),
            ],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(record_id) = existing {
        db.conn().execute(
            "UPDATE integration_sync_record \
             SET status = ?1, error_message = NULL, attempts = attempts + 1, \
                 last_attempt_at = ?2, synced_at = ?2 \
             WHERE id = ?3",
            params![
                SyncRecordStatus::Synced.as_str(),
                SqlInstant(now),
                record_id
            ],
        )?;
        return Ok(());
    }
    let record_id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO integration_sync_record \
         (id, integration_id, entity_type, entity_id, status, attempts, last_attempt_at, synced_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6, ?6)",
        params![
            record_id,
            integration_id,
            entity_type,
            entity_id,
            SyncRecordStatus::Synced.as_str(),
            SqlInstant(now),
        ],
    )?;
    Ok(())
}

fn notify_role_holders(
    db: &Db,
    practice_id: &str,
    integration_id: &str,
    role_name: &str,
    message: &str,
    now: NaiveDateTime,
) -> rusqlite::Result<Vec<String>> {
    let today = local_time::practice_today(db, practice_id).unwrap_or_else(|_| now.date());
    let mut statement = db.conn().prepare(
        "SELECT DISTINCT user.id \
         FROM user_role \
         JOIN role ON role.id = user_role.role_id \
         JOIN user ON user.id = user_role.user_id \
         WHERE role.name = ?1 COLLATE NOCASE \
           AND user.id <> ?2 \
           AND user.deactivation_state = ?3 \
           AND user_role.effective_from <= ?4 \
           AND (user_role.effective_to IS NULL OR user_role.effective_to > ?4) \
         ORDER BY user.id",
    )?;
    let recipients = statement
        .query_map(
            params![
                role_name,
                SYSTEM_USER_ID,
                ACTIVE_DEACTIVATION_STATE,
                SqlDate(today)
            ],
            |row| row.get::<_, String>(0),
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for user_id in &recipients {
        db.conn().execute(
            "INSERT INTO notification (user_id, kind, integration_id, message, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                user_id,
                NotificationKind::IntegrationFailure.as_str(),
                integration_id,
                message,
                SqlInstant(now),
            ],
        )?;
    }
    Ok(recipients)
}

fn mark_integration_notifications_read(
    db: &Db,
    integration_id: &str,
    now: NaiveDateTime,
) -> rusqlite::Result<()> {
    db.conn().execute(
        "UPDATE notification SET read_at = ?1 \
         WHERE kind = ?2 AND integration_id = ?3 AND read_at IS NULL",
        params![
            SqlInstant(now),
            NotificationKind::IntegrationFailure.as_str(),
            integration_id,
        ],
    )?;
    Ok(())
}

fn default_practice_id(db: &Db) -> rusqlite::Result<String> {
    db.conn()
        .query_row("SELECT id FROM practice ORDER BY id LIMIT 1", [], |row| {
            row.get(0)
        })
}
