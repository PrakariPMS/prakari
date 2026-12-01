use chrono::{DateTime, Duration, NaiveDateTime, Timelike};
use rusqlite::{OptionalExtension, params};

use crate::commands::{self, Command, CommandError, CommandRequest, ReadTarget, Reader};
use crate::dates::SqlInstant;
use crate::db::Db;
use crate::ids::new_ulid;
use crate::permissions::{Access, Permission};

pub const OFFLINE_SKEW_LIMIT_MS: i64 = 120_000;
pub const OFFLINE_SKEW_FLAG_THRESHOLD_MS: i64 = 5_000;
pub const RECORD_HEARTBEAT: &str = "record_heartbeat";
const OFFICE_CLOCK_STATUS: &str = "office_clock_status";
const LIST_OFFICE_HEARTBEATS: &str = "list_office_heartbeats";
const REPLAY_OFFLINE_COMMAND_INSTANTS: &str = "replay_offline_command_instants";
const OFFICE_HEARTBEAT_TABLE: &str = "office_heartbeat";
const OFFICE_TABLE: &str = "office";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeartbeatInput<'a> {
    pub office_pc_id: &'a str,
    pub office_id: &'a str,
    pub office_clock_utc: &'a str,
    pub limit_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeartbeatStatus {
    pub id: String,
    pub office_pc_id: String,
    pub office_id: String,
    pub office_clock_utc: NaiveDateTime,
    pub server_clock_utc: NaiveDateTime,
    pub skew_ms: i64,
    pub limit_ms: i64,
    pub exceeds_limit: bool,
    pub offline_writes_blocked: bool,
    pub tray_warning: Option<String>,
    pub recorded_at: NaiveDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfficeClockStatus {
    pub office_id: String,
    pub office_pc_id: String,
    pub skew_ms: Option<i64>,
    pub limit_ms: i64,
    pub offline_writes_blocked: bool,
    pub tray_warning: Option<String>,
    pub last_heartbeat_at: Option<NaiveDateTime>,
    pub office_clock_utc: Option<NaiveDateTime>,
    pub server_clock_utc: Option<NaiveDateTime>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfflineCommandInstant {
    pub command_id: String,
    pub operation: String,
    pub raw_received_at: NaiveDateTime,
    pub skew_ms: i64,
    pub corrected_received_at: NaiveDateTime,
    pub flagged: bool,
}

#[derive(Debug)]
pub enum OfflineClockError {
    BlankOfficePcId,
    UnknownOffice,
    InvalidOfficeClock,
    InvalidLimit,
    InvalidThreshold,
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for OfflineClockError {
    fn from(failure: rusqlite::Error) -> Self {
        Self::Database(failure)
    }
}

impl From<OfflineClockError> for CommandError {
    fn from(failure: OfflineClockError) -> Self {
        match failure {
            OfflineClockError::Database(failure) => CommandError::Database(failure),
            other => CommandError::OfflineClock(other),
        }
    }
}

pub(crate) fn exceeds_limit(skew_ms: i64, limit_ms: i64) -> bool {
    limit_ms <= 0 || skew_ms.unsigned_abs() > limit_ms.unsigned_abs()
}

pub fn skew_refusal_sentence(office_pc_id: &str, skew_ms: i64, limit_ms: i64) -> String {
    let direction = if skew_ms >= 0 { "ahead of" } else { "behind" };
    let measured = format_duration_ms(skew_ms.unsigned_abs());
    let limit = format_limit_label(limit_ms);
    format!(
        "Offline writes are refused on {office_pc_id}: this computer's clock is {measured} {direction} the hosted server, exceeding the {limit} limit. Sync this computer's clock before writing offline."
    )
}

fn tray_warning_sentence(office_pc_id: &str, skew_ms: i64, limit_ms: i64) -> Option<String> {
    if !exceeds_limit(skew_ms, limit_ms) {
        return None;
    }
    let direction = if skew_ms >= 0 { "ahead of" } else { "behind" };
    let measured = format_duration_ms(skew_ms.unsigned_abs());
    let limit = format_limit_label(limit_ms);
    Some(format!(
        "Offline writes are blocked on {office_pc_id}: this computer's clock is {measured} {direction} the hosted server, exceeding the {limit} limit. Sync this computer's clock before working offline."
    ))
}

fn format_duration_ms(ms: u64) -> String {
    let total_seconds = ms.div_ceil(1_000);
    let minutes = total_seconds / 60;
    let seconds = total_seconds % 60;
    match (minutes, seconds) {
        (0, secs) => format_unit(secs, "second", "seconds"),
        (mins, 0) => format_unit(mins, "minute", "minutes"),
        (mins, secs) => format!(
            "{} {}",
            format_unit(mins, "minute", "minutes"),
            format_unit(secs, "second", "seconds")
        ),
    }
}

fn format_limit_label(limit_ms: i64) -> String {
    let total_seconds = limit_ms.max(0).unsigned_abs().div_ceil(1_000);
    if total_seconds > 0 && total_seconds.is_multiple_of(60) {
        format!("{}-minute", total_seconds / 60)
    } else {
        format!("{total_seconds}-second")
    }
}

fn format_unit(value: u64, singular: &str, plural: &str) -> String {
    if value == 1 {
        format!("1 {singular}")
    } else {
        format!("{value} {plural}")
    }
}

fn truncate_millis(instant: NaiveDateTime) -> NaiveDateTime {
    let nanos = (instant.and_utc().timestamp_subsec_nanos() / 1_000_000) * 1_000_000;
    instant.with_nanosecond(nanos).unwrap_or(instant)
}

fn parse_utc_instant(raw: &str) -> Result<NaiveDateTime, OfflineClockError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(OfflineClockError::InvalidOfficeClock);
    }
    let parsed =
        DateTime::parse_from_rfc3339(trimmed).map_err(|_| OfflineClockError::InvalidOfficeClock)?;
    if parsed.offset().local_minus_utc() != 0 {
        return Err(OfflineClockError::InvalidOfficeClock);
    }
    Ok(truncate_millis(parsed.naive_utc()))
}

fn require_office_exists(db: &Db, office_id: &str) -> Result<(), OfflineClockError> {
    let known: bool = db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM office WHERE id = ?1)",
        [office_id],
        |row| row.get(0),
    )?;
    if !known {
        return Err(OfflineClockError::UnknownOffice);
    }
    Ok(())
}

fn require_office_pc_id(raw: &str) -> Result<&str, OfflineClockError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(OfflineClockError::BlankOfficePcId);
    }
    Ok(trimmed)
}

pub fn record_heartbeat(
    db: &Db,
    request: &CommandRequest,
    input: &HeartbeatInput,
) -> Result<HeartbeatStatus, CommandError> {
    let access = Access {
        permission: Permission::SecurityAdmin,
        office_id: Some(input.office_id),
    };
    let heartbeat_id = commands::run_refusable(
        db,
        RECORD_HEARTBEAT,
        request,
        access,
        None,
        |db, command| record_heartbeat_in_tx(db, request, input, command),
    )?;
    load_heartbeat_by_id(db, &heartbeat_id)
}

fn record_heartbeat_in_tx(
    db: &Db,
    request: &CommandRequest,
    input: &HeartbeatInput,
    command: &Command,
) -> Result<String, OfflineClockError> {
    let office_pc_id = require_office_pc_id(input.office_pc_id)?;
    let limit_ms = input.limit_ms.unwrap_or(OFFLINE_SKEW_LIMIT_MS);
    if limit_ms <= 0 {
        return Err(OfflineClockError::InvalidLimit);
    }
    let office_clock_utc = parse_utc_instant(input.office_clock_utc)?;
    require_office_exists(db, input.office_id)?;
    let server_clock_utc = truncate_millis(db.now_utc());
    let skew_ms = (office_clock_utc - server_clock_utc).num_milliseconds();
    let blocked = exceeds_limit(skew_ms, limit_ms);
    let id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO office_heartbeat \
         (id, position, office_pc_id, office_id, office_clock_utc, server_clock_utc, skew_ms, limit_ms, exceeds_limit, recorded_at, command_id) \
         VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM office_heartbeat), ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            id,
            office_pc_id,
            input.office_id,
            SqlInstant(office_clock_utc),
            SqlInstant(server_clock_utc),
            skew_ms,
            limit_ms,
            i64::from(blocked),
            SqlInstant(server_clock_utc),
            command.id(),
        ],
    )?;
    commands::audit_success(
        db,
        request,
        RECORD_HEARTBEAT,
        OFFICE_HEARTBEAT_TABLE,
        &id,
        None,
        command.id(),
    )?;
    Ok(id)
}

pub fn office_clock_status(
    db: &Db,
    reader: &Reader,
    office_id: &str,
    office_pc_id: &str,
) -> Result<OfficeClockStatus, CommandError> {
    let access = Access {
        permission: Permission::SecurityAdmin,
        office_id: Some(office_id),
    };
    commands::read(
        db,
        reader,
        OFFICE_CLOCK_STATUS,
        access,
        ReadTarget::Scope {
            table: OFFICE_TABLE,
            id: office_id,
        },
        |db| load_clock_status(db, office_id, office_pc_id),
    )
}

pub fn list_office_heartbeats(
    db: &Db,
    reader: &Reader,
    office_id: &str,
    office_pc_id: Option<&str>,
) -> Result<Vec<HeartbeatStatus>, CommandError> {
    let access = Access {
        permission: Permission::SecurityAdmin,
        office_id: Some(office_id),
    };
    commands::read(
        db,
        reader,
        LIST_OFFICE_HEARTBEATS,
        access,
        ReadTarget::Scope {
            table: OFFICE_TABLE,
            id: office_id,
        },
        |db| load_office_heartbeats(db, office_id, office_pc_id),
    )
}

pub fn replay_offline_command_instants(
    db: &Db,
    reader: &Reader,
    flag_threshold_ms: Option<i64>,
) -> Result<Vec<OfflineCommandInstant>, CommandError> {
    let access = Access {
        permission: Permission::SecurityAdmin,
        office_id: None,
    };
    commands::read(
        db,
        reader,
        REPLAY_OFFLINE_COMMAND_INSTANTS,
        access,
        ReadTarget::Query,
        |db| load_offline_command_instants(db, flag_threshold_ms),
    )
}

fn heartbeat_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<HeartbeatStatus> {
    let office_pc_id: String = row.get(1)?;
    let skew_ms: i64 = row.get(5)?;
    let limit_ms: i64 = row.get(6)?;
    let exceeded = row.get::<_, i64>(7)? != 0;
    let tray_warning = if exceeded {
        tray_warning_sentence(&office_pc_id, skew_ms, limit_ms)
    } else {
        None
    };
    Ok(HeartbeatStatus {
        id: row.get(0)?,
        office_pc_id,
        office_id: row.get(2)?,
        office_clock_utc: row.get::<_, SqlInstant>(3)?.0,
        server_clock_utc: row.get::<_, SqlInstant>(4)?.0,
        skew_ms,
        limit_ms,
        exceeds_limit: exceeded,
        offline_writes_blocked: exceeded,
        tray_warning,
        recorded_at: row.get::<_, SqlInstant>(8)?.0,
    })
}

fn load_heartbeat_by_id(db: &Db, id: &str) -> Result<HeartbeatStatus, CommandError> {
    let status = db.conn().query_row(
        "SELECT id, office_pc_id, office_id, office_clock_utc, server_clock_utc, skew_ms, limit_ms, exceeds_limit, recorded_at \
         FROM office_heartbeat WHERE id = ?1",
        [id],
        heartbeat_from_row,
    )?;
    Ok(status)
}

fn load_clock_status(
    db: &Db,
    office_id: &str,
    office_pc_id: &str,
) -> Result<OfficeClockStatus, OfflineClockError> {
    let office_pc_id = require_office_pc_id(office_pc_id)?;
    require_office_exists(db, office_id)?;
    let latest = db
        .conn()
        .query_row(
            "SELECT id, office_pc_id, office_id, office_clock_utc, server_clock_utc, skew_ms, limit_ms, exceeds_limit, recorded_at \
             FROM office_heartbeat \
             WHERE office_id = ?1 AND office_pc_id = ?2 \
             ORDER BY recorded_at DESC, position DESC LIMIT 1",
            params![office_id, office_pc_id],
            heartbeat_from_row,
        )
        .optional()?;
    match latest {
        Some(row) => Ok(OfficeClockStatus {
            office_id: row.office_id,
            office_pc_id: row.office_pc_id,
            skew_ms: Some(row.skew_ms),
            limit_ms: row.limit_ms,
            offline_writes_blocked: row.offline_writes_blocked,
            tray_warning: row.tray_warning,
            last_heartbeat_at: Some(row.recorded_at),
            office_clock_utc: Some(row.office_clock_utc),
            server_clock_utc: Some(row.server_clock_utc),
        }),
        None => Ok(OfficeClockStatus {
            office_id: office_id.to_string(),
            office_pc_id: office_pc_id.to_string(),
            skew_ms: None,
            limit_ms: OFFLINE_SKEW_LIMIT_MS,
            offline_writes_blocked: false,
            tray_warning: None,
            last_heartbeat_at: None,
            office_clock_utc: None,
            server_clock_utc: None,
        }),
    }
}

fn load_office_heartbeats(
    db: &Db,
    office_id: &str,
    office_pc_id: Option<&str>,
) -> Result<Vec<HeartbeatStatus>, OfflineClockError> {
    require_office_exists(db, office_id)?;
    match office_pc_id {
        Some(raw) => {
            let pc_id = require_office_pc_id(raw)?;
            let mut statement = db.conn().prepare(
                "SELECT id, office_pc_id, office_id, office_clock_utc, server_clock_utc, skew_ms, limit_ms, exceeds_limit, recorded_at \
                 FROM office_heartbeat \
                 WHERE office_id = ?1 AND office_pc_id = ?2 \
                 ORDER BY recorded_at DESC, position DESC",
            )?;
            let rows = statement
                .query_map(params![office_id, pc_id], heartbeat_from_row)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        }
        None => {
            let mut statement = db.conn().prepare(
                "SELECT id, office_pc_id, office_id, office_clock_utc, server_clock_utc, skew_ms, limit_ms, exceeds_limit, recorded_at \
                 FROM office_heartbeat \
                 WHERE office_id = ?1 \
                 ORDER BY recorded_at DESC, position DESC",
            )?;
            let rows = statement
                .query_map([office_id], heartbeat_from_row)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        }
    }
}

fn load_offline_command_instants(
    db: &Db,
    flag_threshold_ms: Option<i64>,
) -> Result<Vec<OfflineCommandInstant>, OfflineClockError> {
    let threshold = flag_threshold_ms.unwrap_or(OFFLINE_SKEW_FLAG_THRESHOLD_MS);
    if threshold < 0 {
        return Err(OfflineClockError::InvalidThreshold);
    }
    let threshold_abs = threshold.unsigned_abs();
    let mut statement = db.conn().prepare(
        "SELECT id, operation, received_at, offline_clock_skew_ms \
         FROM command \
         WHERE offline_clock_skew_ms IS NOT NULL \
         ORDER BY received_at ASC, id ASC",
    )?;
    let rows = statement
        .query_map([], |row| {
            let command_id: String = row.get(0)?;
            let operation: String = row.get(1)?;
            let raw_received_at = row.get::<_, SqlInstant>(2)?.0;
            let skew_ms: i64 = row.get(3)?;
            let corrected_received_at = raw_received_at - Duration::milliseconds(skew_ms);
            let flagged = skew_ms.unsigned_abs() >= threshold_abs;
            Ok(OfflineCommandInstant {
                command_id,
                operation,
                raw_received_at,
                skew_ms,
                corrected_received_at,
                flagged,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}
