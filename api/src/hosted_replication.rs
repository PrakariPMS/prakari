use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use chrono::{DateTime, NaiveDateTime};
use prakari::backup;
use prakari::dates::instant_text;
use tempfile::NamedTempFile;

use crate::payload::{
    HostedReplicationStatusPayload, OverallReplicationStatusPayload,
    PracticeReplicationStatePayload, PracticeReplicationStatusPayload, ReplicationAlertPayload,
    ReplicationAlertSeverityPayload,
};

pub const DEFAULT_SYNC_INTERVAL_SECS: u64 = 1;
pub const DEFAULT_LAG_WARN_SECS: u64 = 30;
pub const DEFAULT_STOPPED_ALERT_SECS: u64 = 120;
pub const DEFAULT_METRICS_ADDR: &str = "127.0.0.1:9090";
pub const S3_SERVER_SIDE_ENCRYPTION: &str = "aws:kms";

const SQLITE_EXTENSION: &str = ".sqlite";
const SNAPSHOT_STAMP_FORMAT: &str = "%Y%m%dT%H%M%SZ";
const SNAPSHOT_STAMP_LEN: usize = 16;
const HTTP_TIMEOUT_SECS: u64 = 3;
const MAX_HTTP_RESPONSE_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostedLitestreamConfig {
    pub data_dir: PathBuf,
    pub s3_bucket: String,
    pub s3_region: String,
    pub kms_key_id: String,
    pub sync_interval_secs: u64,
    pub lag_warn_secs: u64,
    pub stopped_alert_secs: u64,
    pub metrics_addr: Option<String>,
}

impl HostedLitestreamConfig {
    pub fn new(
        data_dir: PathBuf,
        s3_bucket: impl Into<String>,
        s3_region: impl Into<String>,
        kms_key_id: impl Into<String>,
    ) -> Self {
        HostedLitestreamConfig {
            data_dir,
            s3_bucket: s3_bucket.into(),
            s3_region: s3_region.into(),
            kms_key_id: kms_key_id.into(),
            sync_interval_secs: DEFAULT_SYNC_INTERVAL_SECS,
            lag_warn_secs: DEFAULT_LAG_WARN_SECS,
            stopped_alert_secs: DEFAULT_STOPPED_ALERT_SECS,
            metrics_addr: Some(DEFAULT_METRICS_ADDR.to_string()),
        }
    }

    pub fn validate(&self) -> Result<(), HostedReplicationError> {
        require_non_blank_single_line("s3_bucket", &self.s3_bucket)?;
        require_non_blank_single_line("s3_region", &self.s3_region)?;
        require_non_blank_single_line("kms_key_id", &self.kms_key_id)?;
        if let Some(addr) = &self.metrics_addr {
            require_non_blank_single_line("metrics_addr", addr)?;
        }
        if self.sync_interval_secs == 0 {
            return Err(HostedReplicationError::InvalidConfig(
                "sync_interval_secs must be at least 1".to_string(),
            ));
        }
        if self.lag_warn_secs == 0 {
            return Err(HostedReplicationError::InvalidConfig(
                "lag_warn_secs must be at least 1".to_string(),
            ));
        }
        if self.stopped_alert_secs <= self.lag_warn_secs {
            return Err(HostedReplicationError::InvalidConfig(
                "stopped_alert_secs must be greater than lag_warn_secs".to_string(),
            ));
        }
        Ok(())
    }
}

fn require_non_blank_single_line(field: &str, value: &str) -> Result<(), HostedReplicationError> {
    if value.trim().is_empty() {
        return Err(HostedReplicationError::InvalidConfig(format!(
            "{field} must not be empty"
        )));
    }
    if value.chars().any(char::is_control) {
        return Err(HostedReplicationError::InvalidConfig(format!(
            "{field} must not contain control characters"
        )));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PracticeDatabase {
    pub practice_id: String,
    pub db_path: PathBuf,
    pub s3_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncConfigReport {
    pub practice_ids: Vec<String>,
    pub changed: bool,
}

#[derive(Debug)]
pub enum HostedReplicationError {
    InvalidConfig(String),
    UnsafePracticeId { file_name: String },
    PathTraversal { path: PathBuf },
    Io { path: PathBuf, failure: io::Error },
    InvalidMetrics(String),
    ProbeFailed(String),
    PitrCheckFailed { path: PathBuf, reason: String },
}

impl fmt::Display for HostedReplicationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HostedReplicationError::InvalidConfig(reason) => {
                write!(
                    formatter,
                    "invalid hosted Litestream configuration: {reason}"
                )
            }
            HostedReplicationError::UnsafePracticeId { file_name } => write!(
                formatter,
                "unsafe practice database filename {file_name:?}; practice ids must match [A-Za-z0-9_-]+"
            ),
            HostedReplicationError::PathTraversal { path } => write!(
                formatter,
                "practice database {} resolves outside the configured data directory",
                path.display()
            ),
            HostedReplicationError::Io { path, failure } => {
                write!(formatter, "{}: {failure}", path.display())
            }
            HostedReplicationError::InvalidMetrics(reason) => {
                write!(formatter, "invalid Litestream metrics: {reason}")
            }
            HostedReplicationError::ProbeFailed(reason) => {
                write!(formatter, "replication probe failed: {reason}")
            }
            HostedReplicationError::PitrCheckFailed { path, reason } => {
                write!(formatter, "{} failed PITR check: {reason}", path.display())
            }
        }
    }
}

impl std::error::Error for HostedReplicationError {}

fn io_error(path: &Path) -> impl FnOnce(io::Error) -> HostedReplicationError {
    let path = path.to_path_buf();
    move |failure| HostedReplicationError::Io { path, failure }
}

pub fn is_safe_practice_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

pub fn s3_replica_path(practice_id: &str) -> String {
    format!("practices/{practice_id}/db")
}

fn is_timestamped_snapshot_stem(stem: &str) -> bool {
    if stem.len() <= SNAPSHOT_STAMP_LEN + 1 {
        return false;
    }
    let split_at = stem.len() - SNAPSHOT_STAMP_LEN;
    if stem.as_bytes()[split_at - 1] != b'-' {
        return false;
    }
    let stamp = &stem[split_at..];
    NaiveDateTime::parse_from_str(stamp, SNAPSHOT_STAMP_FORMAT).is_ok()
}

pub fn discover_practice_databases(
    data_dir: &Path,
) -> Result<Vec<PracticeDatabase>, HostedReplicationError> {
    let canonical_dir = fs::canonicalize(data_dir).map_err(io_error(data_dir))?;
    let metadata = fs::metadata(&canonical_dir).map_err(io_error(&canonical_dir))?;
    if !metadata.is_dir() {
        return Err(HostedReplicationError::InvalidConfig(format!(
            "{} is not a directory",
            data_dir.display()
        )));
    }
    let mut databases = Vec::new();
    for entry in fs::read_dir(&canonical_dir).map_err(io_error(&canonical_dir))? {
        let entry = entry.map_err(io_error(&canonical_dir))?;
        let entry_path = entry.path();
        let file_type = entry.file_type().map_err(io_error(&entry_path))?;
        if file_type.is_dir() {
            continue;
        }
        let raw_name = entry.file_name();
        let Some(file_name) = raw_name.to_str() else {
            if entry_path.extension() == Some(OsStr::new("sqlite")) {
                return Err(HostedReplicationError::UnsafePracticeId {
                    file_name: raw_name.to_string_lossy().into_owned(),
                });
            }
            continue;
        };
        let Some(stem) = file_name.strip_suffix(SQLITE_EXTENSION) else {
            continue;
        };
        if is_timestamped_snapshot_stem(stem) {
            continue;
        }
        if !is_safe_practice_id(stem) {
            return Err(HostedReplicationError::UnsafePracticeId {
                file_name: file_name.to_string(),
            });
        }
        let canonical_entry = fs::canonicalize(&entry_path).map_err(io_error(&entry_path))?;
        if !canonical_entry.starts_with(&canonical_dir) {
            return Err(HostedReplicationError::PathTraversal { path: entry_path });
        }
        let entry_meta = fs::metadata(&canonical_entry).map_err(io_error(&canonical_entry))?;
        if !entry_meta.is_file() {
            continue;
        }
        databases.push(PracticeDatabase {
            practice_id: stem.to_string(),
            db_path: canonical_entry,
            s3_path: s3_replica_path(stem),
        });
    }
    databases.sort_by(|left, right| left.practice_id.cmp(&right.practice_id));
    Ok(databases)
}

fn is_yaml_numeric_or_special(lower: &str) -> bool {
    if matches!(lower, ".inf" | "+.inf" | "-.inf" | ".nan") {
        return true;
    }
    let unsigned = lower
        .strip_prefix('+')
        .or_else(|| lower.strip_prefix('-'))
        .unwrap_or(lower);
    if let Some(hex) = unsigned.strip_prefix("0x") {
        return !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit() || b == b'_');
    }
    if let Some(octal) = unsigned.strip_prefix("0o") {
        return !octal.is_empty() && octal.bytes().all(|b| matches!(b, b'0'..=b'7' | b'_'));
    }
    if let Some(binary) = unsigned.strip_prefix("0b") {
        return !binary.is_empty() && binary.bytes().all(|b| matches!(b, b'0' | b'1' | b'_'));
    }
    let compact: String = unsigned.chars().filter(|ch| *ch != '_').collect();
    !compact.is_empty()
        && (compact.parse::<u64>().is_ok()
            || compact.parse::<i64>().is_ok()
            || compact.parse::<f64>().is_ok())
}

fn is_plain_yaml_scalar(value: &str) -> bool {
    if value.is_empty() {
        return false;
    }
    let lower = value.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "true" | "false" | "null" | "~" | "yes" | "no" | "on" | "off"
    ) || is_yaml_numeric_or_special(&lower)
    {
        return false;
    }
    let Some(first) = value.chars().next() else {
        return false;
    };
    if matches!(
        first,
        '-' | '+'
            | '?'
            | ':'
            | '@'
            | '`'
            | '!'
            | '&'
            | '*'
            | '['
            | ']'
            | '{'
            | '}'
            | '\''
            | '"'
            | '%'
            | '|'
            | '>'
            | '#'
            | ','
            | ' '
    ) {
        return false;
    }
    if value.ends_with(':') || value.ends_with(' ') {
        return false;
    }
    if value.contains(": ") || value.contains('#') {
        return false;
    }
    value
        .chars()
        .all(|ch| !ch.is_control() && !ch.is_whitespace() && ch != '"' && ch != '\'')
}

fn yaml_scalar(value: &str) -> String {
    if is_plain_yaml_scalar(value) {
        return value.to_string();
    }
    let mut escaped = String::with_capacity(value.len() + 2);
    escaped.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => escaped.push_str("\\\\"),
            '"' => escaped.push_str("\\\""),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            other => escaped.push(other),
        }
    }
    escaped.push('"');
    escaped
}

pub fn render_litestream_yaml(
    config: &HostedLitestreamConfig,
    databases: &[PracticeDatabase],
) -> String {
    let mut sorted: Vec<&PracticeDatabase> = databases.iter().collect();
    sorted.sort_by(|left, right| left.practice_id.cmp(&right.practice_id));

    let mut out = String::new();
    if let Some(addr) = &config.metrics_addr {
        out.push_str(&format!("addr: {}\n", yaml_scalar(addr)));
    }
    if sorted.is_empty() {
        out.push_str("dbs: []\n");
        return out;
    }
    out.push_str("dbs:\n");
    for database in sorted {
        let db_path = database.db_path.to_string_lossy();
        out.push_str(&format!("  - path: {}\n", yaml_scalar(&db_path)));
        out.push_str("    replicas:\n");
        out.push_str("      - type: s3\n");
        out.push_str(&format!(
            "        bucket: {}\n",
            yaml_scalar(&config.s3_bucket)
        ));
        out.push_str(&format!(
            "        path: {}\n",
            yaml_scalar(&database.s3_path)
        ));
        out.push_str(&format!(
            "        region: {}\n",
            yaml_scalar(&config.s3_region)
        ));
        out.push_str(&format!(
            "        sync-interval: {}s\n",
            config.sync_interval_secs
        ));
        out.push_str(&format!(
            "        server-side-encryption: {S3_SERVER_SIDE_ENCRYPTION}\n"
        ));
        out.push_str(&format!(
            "        kms-key-id: {}\n",
            yaml_scalar(&config.kms_key_id)
        ));
    }
    out
}

pub fn sync_litestream_config(
    config: &HostedLitestreamConfig,
    output_yaml_path: &Path,
) -> Result<SyncConfigReport, HostedReplicationError> {
    config.validate()?;
    let databases = discover_practice_databases(&config.data_dir)?;
    let rendered = render_litestream_yaml(config, &databases);
    let practice_ids: Vec<String> = databases.into_iter().map(|db| db.practice_id).collect();
    if let Ok(existing) = fs::read_to_string(output_yaml_path)
        && existing == rendered
    {
        return Ok(SyncConfigReport {
            practice_ids,
            changed: false,
        });
    }
    let parent = output_yaml_path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(io_error(parent))?;
    let mut temp = NamedTempFile::new_in(parent).map_err(io_error(parent))?;
    temp.write_all(rendered.as_bytes())
        .map_err(io_error(output_yaml_path))?;
    temp.as_file()
        .sync_all()
        .map_err(io_error(output_yaml_path))?;
    temp.persist(output_yaml_path)
        .map_err(|failure| HostedReplicationError::Io {
            path: output_yaml_path.to_path_buf(),
            failure: failure.error,
        })?;
    Ok(SyncConfigReport {
        practice_ids,
        changed: true,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LitestreamPracticeMetrics {
    pub practice_id: String,
    pub db_path: Option<String>,
    pub txid: Option<u64>,
    pub shadow_wal_size_bytes: Option<u64>,
    pub sync_count: Option<u64>,
    pub sync_error_count: Option<u64>,
    pub last_sync_at: Option<NaiveDateTime>,
}

enum LitestreamMetricKind {
    Txid,
    ShadowWalSize,
    SyncCount,
    SyncErrorCount,
    LastSyncTimestampSeconds,
}

fn classify_litestream_metric(name: &str) -> Option<LitestreamMetricKind> {
    match name {
        "litestream_txid" => Some(LitestreamMetricKind::Txid),
        "litestream_shadow_wal_size" => Some(LitestreamMetricKind::ShadowWalSize),
        "litestream_sync_count" => Some(LitestreamMetricKind::SyncCount),
        "litestream_sync_error_count" => Some(LitestreamMetricKind::SyncErrorCount),
        "litestream_last_sync_timestamp_seconds"
        | "litestream_replica_last_sync_timestamp_seconds"
        | "litestream_sync_timestamp_seconds" => {
            Some(LitestreamMetricKind::LastSyncTimestampSeconds)
        }
        _ => None,
    }
}

fn parse_prometheus_labels(text: &str) -> Result<BTreeMap<String, String>, HostedReplicationError> {
    let mut labels = BTreeMap::new();
    let bytes = text.as_bytes();
    let mut idx = 0;
    while idx < bytes.len() {
        while idx < bytes.len() && (bytes[idx].is_ascii_whitespace() || bytes[idx] == b',') {
            idx += 1;
        }
        if idx >= bytes.len() {
            break;
        }
        let key_start = idx;
        while idx < bytes.len() && bytes[idx] != b'=' {
            idx += 1;
        }
        if idx >= bytes.len() {
            return Err(HostedReplicationError::InvalidMetrics(format!(
                "missing '=' in label block {text:?}"
            )));
        }
        let key = text[key_start..idx].trim();
        if key.is_empty() {
            return Err(HostedReplicationError::InvalidMetrics(format!(
                "empty label key in {text:?}"
            )));
        }
        idx += 1;
        while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
            idx += 1;
        }
        if idx >= bytes.len() || bytes[idx] != b'"' {
            return Err(HostedReplicationError::InvalidMetrics(format!(
                "expected quoted value for label {key:?}"
            )));
        }
        idx += 1;
        let mut value = String::new();
        let mut closed = false;
        while idx < bytes.len() {
            let ch = text[idx..].chars().next().ok_or_else(|| {
                HostedReplicationError::InvalidMetrics("unexpected end of label value".to_string())
            })?;
            idx += ch.len_utf8();
            if ch == '"' {
                closed = true;
                break;
            }
            if ch == '\\' {
                let escaped = text[idx..].chars().next().ok_or_else(|| {
                    HostedReplicationError::InvalidMetrics(
                        "dangling escape in label value".to_string(),
                    )
                })?;
                idx += escaped.len_utf8();
                match escaped {
                    '\\' => value.push('\\'),
                    '"' => value.push('"'),
                    'n' => value.push('\n'),
                    other => value.push(other),
                }
            } else {
                value.push(ch);
            }
        }
        if !closed {
            return Err(HostedReplicationError::InvalidMetrics(format!(
                "unterminated label value for {key:?}"
            )));
        }
        labels.insert(key.to_string(), value);
    }
    Ok(labels)
}

fn practice_id_from_labels(
    labels: &BTreeMap<String, String>,
) -> Result<(String, Option<String>), HostedReplicationError> {
    let db_path = labels.get("db").cloned();
    if let Some(practice_id) = labels.get("practice_id") {
        if !is_safe_practice_id(practice_id) {
            return Err(HostedReplicationError::InvalidMetrics(format!(
                "unsafe practice_id label {practice_id:?}"
            )));
        }
        return Ok((practice_id.clone(), db_path));
    }
    let Some(db) = db_path.as_deref() else {
        return Err(HostedReplicationError::InvalidMetrics(
            "Litestream metric sample missing db or practice_id label".to_string(),
        ));
    };
    let file_name = Path::new(db)
        .file_name()
        .and_then(OsStr::to_str)
        .ok_or_else(|| {
            HostedReplicationError::InvalidMetrics(format!("invalid db label path {db:?}"))
        })?;
    let stem = file_name
        .strip_suffix(SQLITE_EXTENSION)
        .unwrap_or(file_name);
    if !is_safe_practice_id(stem) {
        return Err(HostedReplicationError::InvalidMetrics(format!(
            "unsafe practice id derived from db label {db:?}"
        )));
    }
    Ok((stem.to_string(), db_path))
}

fn parse_non_negative_u64(text: &str) -> Result<u64, HostedReplicationError> {
    if let Ok(value) = text.parse::<u64>() {
        return Ok(value);
    }
    let parsed = text.parse::<f64>().map_err(|_| {
        HostedReplicationError::InvalidMetrics(format!("invalid metric number {text:?}"))
    })?;
    if !parsed.is_finite() || parsed < 0.0 || parsed > u64::MAX as f64 {
        return Err(HostedReplicationError::InvalidMetrics(format!(
            "out-of-range metric number {text:?}"
        )));
    }
    Ok(parsed.trunc() as u64)
}

fn parse_unix_seconds(text: &str) -> Result<NaiveDateTime, HostedReplicationError> {
    let parsed = text.parse::<f64>().map_err(|_| {
        HostedReplicationError::InvalidMetrics(format!("invalid timestamp value {text:?}"))
    })?;
    if !parsed.is_finite() || parsed < 0.0 {
        return Err(HostedReplicationError::InvalidMetrics(format!(
            "out-of-range timestamp value {text:?}"
        )));
    }
    let whole_secs = parsed.trunc() as i64;
    let nanos = ((parsed - parsed.trunc()) * 1_000_000_000.0).round() as u32;
    let (secs, subsec_nanos) = if nanos >= 1_000_000_000 {
        (whole_secs.saturating_add(1), 0)
    } else {
        (whole_secs, nanos)
    };
    DateTime::from_timestamp(secs, subsec_nanos)
        .map(|instant| instant.naive_utc())
        .ok_or_else(|| {
            HostedReplicationError::InvalidMetrics(format!(
                "timestamp seconds out of range: {text:?}"
            ))
        })
}

fn parse_unix_millis(text: &str) -> Result<NaiveDateTime, HostedReplicationError> {
    let millis = text.parse::<i64>().map_err(|_| {
        HostedReplicationError::InvalidMetrics(format!("invalid sample timestamp {text:?}"))
    })?;
    DateTime::from_timestamp_millis(millis)
        .map(|instant| instant.naive_utc())
        .ok_or_else(|| {
            HostedReplicationError::InvalidMetrics(format!(
                "sample timestamp out of range: {text:?}"
            ))
        })
}

pub fn parse_litestream_metrics(
    prometheus_text: &str,
) -> Result<BTreeMap<String, LitestreamPracticeMetrics>, HostedReplicationError> {
    let mut metrics: BTreeMap<String, LitestreamPracticeMetrics> = BTreeMap::new();
    for raw_line in prometheus_text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let name_end = line
            .find(|ch: char| ch == '{' || ch.is_ascii_whitespace())
            .unwrap_or(line.len());
        let metric_name = &line[..name_end];
        let Some(kind) = classify_litestream_metric(metric_name) else {
            continue;
        };
        let rest = &line[name_end..];
        let (labels, value_part) = if let Some(after_open) = rest.strip_prefix('{') {
            let Some((label_block, tail)) = split_label_block(after_open) else {
                return Err(HostedReplicationError::InvalidMetrics(format!(
                    "unterminated label block on line {line:?}"
                )));
            };
            (parse_prometheus_labels(label_block)?, tail.trim())
        } else {
            (BTreeMap::new(), rest.trim())
        };
        let mut parts = value_part.split_ascii_whitespace();
        let value_token = parts.next().ok_or_else(|| {
            HostedReplicationError::InvalidMetrics(format!(
                "missing value for metric {metric_name}"
            ))
        })?;
        let sample_ts = match parts.next() {
            Some(token) => Some(parse_unix_millis(token)?),
            None => None,
        };
        if parts.next().is_some() {
            return Err(HostedReplicationError::InvalidMetrics(format!(
                "unexpected trailing tokens on line {line:?}"
            )));
        }
        let (practice_id, db_path) = practice_id_from_labels(&labels)?;
        let entry =
            metrics
                .entry(practice_id.clone())
                .or_insert_with(|| LitestreamPracticeMetrics {
                    practice_id,
                    ..LitestreamPracticeMetrics::default()
                });
        if entry.db_path.is_none() {
            entry.db_path = db_path;
        }
        match kind {
            LitestreamMetricKind::Txid => {
                entry.txid = Some(parse_non_negative_u64(value_token)?);
            }
            LitestreamMetricKind::ShadowWalSize => {
                entry.shadow_wal_size_bytes = Some(parse_non_negative_u64(value_token)?);
            }
            LitestreamMetricKind::SyncCount => {
                entry.sync_count = Some(parse_non_negative_u64(value_token)?);
                if entry.last_sync_at.is_none()
                    && let Some(ts) = sample_ts
                {
                    entry.last_sync_at = Some(ts);
                }
            }
            LitestreamMetricKind::SyncErrorCount => {
                entry.sync_error_count = Some(parse_non_negative_u64(value_token)?);
            }
            LitestreamMetricKind::LastSyncTimestampSeconds => {
                entry.last_sync_at = Some(parse_unix_seconds(value_token)?);
            }
        }
    }
    Ok(metrics)
}

fn split_label_block(after_open: &str) -> Option<(&str, &str)> {
    let mut in_quotes = false;
    let mut escaped = false;
    for (index, ch) in after_open.char_indices() {
        if in_quotes {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_quotes = false;
            }
        } else if ch == '"' {
            in_quotes = true;
        } else if ch == '}' {
            return Some((&after_open[..index], &after_open[index + 1..]));
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplicationObservation {
    pub practice_id: String,
    pub last_sync_at: Option<NaiveDateTime>,
    pub txid: Option<u64>,
    pub shadow_wal_size_bytes: Option<u64>,
    pub sync_count: u64,
    pub sync_error_count: u64,
    pub sync_error_increased_without_sync: bool,
    pub probe_error: Option<String>,
}

pub fn observations_from_metrics(
    current: &BTreeMap<String, LitestreamPracticeMetrics>,
    previous: Option<&BTreeMap<String, LitestreamPracticeMetrics>>,
) -> BTreeMap<String, ReplicationObservation> {
    let mut observations = BTreeMap::new();
    for (practice_id, sample) in current {
        let sync_count = sample.sync_count.unwrap_or(0);
        let sync_error_count = sample.sync_error_count.unwrap_or(0);
        let sync_error_increased_without_sync =
            match previous.and_then(|prev| prev.get(practice_id)) {
                Some(prev) => {
                    let prev_sync = prev.sync_count.unwrap_or(0);
                    let prev_err = prev.sync_error_count.unwrap_or(0);
                    sync_error_count > prev_err && sync_count <= prev_sync
                }
                None => sync_error_count > 0 && sync_count == 0,
            };
        observations.insert(
            practice_id.clone(),
            ReplicationObservation {
                practice_id: practice_id.clone(),
                last_sync_at: sample.last_sync_at,
                txid: sample.txid,
                shadow_wal_size_bytes: sample.shadow_wal_size_bytes,
                sync_count,
                sync_error_count,
                sync_error_increased_without_sync,
                probe_error: None,
            },
        );
    }
    observations
}

pub trait ReplicationProbe: Send + Sync {
    fn probe(
        &self,
        now: NaiveDateTime,
    ) -> Result<BTreeMap<String, ReplicationObservation>, HostedReplicationError>;
}

pub struct MetricsFileProbe {
    path: PathBuf,
    previous: Mutex<Option<BTreeMap<String, LitestreamPracticeMetrics>>>,
}

impl MetricsFileProbe {
    pub fn new(path: PathBuf) -> Self {
        MetricsFileProbe {
            path,
            previous: Mutex::new(None),
        }
    }
}

impl ReplicationProbe for MetricsFileProbe {
    fn probe(
        &self,
        _now: NaiveDateTime,
    ) -> Result<BTreeMap<String, ReplicationObservation>, HostedReplicationError> {
        let text = fs::read_to_string(&self.path).map_err(io_error(&self.path))?;
        let current = parse_litestream_metrics(&text)?;
        let mut previous = self
            .previous
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let observations = observations_from_metrics(&current, previous.as_ref());
        *previous = Some(current);
        Ok(observations)
    }
}

pub struct HttpMetricsProbe {
    addr: SocketAddr,
    path: String,
    previous: Mutex<Option<BTreeMap<String, LitestreamPracticeMetrics>>>,
}

impl HttpMetricsProbe {
    pub fn new(addr: SocketAddr, path: impl Into<String>) -> Self {
        HttpMetricsProbe {
            addr,
            path: path.into(),
            previous: Mutex::new(None),
        }
    }
}

impl ReplicationProbe for HttpMetricsProbe {
    fn probe(
        &self,
        _now: NaiveDateTime,
    ) -> Result<BTreeMap<String, ReplicationObservation>, HostedReplicationError> {
        let timeout = Duration::from_secs(HTTP_TIMEOUT_SECS);
        let mut stream = TcpStream::connect_timeout(&self.addr, timeout).map_err(|failure| {
            HostedReplicationError::ProbeFailed(format!(
                "cannot reach Litestream metrics endpoint {}: {failure}",
                self.addr
            ))
        })?;
        stream
            .set_read_timeout(Some(timeout))
            .map_err(|failure| HostedReplicationError::ProbeFailed(failure.to_string()))?;
        stream
            .set_write_timeout(Some(timeout))
            .map_err(|failure| HostedReplicationError::ProbeFailed(failure.to_string()))?;
        let request = format!(
            "GET {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
            self.path, self.addr
        );
        stream
            .write_all(request.as_bytes())
            .map_err(|failure| HostedReplicationError::ProbeFailed(failure.to_string()))?;
        let mut raw = Vec::new();
        stream
            .take(MAX_HTTP_RESPONSE_BYTES)
            .read_to_end(&mut raw)
            .map_err(|failure| HostedReplicationError::ProbeFailed(failure.to_string()))?;
        let response = String::from_utf8(raw).map_err(|failure| {
            HostedReplicationError::ProbeFailed(format!("non-UTF-8 metrics response: {failure}"))
        })?;
        let (head, body) = response.split_once("\r\n\r\n").ok_or_else(|| {
            HostedReplicationError::ProbeFailed("malformed HTTP metrics response".to_string())
        })?;
        let status_line = head.lines().next().unwrap_or_default();
        if !status_line.contains(" 200 ") {
            return Err(HostedReplicationError::ProbeFailed(format!(
                "unexpected metrics HTTP status: {status_line}"
            )));
        }
        let current = parse_litestream_metrics(body)?;
        let mut previous = self
            .previous
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let observations = observations_from_metrics(&current, previous.as_ref());
        *previous = Some(current);
        Ok(observations)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplicationState {
    Healthy,
    Lagging {
        lag_seconds: u64,
    },
    Stopped {
        lag_seconds: Option<u64>,
        reason: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertSeverity {
    Warning,
    Critical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverallReplicationStatus {
    Healthy,
    Lagging,
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PracticeReplicationHealth {
    pub practice_id: String,
    pub s3_path: String,
    pub state: ReplicationState,
    pub lag_seconds: Option<u64>,
    pub last_sync_at: Option<NaiveDateTime>,
    pub txid: Option<u64>,
    pub shadow_wal_size_bytes: Option<u64>,
    pub sync_count: u64,
    pub sync_error_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplicationAlert {
    pub practice_id: String,
    pub severity: AlertSeverity,
    pub state: ReplicationState,
    pub lag_seconds: Option<u64>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplicationHealthReport {
    pub overall_status: OverallReplicationStatus,
    pub practices: Vec<PracticeReplicationHealth>,
    pub alerts: Vec<ReplicationAlert>,
}

fn lag_between(now: NaiveDateTime, last_sync_at: NaiveDateTime) -> u64 {
    let delta = now.signed_duration_since(last_sync_at).num_seconds();
    if delta <= 0 { 0 } else { delta as u64 }
}

pub fn evaluate_replication_health(
    practices: &[PracticeDatabase],
    observations: &BTreeMap<String, ReplicationObservation>,
    now: NaiveDateTime,
    lag_warn_secs: u64,
    stopped_alert_secs: u64,
) -> ReplicationHealthReport {
    let mut sorted: Vec<&PracticeDatabase> = practices.iter().collect();
    sorted.sort_by(|left, right| left.practice_id.cmp(&right.practice_id));

    let mut statuses = Vec::with_capacity(sorted.len());
    let mut alerts = Vec::new();
    let mut overall = OverallReplicationStatus::Healthy;

    for practice in sorted {
        let Some(obs) = observations.get(&practice.practice_id) else {
            let reason = "No replication metrics reported for this practice.".to_string();
            let state = ReplicationState::Stopped {
                lag_seconds: None,
                reason: reason.clone(),
            };
            overall = OverallReplicationStatus::Stopped;
            alerts.push(ReplicationAlert {
                practice_id: practice.practice_id.clone(),
                severity: AlertSeverity::Critical,
                state: state.clone(),
                lag_seconds: None,
                message: format!(
                    "Replication for practice {} is stopped: {reason}",
                    practice.practice_id
                ),
            });
            statuses.push(PracticeReplicationHealth {
                practice_id: practice.practice_id.clone(),
                s3_path: practice.s3_path.clone(),
                state,
                lag_seconds: None,
                last_sync_at: None,
                txid: None,
                shadow_wal_size_bytes: None,
                sync_count: 0,
                sync_error_count: 0,
            });
            continue;
        };

        let lag_seconds = obs.last_sync_at.map(|ts| lag_between(now, ts));
        let state = if let Some(probe_error) = &obs.probe_error {
            ReplicationState::Stopped {
                lag_seconds,
                reason: probe_error.clone(),
            }
        } else if obs.sync_error_increased_without_sync {
            ReplicationState::Stopped {
                lag_seconds,
                reason: "Litestream sync errors increased without a subsequent successful sync."
                    .to_string(),
            }
        } else {
            match lag_seconds {
                None => ReplicationState::Stopped {
                    lag_seconds: None,
                    reason: "No completed S3 sync has been recorded yet.".to_string(),
                },
                Some(lag) if lag > stopped_alert_secs => ReplicationState::Stopped {
                    lag_seconds: Some(lag),
                    reason: format!(
                        "Replication lag ({lag}s) exceeded the stopped threshold ({stopped_alert_secs}s)."
                    ),
                },
                Some(lag) if lag > lag_warn_secs => ReplicationState::Lagging { lag_seconds: lag },
                Some(_) => ReplicationState::Healthy,
            }
        };

        match &state {
            ReplicationState::Healthy => {}
            ReplicationState::Lagging { lag_seconds } => {
                if overall == OverallReplicationStatus::Healthy {
                    overall = OverallReplicationStatus::Lagging;
                }
                alerts.push(ReplicationAlert {
                    practice_id: practice.practice_id.clone(),
                    severity: AlertSeverity::Warning,
                    state: state.clone(),
                    lag_seconds: Some(*lag_seconds),
                    message: format!(
                        "Replication for practice {} is lagging by {lag_seconds} seconds (warning threshold {lag_warn_secs}s).",
                        practice.practice_id
                    ),
                });
            }
            ReplicationState::Stopped {
                lag_seconds,
                reason,
            } => {
                overall = OverallReplicationStatus::Stopped;
                alerts.push(ReplicationAlert {
                    practice_id: practice.practice_id.clone(),
                    severity: AlertSeverity::Critical,
                    state: state.clone(),
                    lag_seconds: *lag_seconds,
                    message: format!(
                        "Replication for practice {} is stopped: {reason}",
                        practice.practice_id
                    ),
                });
            }
        }

        statuses.push(PracticeReplicationHealth {
            practice_id: practice.practice_id.clone(),
            s3_path: practice.s3_path.clone(),
            state,
            lag_seconds,
            last_sync_at: obs.last_sync_at,
            txid: obs.txid,
            shadow_wal_size_bytes: obs.shadow_wal_size_bytes,
            sync_count: obs.sync_count,
            sync_error_count: obs.sync_error_count,
        });
    }

    ReplicationHealthReport {
        overall_status: overall,
        practices: statuses,
        alerts,
    }
}

struct MonitorState {
    config: HostedLitestreamConfig,
    last_report: Option<ReplicationHealthReport>,
    previous_counts: BTreeMap<String, (u64, u64)>,
    pending_error_sync: BTreeSet<String>,
}

#[derive(Clone)]
pub struct HostedReplicationMonitor {
    inner: Arc<RwLock<MonitorState>>,
}

impl HostedReplicationMonitor {
    pub fn new(config: HostedLitestreamConfig) -> Self {
        HostedReplicationMonitor {
            inner: Arc::new(RwLock::new(MonitorState {
                config,
                last_report: None,
                previous_counts: BTreeMap::new(),
                pending_error_sync: BTreeSet::new(),
            })),
        }
    }

    pub fn with_report(config: HostedLitestreamConfig, report: ReplicationHealthReport) -> Self {
        HostedReplicationMonitor {
            inner: Arc::new(RwLock::new(MonitorState {
                config,
                last_report: Some(report),
                previous_counts: BTreeMap::new(),
                pending_error_sync: BTreeSet::new(),
            })),
        }
    }

    pub fn set_report(&self, report: ReplicationHealthReport) {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(|poison| poison.into_inner());
        guard.last_report = Some(report);
    }

    pub fn poll(
        &self,
        probe: &dyn ReplicationProbe,
        now: NaiveDateTime,
    ) -> Result<ReplicationHealthReport, HostedReplicationError> {
        let config = {
            let guard = self
                .inner
                .read()
                .unwrap_or_else(|poison| poison.into_inner());
            guard.config.clone()
        };
        let practices = discover_practice_databases(&config.data_dir)?;
        let report = match probe.probe(now) {
            Ok(mut observations) => {
                let mut guard = self
                    .inner
                    .write()
                    .unwrap_or_else(|poison| poison.into_inner());
                for (practice_id, obs) in &mut observations {
                    if let Some(&(prev_sync, prev_err)) = guard.previous_counts.get(practice_id) {
                        if obs.sync_count > prev_sync {
                            guard.pending_error_sync.remove(practice_id);
                        } else if obs.sync_error_count > prev_err {
                            guard.pending_error_sync.insert(practice_id.clone());
                        }
                    } else if obs.sync_error_increased_without_sync {
                        guard.pending_error_sync.insert(practice_id.clone());
                    }
                    if guard.pending_error_sync.contains(practice_id) {
                        obs.sync_error_increased_without_sync = true;
                    }
                    guard
                        .previous_counts
                        .insert(practice_id.clone(), (obs.sync_count, obs.sync_error_count));
                }
                let evaluated = evaluate_replication_health(
                    &practices,
                    &observations,
                    now,
                    config.lag_warn_secs,
                    config.stopped_alert_secs,
                );
                guard.last_report = Some(evaluated.clone());
                evaluated
            }
            Err(failure) => {
                let message = failure.to_string();
                let evaluated = if practices.is_empty() {
                    ReplicationHealthReport {
                        overall_status: OverallReplicationStatus::Stopped,
                        practices: Vec::new(),
                        alerts: vec![ReplicationAlert {
                            practice_id: "*".to_string(),
                            severity: AlertSeverity::Critical,
                            state: ReplicationState::Stopped {
                                lag_seconds: None,
                                reason: message.clone(),
                            },
                            lag_seconds: None,
                            message: format!("Litestream replication probe failed: {message}"),
                        }],
                    }
                } else {
                    let mut observations = BTreeMap::new();
                    for practice in &practices {
                        observations.insert(
                            practice.practice_id.clone(),
                            ReplicationObservation {
                                practice_id: practice.practice_id.clone(),
                                last_sync_at: None,
                                txid: None,
                                shadow_wal_size_bytes: None,
                                sync_count: 0,
                                sync_error_count: 0,
                                sync_error_increased_without_sync: false,
                                probe_error: Some(message.clone()),
                            },
                        );
                    }
                    evaluate_replication_health(
                        &practices,
                        &observations,
                        now,
                        config.lag_warn_secs,
                        config.stopped_alert_secs,
                    )
                };
                let mut guard = self
                    .inner
                    .write()
                    .unwrap_or_else(|poison| poison.into_inner());
                guard.last_report = Some(evaluated.clone());
                evaluated
            }
        };
        Ok(report)
    }

    pub fn status_payload(&self) -> HostedReplicationStatusPayload {
        let guard = self
            .inner
            .read()
            .unwrap_or_else(|poison| poison.into_inner());
        match &guard.last_report {
            Some(report) => report_to_payload(report),
            None => HostedReplicationStatusPayload {
                enabled: true,
                overall_status: OverallReplicationStatusPayload::Healthy,
                practices: Vec::new(),
                alerts: Vec::new(),
            },
        }
    }
}

pub fn disabled_status_payload() -> HostedReplicationStatusPayload {
    HostedReplicationStatusPayload {
        enabled: false,
        overall_status: OverallReplicationStatusPayload::Disabled,
        practices: Vec::new(),
        alerts: Vec::new(),
    }
}

fn state_payload(state: &ReplicationState) -> (PracticeReplicationStatePayload, Option<String>) {
    match state {
        ReplicationState::Healthy => (PracticeReplicationStatePayload::Healthy, None),
        ReplicationState::Lagging { .. } => (PracticeReplicationStatePayload::Lagging, None),
        ReplicationState::Stopped { reason, .. } => (
            PracticeReplicationStatePayload::Stopped,
            Some(reason.clone()),
        ),
    }
}

pub fn report_to_payload(report: &ReplicationHealthReport) -> HostedReplicationStatusPayload {
    let overall_status = match report.overall_status {
        OverallReplicationStatus::Healthy => OverallReplicationStatusPayload::Healthy,
        OverallReplicationStatus::Lagging => OverallReplicationStatusPayload::Lagging,
        OverallReplicationStatus::Stopped => OverallReplicationStatusPayload::Stopped,
    };
    let practices = report
        .practices
        .iter()
        .map(|practice| {
            let (state, reason) = state_payload(&practice.state);
            PracticeReplicationStatusPayload {
                practice_id: practice.practice_id.clone(),
                s3_path: practice.s3_path.clone(),
                state,
                lag_seconds: practice.lag_seconds,
                last_sync_at: practice.last_sync_at.map(instant_text),
                txid: practice.txid,
                shadow_wal_size_bytes: practice.shadow_wal_size_bytes,
                sync_count: practice.sync_count,
                sync_error_count: practice.sync_error_count,
                reason,
            }
        })
        .collect();
    let alerts = report
        .alerts
        .iter()
        .map(|alert| {
            let (state, _) = state_payload(&alert.state);
            let severity = match alert.severity {
                AlertSeverity::Warning => ReplicationAlertSeverityPayload::Warning,
                AlertSeverity::Critical => ReplicationAlertSeverityPayload::Critical,
            };
            ReplicationAlertPayload {
                practice_id: alert.practice_id.clone(),
                severity,
                state,
                lag_seconds: alert.lag_seconds,
                message: alert.message.clone(),
            }
        })
        .collect();
    HostedReplicationStatusPayload {
        enabled: true,
        overall_status,
        practices,
        alerts,
    }
}

pub fn check_pitr_database(database: &Path) -> Result<(), HostedReplicationError> {
    let metadata =
        fs::metadata(database).map_err(|failure| HostedReplicationError::PitrCheckFailed {
            path: database.to_path_buf(),
            reason: failure.to_string(),
        })?;
    if !metadata.is_file() {
        return Err(HostedReplicationError::PitrCheckFailed {
            path: database.to_path_buf(),
            reason: "path is not a regular file".to_string(),
        });
    }
    if metadata.len() == 0 {
        return Err(HostedReplicationError::PitrCheckFailed {
            path: database.to_path_buf(),
            reason: "database file is empty".to_string(),
        });
    }
    backup::check_copy(database).map_err(|reason| HostedReplicationError::PitrCheckFailed {
        path: database.to_path_buf(),
        reason,
    })
}
