use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use chrono::NaiveDateTime;
use prakari_rules::delivery_lifecycle::DeliveryState;
use prakari_rules::integration_lifecycle::SyncRecordStatus;
use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use crate::commands::{self, CommandError, ReadOutcome, ReadTarget, Reader};
use crate::dates::SqlInstant;
use crate::db::Db;
use crate::permissions::{Access, Permission};

const SUPPORT_DIAGNOSTICS_SNAPSHOT: &str = "support_diagnostics_snapshot";
const SETUP_OFFICE: Access = Access {
    permission: Permission::SetupOffice,
    office_id: None,
};
const AUDIT_OUTCOME_SUCCESS: &str = "success";

#[derive(Debug, Clone, Copy, Default)]
pub struct DiagnosticsOptions<'a> {
    pub uptime_seconds: u64,
    pub database_path: Option<&'a Path>,
    pub document_share_path: Option<&'a Path>,
    pub hosted_replication_configured: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BackupDiagnostics {
    pub last_verified_backup_at: Option<String>,
    pub hosted_replication_configured: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OfflineClockDiagnostic {
    pub office_id: String,
    pub office_pc_id: String,
    pub skew_ms: i64,
    pub limit_ms: i64,
    pub exceeds_limit: bool,
    pub recorded_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IntegrationDiagnostic {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub status: String,
    pub last_success_at: Option<String>,
    pub last_failure_at: Option<String>,
    pub unsynced_pending_count: i64,
    pub unsynced_failed_count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OutboundMessagingDiagnostic {
    pub paused: bool,
    pub dedup_window_minutes: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OutboxDiagnostic {
    pub pending_count: i64,
    pub failed_count: i64,
    pub unknown_count: i64,
    pub sent_count: i64,
    pub oldest_stuck_age_seconds: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DocumentShareDiagnostic {
    pub configured: bool,
    pub readable: bool,
    pub writable: bool,
    pub total_documents_count: i64,
    pub error_code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SupportDiagnosticsSnapshot {
    pub schema_kind: String,
    pub generated_at: String,
    pub server_version: String,
    pub schema_version: i64,
    pub practice_timezone: String,
    pub os: String,
    pub arch: String,
    pub uptime_seconds: u64,
    pub database_size_bytes: Option<u64>,
    pub journal_mode: String,
    pub integrity_check: String,
    pub backup_health: BackupDiagnostics,
    pub offline_clock: Vec<OfflineClockDiagnostic>,
    pub integrations: Vec<IntegrationDiagnostic>,
    pub outbound_messaging: OutboundMessagingDiagnostic,
    pub outbox: OutboxDiagnostic,
    pub document_share: DocumentShareDiagnostic,
}

impl SupportDiagnosticsSnapshot {
    pub fn render_markdown(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "# Prakari Support Diagnostics Snapshot (Zero-PHI)");
        let _ = writeln!(out);
        let _ = writeln!(out, "## Runtime & Database");
        let _ = writeln!(out, "- Generated at (UTC): `{}`", self.generated_at);
        let _ = writeln!(out, "- Server version: `{}`", self.server_version);
        let _ = writeln!(out, "- Schema version: `{}`", self.schema_version);
        let _ = writeln!(out, "- Practice timezone: `{}`", self.practice_timezone);
        let _ = writeln!(out, "- Platform: `{}/{}`", self.os, self.arch);
        let _ = writeln!(out, "- Uptime (seconds): `{}`", self.uptime_seconds);
        let _ = writeln!(out, "- Journal mode: `{}`", self.journal_mode);
        let _ = writeln!(out, "- Quick check: `{}`", self.integrity_check);
        if let Some(bytes) = self.database_size_bytes {
            let _ = writeln!(out, "- Database size (bytes): `{bytes}`");
        }
        let _ = writeln!(out);
        let _ = writeln!(out, "## Backup & Replication");
        let _ = writeln!(
            out,
            "- Hosted replication configured: `{}`",
            self.backup_health.hosted_replication_configured
        );
        let _ = writeln!(
            out,
            "- Last verified backup (UTC): `{}`",
            self.backup_health
                .last_verified_backup_at
                .as_deref()
                .unwrap_or("none")
        );
        let _ = writeln!(out);
        let _ = writeln!(out, "## Offline Clock Skew");
        if self.offline_clock.is_empty() {
            let _ = writeln!(out, "- No office heartbeats recorded.");
        } else {
            for clock in &self.offline_clock {
                let _ = writeln!(
                    out,
                    "- PC `{}` (office `{}`): skew `{} ms` (limit `{} ms`, blocked=`{}`) at `{}`",
                    clock.office_pc_id,
                    clock.office_id,
                    clock.skew_ms,
                    clock.limit_ms,
                    clock.exceeds_limit,
                    clock.recorded_at,
                );
            }
        }
        let _ = writeln!(out);
        let _ = writeln!(out, "## Integrations & Outbox");
        let _ = writeln!(
            out,
            "- Outbound patient messaging paused: `{}` (dedup window: `{} min`)",
            self.outbound_messaging.paused, self.outbound_messaging.dedup_window_minutes
        );
        let _ = writeln!(
            out,
            "- Outbox counts: pending=`{}`, failed=`{}`, unknown=`{}`, sent=`{}`",
            self.outbox.pending_count,
            self.outbox.failed_count,
            self.outbox.unknown_count,
            self.outbox.sent_count,
        );
        let _ = writeln!(
            out,
            "- Oldest stuck outbox age (seconds): `{}`",
            self.outbox
                .oldest_stuck_age_seconds
                .map(|seconds| seconds.to_string())
                .unwrap_or_else(|| "none".to_string())
        );
        if self.integrations.is_empty() {
            let _ = writeln!(out, "- No integrations configured.");
        } else {
            for item in &self.integrations {
                let _ = writeln!(
                    out,
                    "- `{}` ({}, status=`{}`): pending=`{}`, failed=`{}`, last_success=`{}`",
                    item.name,
                    item.kind,
                    item.status,
                    item.unsynced_pending_count,
                    item.unsynced_failed_count,
                    item.last_success_at.as_deref().unwrap_or("never"),
                );
            }
        }
        let _ = writeln!(out);
        let _ = writeln!(out, "## Document & Imaging Share");
        let _ = writeln!(out, "- Configured: `{}`", self.document_share.configured);
        let _ = writeln!(out, "- Readable: `{}`", self.document_share.readable);
        let _ = writeln!(out, "- Writable: `{}`", self.document_share.writable);
        let _ = writeln!(
            out,
            "- Total stored document rows: `{}`",
            self.document_share.total_documents_count
        );
        if let Some(code) = &self.document_share.error_code {
            let _ = writeln!(out, "- Error code: `{code}`");
        }
        out
    }
}

pub fn support_diagnostics_snapshot(
    db: &Db,
    reader: &Reader,
    options: DiagnosticsOptions<'_>,
) -> Result<SupportDiagnosticsSnapshot, CommandError> {
    commands::authorize_read(
        db,
        reader,
        SUPPORT_DIAGNOSTICS_SNAPSHOT,
        SETUP_OFFICE,
        ReadTarget::Query,
    )?;
    let snapshot = db.in_transaction(|db| -> rusqlite::Result<SupportDiagnosticsSnapshot> {
        let practice_id: String =
            db.conn()
                .query_row("SELECT id FROM practice LIMIT 1", [], |row| row.get(0))?;
        let snapshot = collect_diagnostics(db, options)?;
        commands::audit_read(
            db,
            reader.user_id,
            SUPPORT_DIAGNOSTICS_SNAPSHOT,
            "practice",
            &practice_id,
            None,
            ReadOutcome::Success,
        )?;
        Ok(snapshot)
    })?;
    Ok(snapshot)
}

pub fn collect_diagnostics(
    db: &Db,
    options: DiagnosticsOptions<'_>,
) -> rusqlite::Result<SupportDiagnosticsSnapshot> {
    let now = db.now_utc();
    let schema_version: i64 = db
        .conn()
        .query_row("PRAGMA user_version", [], |row| row.get(0))?;
    let journal_mode: String = db
        .conn()
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))?;
    let integrity_check: String = db
        .conn()
        .query_row("PRAGMA quick_check(1)", [], |row| row.get(0))?;
    let (practice_timezone, paused_flag, dedup_window_minutes): (String, i64, i64) =
        db.conn().query_row(
            "SELECT timezone, outbound_messaging_paused, outbound_messaging_dedup_window_minutes \
             FROM practice LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;

    let last_verified_backup_at: Option<SqlInstant> = db
        .conn()
        .query_row(
            "SELECT occurred_at FROM audit_event \
             WHERE action IN ('backup', 'verify_backup') AND outcome = ?1 \
             ORDER BY occurred_at DESC, position DESC LIMIT 1",
            [AUDIT_OUTCOME_SUCCESS],
            |row| row.get(0),
        )
        .optional()?;

    let offline_clock = collect_offline_clocks(db)?;
    let integrations = collect_integrations(db)?;
    let outbox = collect_outbox(db, now)?;
    let document_share = collect_document_share(db, options.document_share_path)?;
    let database_size_bytes = options
        .database_path
        .and_then(|path| fs::metadata(path).ok())
        .map(|meta| meta.len());

    Ok(SupportDiagnosticsSnapshot {
        schema_kind: "prakari.support_diagnostics/v1".to_string(),
        generated_at: format_utc(now),
        server_version: env!("CARGO_PKG_VERSION").to_string(),
        schema_version,
        practice_timezone,
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        uptime_seconds: options.uptime_seconds,
        database_size_bytes,
        journal_mode,
        integrity_check,
        backup_health: BackupDiagnostics {
            last_verified_backup_at: last_verified_backup_at.map(|instant| format_utc(instant.0)),
            hosted_replication_configured: options.hosted_replication_configured,
        },
        offline_clock,
        integrations,
        outbound_messaging: OutboundMessagingDiagnostic {
            paused: paused_flag != 0,
            dedup_window_minutes,
        },
        outbox,
        document_share,
    })
}

fn format_utc(instant: NaiveDateTime) -> String {
    instant.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

fn collect_offline_clocks(db: &Db) -> rusqlite::Result<Vec<OfflineClockDiagnostic>> {
    let mut stmt = db.conn().prepare(
        "SELECT h.office_id, h.office_pc_id, h.skew_ms, h.limit_ms, h.exceeds_limit, h.recorded_at \
         FROM office_heartbeat h \
         INNER JOIN ( \
             SELECT office_pc_id, MAX(position) AS max_pos \
             FROM office_heartbeat \
             GROUP BY office_pc_id \
         ) latest ON latest.office_pc_id = h.office_pc_id AND latest.max_pos = h.position \
         ORDER BY h.office_id, h.office_pc_id",
    )?;
    stmt.query_map([], |row| {
        let recorded: SqlInstant = row.get(5)?;
        let exceeds: i64 = row.get(4)?;
        Ok(OfflineClockDiagnostic {
            office_id: row.get(0)?,
            office_pc_id: row.get(1)?,
            skew_ms: row.get(2)?,
            limit_ms: row.get(3)?,
            exceeds_limit: exceeds != 0,
            recorded_at: format_utc(recorded.0),
        })
    })?
    .collect()
}

fn collect_integrations(db: &Db) -> rusqlite::Result<Vec<IntegrationDiagnostic>> {
    let pending = SyncRecordStatus::Pending.as_str();
    let failed = SyncRecordStatus::Failed.as_str();
    let mut stmt = db.conn().prepare(
        "SELECT i.id, i.name, i.kind, i.status, i.last_success_at, i.last_failure_at, \
                (SELECT COUNT(*) FROM integration_sync_record r \
                 WHERE r.integration_id = i.id AND r.status = ?1), \
                (SELECT COUNT(*) FROM integration_sync_record r \
                 WHERE r.integration_id = i.id AND r.status = ?2) \
         FROM integration i \
         ORDER BY i.name, i.id",
    )?;
    stmt.query_map(params![pending, failed], |row| {
        let last_success: Option<SqlInstant> = row.get(4)?;
        let last_failure: Option<SqlInstant> = row.get(5)?;
        Ok(IntegrationDiagnostic {
            id: row.get(0)?,
            name: row.get(1)?,
            kind: row.get(2)?,
            status: row.get(3)?,
            last_success_at: last_success.map(|instant| format_utc(instant.0)),
            last_failure_at: last_failure.map(|instant| format_utc(instant.0)),
            unsynced_pending_count: row.get(6)?,
            unsynced_failed_count: row.get(7)?,
        })
    })?
    .collect()
}

fn collect_outbox(db: &Db, now: NaiveDateTime) -> rusqlite::Result<OutboxDiagnostic> {
    let pending_s = DeliveryState::Pending.as_str();
    let failed_s = DeliveryState::Failed.as_str();
    let unknown_s = DeliveryState::Unknown.as_str();
    let sent_s = DeliveryState::Sent.as_str();
    let count_state = |state: &str| -> rusqlite::Result<i64> {
        db.conn().query_row(
            "SELECT COUNT(*) FROM outbox_message WHERE delivery_state = ?1",
            [state],
            |row| row.get(0),
        )
    };
    let oldest_stuck: Option<SqlInstant> = db
        .conn()
        .query_row(
            "SELECT created_at FROM outbox_message \
             WHERE delivery_state IN (?1, ?2, ?3) \
             ORDER BY created_at ASC, id ASC LIMIT 1",
            params![pending_s, failed_s, unknown_s],
            |row| row.get(0),
        )
        .optional()?;
    let oldest_stuck_age_seconds = oldest_stuck.map(|created| {
        let diff = now.signed_duration_since(created.0).num_seconds();
        diff.max(0)
    });
    Ok(OutboxDiagnostic {
        pending_count: count_state(pending_s)?,
        failed_count: count_state(failed_s)?,
        unknown_count: count_state(unknown_s)?,
        sent_count: count_state(sent_s)?,
        oldest_stuck_age_seconds,
    })
}

fn collect_document_share(
    db: &Db,
    share_path: Option<&Path>,
) -> rusqlite::Result<DocumentShareDiagnostic> {
    let total_documents_count: i64 =
        db.conn()
            .query_row("SELECT COUNT(*) FROM document", [], |row| row.get(0))?;
    let Some(path) = share_path else {
        return Ok(DocumentShareDiagnostic {
            configured: false,
            readable: false,
            writable: false,
            total_documents_count,
            error_code: Some("share_not_configured".to_string()),
        });
    };
    let readable = fs::read_dir(path).is_ok();
    let writable = fs::metadata(path)
        .map(|meta| meta.is_dir() && !meta.permissions().readonly())
        .unwrap_or(false);
    let error_code = if !readable {
        Some("share_unreadable".to_string())
    } else if !writable {
        Some("share_readonly".to_string())
    } else {
        None
    };
    Ok(DocumentShareDiagnostic {
        configured: true,
        readable,
        writable,
        total_documents_count,
        error_code,
    })
}
