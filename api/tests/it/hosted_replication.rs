use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use api::admin::{self, AdminError, Command};
use api::app::{AppState, Mode, router};
use api::hosted_replication::{
    AlertSeverity, HostedLitestreamConfig, HostedReplicationError, HostedReplicationMonitor,
    HttpMetricsProbe, MetricsFileProbe, OverallReplicationStatus, PracticeDatabase,
    ReplicationObservation, ReplicationProbe, ReplicationState, check_pitr_database,
    discover_practice_databases, evaluate_replication_health, parse_litestream_metrics,
    render_litestream_yaml, sync_litestream_config,
};
use api::startup;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime};
use prakari::backup::{self, Scheduler, SnapshotSchedule};
use prakari::db::{Clock, Db};
use prakari::demo::{DEMO_MANAGER_USER_ID, DEMO_OFFICE_ID, DEMO_USER_ID};
use serde_json::{Value, json};
use tower::ServiceExt;

const TEST_BUCKET: &str = "prakari-hosted-backups";
const TEST_REGION: &str = "us-west-2";
const TEST_KMS_KEY: &str =
    "arn:aws:kms:us-west-2:123456789012:key/abcdef01-2345-6789-abcd-ef0123456789";

fn utc(year: i32, month: u32, day: u32, hour: u32, min: u32, sec: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(year, month, day)
        .unwrap()
        .and_hms_opt(hour, min, sec)
        .unwrap()
}

fn fixed_utc(
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    min: u32,
    sec: u32,
) -> DateTime<FixedOffset> {
    DateTime::from_naive_utc_and_offset(
        utc(year, month, day, hour, min, sec),
        FixedOffset::east_opt(0).unwrap(),
    )
}

fn create_practice_db(path: &Path, practice_id: &str, name: &str) {
    let db =
        Db::create_prakari_file(path, Clock::Fixed(fixed_utc(2026, 11, 26, 12, 0, 0))).unwrap();
    db.conn()
        .execute(
            "INSERT INTO practice (id, name, timezone) VALUES (?1, ?2, 'America/Denver')",
            [practice_id, name],
        )
        .unwrap();
}

fn seed_balanced_journal_db(path: &Path, entry_id: &str, amount_cents: i64) {
    let db =
        Db::create_prakari_file(path, Clock::Fixed(fixed_utc(2026, 11, 26, 12, 0, 0))).unwrap();
    db.conn()
        .execute_batch(&format!(
            "PRAGMA foreign_keys = OFF;
             INSERT INTO practice (id, name, timezone) VALUES ('PRAC-1', 'T1 Dental', 'America/Denver');
             INSERT INTO journal_entry (id, practice_id, occurred_on, entered_at, entered_by, line_count, command_id)
               VALUES ('{entry_id}', 'PRAC-1', '2026-11-26', '2026-11-26T12:00:00.000Z', 'U1', 2, 'CMD-1');
             INSERT INTO journal_line (entry_id, account_id, office_id, debit_cents, credit_cents)
               VALUES ('{entry_id}', 'ACC-AR', 'OFF-1', {amount_cents}, 0);
             INSERT INTO journal_line (entry_id, account_id, office_id, debit_cents, credit_cents)
               VALUES ('{entry_id}', 'ACC-REV', 'OFF-1', 0, {amount_cents});"
        ))
        .unwrap();
}

fn append_balanced_journal_entry(path: &Path, entry_id: &str, amount_cents: i64) {
    let db = Db::open(path, Clock::Fixed(fixed_utc(2026, 11, 26, 13, 0, 0))).unwrap();
    db.conn()
        .execute_batch(&format!(
            "PRAGMA foreign_keys = OFF;
             UPDATE practice SET name = 'T2 Dental' WHERE id = 'PRAC-1';
             INSERT INTO journal_entry (id, practice_id, occurred_on, entered_at, entered_by, line_count, command_id)
               VALUES ('{entry_id}', 'PRAC-1', '2026-11-26', '2026-11-26T13:00:00.000Z', 'U1', 2, 'CMD-2');
             INSERT INTO journal_line (entry_id, account_id, office_id, debit_cents, credit_cents)
               VALUES ('{entry_id}', 'ACC-AR', 'OFF-1', {amount_cents}, 0);
             INSERT INTO journal_line (entry_id, account_id, office_id, debit_cents, credit_cents)
               VALUES ('{entry_id}', 'ACC-REV', 'OFF-1', 0, {amount_cents});"
        ))
        .unwrap();
}

fn run_admin(args: &[&str]) -> Output {
    ProcessCommand::new(env!("CARGO_BIN_EXE_prakari-admin"))
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap()
}

struct FakeProbe {
    next: Mutex<Result<BTreeMap<String, ReplicationObservation>, String>>,
}

impl FakeProbe {
    fn returning(observations: BTreeMap<String, ReplicationObservation>) -> Self {
        FakeProbe {
            next: Mutex::new(Ok(observations)),
        }
    }

    fn set_ok(&self, observations: BTreeMap<String, ReplicationObservation>) {
        *self.next.lock().unwrap() = Ok(observations);
    }

    fn set_err(&self, message: &str) {
        *self.next.lock().unwrap() = Err(message.to_string());
    }
}

impl ReplicationProbe for FakeProbe {
    fn probe(
        &self,
        _now: NaiveDateTime,
    ) -> Result<BTreeMap<String, ReplicationObservation>, HostedReplicationError> {
        match &*self.next.lock().unwrap() {
            Ok(map) => Ok(map.clone()),
            Err(message) => Err(HostedReplicationError::ProbeFailed(message.clone())),
        }
    }
}

async fn send(app: &Router, request: Request<Body>) -> (StatusCode, Value, Option<String>) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let cookie = response.headers().get(header::SET_COOKIE).map(|value| {
        value
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string()
    });
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let json = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body).unwrap()
    };
    (status, json, cookie)
}

async fn sign_in(app: &Router, user_id: &str) -> String {
    let request = Request::builder()
        .method(Method::POST)
        .uri("/api/session")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({ "user_id": user_id }).to_string()))
        .unwrap();
    let (status, _, cookie) = send(app, request).await;
    assert_eq!(status, StatusCode::OK);
    cookie.unwrap()
}

fn get_with_cookie(uri: &str, cookie: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder().method(Method::GET).uri(uri);
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    builder.body(Body::empty()).unwrap()
}

#[test]
fn adding_a_practice_file_updates_litestream_config_with_isolated_kms_paths_and_keeps_builtin_snapshots_running()
 {
    let work = crate::common::unique_temp_dir("hosted_litestream_sync");
    let data_dir = work.join("practices");
    fs::create_dir_all(&data_dir).unwrap();

    let alpha_path = data_dir.join("prac-alpha.sqlite");
    create_practice_db(&alpha_path, "prac-alpha", "Alpha Dental");
    fs::write(data_dir.join("prac-alpha.sqlite-wal"), b"wal-bytes").unwrap();
    fs::write(data_dir.join("prac-alpha.sqlite-shm"), b"shm-bytes").unwrap();
    fs::write(data_dir.join("prac-alpha.sqlite.lock"), b"").unwrap();
    fs::write(data_dir.join("prac-alpha.sqlite.admin"), b"12345\nabc").unwrap();
    fs::write(data_dir.join("prac-alpha.sqlite.partial"), b"partial").unwrap();
    fs::write(data_dir.join("prac-alpha.sqlite.failed"), b"failed").unwrap();
    fs::write(
        data_dir.join("prac-alpha.sqlite.replaced-20261126T120000Z"),
        b"replaced",
    )
    .unwrap();
    fs::write(
        data_dir.join("prac-alpha-20261126T120000Z.sqlite"),
        b"snapshot-copy",
    )
    .unwrap();

    let config =
        HostedLitestreamConfig::new(data_dir.clone(), TEST_BUCKET, TEST_REGION, TEST_KMS_KEY);
    let yaml_path = work.join("etc").join("litestream.yml");

    let first = sync_litestream_config(&config, &yaml_path).unwrap();
    assert!(first.changed);
    assert_eq!(first.practice_ids, vec!["prac-alpha".to_string()]);

    let yaml_first = fs::read_to_string(&yaml_path).unwrap();
    let canonical_alpha = fs::canonicalize(&alpha_path).unwrap();
    let expected_first = [
        "addr: 127.0.0.1:9090",
        "dbs:",
        &format!("  - path: {}", canonical_alpha.display()),
        "    replicas:",
        "      - type: s3",
        &format!("        bucket: {TEST_BUCKET}"),
        "        path: practices/prac-alpha/db",
        &format!("        region: {TEST_REGION}"),
        "        sync-interval: 1s",
        "        server-side-encryption: aws:kms",
        &format!("        kms-key-id: {TEST_KMS_KEY}"),
        "",
    ]
    .join("\n");
    assert_eq!(yaml_first, expected_first);

    let unchanged = sync_litestream_config(&config, &yaml_path).unwrap();
    assert!(!unchanged.changed);
    assert_eq!(unchanged.practice_ids, vec!["prac-alpha".to_string()]);

    let beta_path = data_dir.join("prac-beta.sqlite");
    create_practice_db(&beta_path, "prac-beta", "Beta Dental");

    let second = sync_litestream_config(&config, &yaml_path).unwrap();
    assert!(second.changed);
    assert_eq!(
        second.practice_ids,
        vec!["prac-alpha".to_string(), "prac-beta".to_string()]
    );

    let yaml_second = fs::read_to_string(&yaml_path).unwrap();
    let canonical_beta = fs::canonicalize(&beta_path).unwrap();
    assert!(yaml_second.contains(&format!("path: {}", canonical_alpha.display())));
    assert!(yaml_second.contains("path: practices/prac-alpha/db"));
    assert!(yaml_second.contains(&format!("path: {}", canonical_beta.display())));
    assert!(yaml_second.contains("path: practices/prac-beta/db"));
    assert_eq!(
        yaml_second
            .matches("server-side-encryption: aws:kms")
            .count(),
        2
    );
    assert_eq!(
        yaml_second
            .matches(&format!("kms-key-id: {TEST_KMS_KEY}"))
            .count(),
        2
    );
    assert!(!yaml_second.contains("-wal"));
    assert!(!yaml_second.contains("-shm"));
    assert!(!yaml_second.contains("20261126T120000Z"));

    let snapshots_dir = data_dir.join("snapshots");
    let mut scheduler = Scheduler::new(
        alpha_path.clone(),
        SnapshotSchedule {
            directory: snapshots_dir.clone(),
            interval: Duration::from_secs(3600),
            keep: NonZeroUsize::new(72).unwrap(),
        },
    );
    let attempt = scheduler
        .tick(fixed_utc(2026, 11, 26, 14, 0, 0))
        .expect("initial built-in snapshot is immediately due");
    let snapshot_file = attempt.copy.unwrap();
    assert!(snapshot_file.exists());
    assert!(attempt.retention.is_ok());
    check_pitr_database(&snapshot_file).unwrap();

    let after_snapshot = sync_litestream_config(&config, &yaml_path).unwrap();
    assert!(!after_snapshot.changed);
    assert_eq!(
        after_snapshot.practice_ids,
        vec!["prac-alpha".to_string(), "prac-beta".to_string()]
    );

    let cli_yaml = work.join("cli-litestream.yml");
    let cli_first = run_admin(&[
        "hosted",
        "litestream-config",
        "--data-dir",
        data_dir.to_str().unwrap(),
        "--bucket",
        TEST_BUCKET,
        "--region",
        TEST_REGION,
        "--kms-key",
        TEST_KMS_KEY,
        "--out",
        cli_yaml.to_str().unwrap(),
    ]);
    assert!(
        cli_first.status.success(),
        "{}",
        String::from_utf8_lossy(&cli_first.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&cli_first.stdout).trim(),
        format!(
            "wrote {} (2 practices: prac-alpha, prac-beta)",
            cli_yaml.display()
        )
    );
    assert_eq!(fs::read_to_string(&cli_yaml).unwrap(), yaml_second);

    let cli_second = run_admin(&[
        "hosted",
        "litestream-config",
        "--data-dir",
        data_dir.to_str().unwrap(),
        "--bucket",
        TEST_BUCKET,
        "--region",
        TEST_REGION,
        "--kms-key",
        TEST_KMS_KEY,
        "--out",
        cli_yaml.to_str().unwrap(),
    ]);
    assert!(cli_second.status.success());
    assert_eq!(
        String::from_utf8_lossy(&cli_second.stdout).trim(),
        format!(
            "unchanged {} (2 practices: prac-alpha, prac-beta)",
            cli_yaml.display()
        )
    );

    let parsed = admin::parse(
        [
            "hosted",
            "litestream-config",
            "--data-dir",
            "/data",
            "--bucket",
            TEST_BUCKET,
            "--region",
            TEST_REGION,
            "--kms-key",
            TEST_KMS_KEY,
            "--out",
            "/etc/litestream.yml",
        ]
        .into_iter()
        .map(String::from),
    )
    .unwrap();
    assert!(!parsed.needs_password());
    assert!(!parsed.is_write());
    assert_eq!(
        parsed,
        Command::HostedLitestreamConfig {
            data_dir: PathBuf::from("/data"),
            bucket: TEST_BUCKET.to_string(),
            region: TEST_REGION.to_string(),
            kms_key: TEST_KMS_KEY.to_string(),
            out: PathBuf::from("/etc/litestream.yml"),
            sync_interval_secs: 1,
        }
    );
    assert_eq!(
        admin::parse(
            ["hosted", "litestream-config", "--data-dir", "/data"]
                .into_iter()
                .map(String::from)
        ),
        Err(AdminError::MissingArgument("--bucket"))
    );
}

#[test]
fn discover_practice_databases_rejects_unsafe_filenames_and_escaping_symlinks() {
    for bad_name in ["bad..name.sqlite", "bad name.sqlite", "prac.extra.sqlite"] {
        let dir = crate::common::unique_temp_dir("hosted_unsafe_name");
        fs::write(dir.join(bad_name), b"not-allowed").unwrap();
        let err = discover_practice_databases(&dir).unwrap_err();
        assert!(
            matches!(err, HostedReplicationError::UnsafePracticeId { ref file_name } if file_name == bad_name),
            "expected UnsafePracticeId for {bad_name}, got {err:?}"
        );
    }

    #[cfg(unix)]
    {
        let root = crate::common::unique_temp_dir("hosted_symlink_escape");
        let data_dir = root.join("practices");
        let outside_dir = root.join("outside");
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(&outside_dir).unwrap();
        let outside_db = outside_dir.join("secret.sqlite");
        create_practice_db(&outside_db, "secret", "Outside Practice");
        std::os::unix::fs::symlink(&outside_db, data_dir.join("escaped.sqlite")).unwrap();

        let err = discover_practice_databases(&data_dir).unwrap_err();
        assert!(
            matches!(err, HostedReplicationError::PathTraversal { .. }),
            "expected PathTraversal, got {err:?}"
        );
    }

    let empty_dir = crate::common::unique_temp_dir("hosted_empty_dir");
    let config = HostedLitestreamConfig::new(
        empty_dir.to_path_buf(),
        TEST_BUCKET,
        TEST_REGION,
        TEST_KMS_KEY,
    );
    let yaml = render_litestream_yaml(&config, &[]);
    assert_eq!(yaml, "addr: 127.0.0.1:9090\ndbs: []\n");

    let special_cases = [
        (
            "spaces-and-colons",
            "/var/lib/my practices/prac-1.sqlite",
            "bucket with space",
            "us: west",
            "key#with\"quote\\slash",
            "\"/var/lib/my practices/prac-1.sqlite\"",
            "\"bucket with space\"",
            "\"us: west\"",
            "\"key#with\\\"quote\\\\slash\"",
        ),
        (
            "yaml-keywords",
            "/data/true.sqlite",
            "true",
            "null",
            "yes",
            "/data/true.sqlite",
            "\"true\"",
            "\"null\"",
            "\"yes\"",
        ),
        (
            "decimal-and-hex",
            "/data/prac-num.sqlite",
            "12345",
            "0x10",
            "1.5",
            "/data/prac-num.sqlite",
            "\"12345\"",
            "\"0x10\"",
            "\"1.5\"",
        ),
        (
            "octal-and-special-floats",
            "/data/prac-float.sqlite",
            "0o755",
            ".inf",
            ".nan",
            "/data/prac-float.sqlite",
            "\"0o755\"",
            "\".inf\"",
            "\".nan\"",
        ),
        (
            "binary-and-signed-float",
            "/data/prac-bin.sqlite",
            "0b1010",
            "-.inf",
            "+42",
            "/data/prac-bin.sqlite",
            "\"0b1010\"",
            "\"-.inf\"",
            "\"+42\"",
        ),
    ];
    for (
        label,
        db_path,
        bucket,
        region,
        kms_key,
        expected_db,
        expected_bucket,
        expected_region,
        expected_kms,
    ) in special_cases
    {
        let cfg = HostedLitestreamConfig::new(empty_dir.to_path_buf(), bucket, region, kms_key);
        let dbs = [PracticeDatabase {
            practice_id: "prac-1".to_string(),
            db_path: PathBuf::from(db_path),
            s3_path: "practices/prac-1/db".to_string(),
        }];
        let rendered = render_litestream_yaml(&cfg, &dbs);
        assert!(
            rendered.contains(&format!("  - path: {expected_db}\n")),
            "{label}: {rendered}"
        );
        assert!(
            rendered.contains(&format!("        bucket: {expected_bucket}\n")),
            "{label}: {rendered}"
        );
        assert!(
            rendered.contains(&format!("        region: {expected_region}\n")),
            "{label}: {rendered}"
        );
        assert!(
            rendered.contains(&format!("        kms-key-id: {expected_kms}\n")),
            "{label}: {rendered}"
        );
    }
}

#[test]
fn replication_health_transitions_through_healthy_lagging_stopped_sync_error_missing_and_recovery()
{
    let work = crate::common::unique_temp_dir("hosted_health");
    let data_dir = work.join("practices");
    fs::create_dir_all(&data_dir).unwrap();
    create_practice_db(&data_dir.join("prac-alpha.sqlite"), "prac-alpha", "Alpha");
    create_practice_db(&data_dir.join("prac-beta.sqlite"), "prac-beta", "Beta");

    let config =
        HostedLitestreamConfig::new(data_dir.clone(), TEST_BUCKET, TEST_REGION, TEST_KMS_KEY);
    let practices = discover_practice_databases(&data_dir).unwrap();
    assert_eq!(practices.len(), 2);

    let now = utc(2026, 11, 26, 15, 0, 0);
    let alpha_sync_ts = now.and_utc().timestamp() - 5;
    let beta_sync_ts = now.and_utc().timestamp() - 45;
    let prom_text = format!(
        "# HELP litestream_txid Current txid\n\
         # TYPE litestream_txid gauge\n\
         go_goroutines 18\n\
         litestream_txid{{db=\"/var/lib/prakari/practices/prac-alpha.sqlite\"}} 42\n\
         litestream_shadow_wal_size{{db=\"/var/lib/prakari/practices/prac-alpha.sqlite\"}} 8192\n\
         litestream_sync_count{{db=\"/var/lib/prakari/practices/prac-alpha.sqlite\",replica=\"s3\"}} 10\n\
         litestream_sync_error_count{{db=\"/var/lib/prakari/practices/prac-alpha.sqlite\",replica=\"s3\"}} 0\n\
         litestream_last_sync_timestamp_seconds{{db=\"/var/lib/prakari/practices/prac-alpha.sqlite\",replica=\"s3\"}} {alpha_sync_ts}\n\
         litestream_txid{{db=\"/var/lib/prakari/practices/prac-beta.sqlite\"}} 99\n\
         litestream_shadow_wal_size{{db=\"/var/lib/prakari/practices/prac-beta.sqlite\"}} 16384\n\
         litestream_sync_count{{db=\"/var/lib/prakari/practices/prac-beta.sqlite\",replica=\"s3\"}} 20\n\
         litestream_sync_error_count{{db=\"/var/lib/prakari/practices/prac-beta.sqlite\",replica=\"s3\"}} 0\n\
         litestream_last_sync_timestamp_seconds{{db=\"/var/lib/prakari/practices/prac-beta.sqlite\",replica=\"s3\"}} {beta_sync_ts}\n"
    );

    let parsed = parse_litestream_metrics(&prom_text).unwrap();
    assert_eq!(parsed["prac-alpha"].txid, Some(42));
    assert_eq!(parsed["prac-alpha"].shadow_wal_size_bytes, Some(8192));
    assert_eq!(parsed["prac-alpha"].sync_count, Some(10));
    assert_eq!(parsed["prac-alpha"].sync_error_count, Some(0));
    assert_eq!(
        parsed["prac-alpha"].last_sync_at,
        Some(utc(2026, 11, 26, 14, 59, 55))
    );
    assert_eq!(
        parsed["prac-beta"].last_sync_at,
        Some(utc(2026, 11, 26, 14, 59, 15))
    );

    let metrics_file = work.join("metrics.prom");
    fs::write(&metrics_file, &prom_text).unwrap();
    let file_probe = MetricsFileProbe::new(metrics_file.clone());
    let monitor = HostedReplicationMonitor::new(config.clone());

    let report_lagging = monitor.poll(&file_probe, now).unwrap();
    assert_eq!(
        report_lagging.overall_status,
        OverallReplicationStatus::Lagging
    );
    assert_eq!(report_lagging.practices[0].practice_id, "prac-alpha");
    assert_eq!(report_lagging.practices[0].state, ReplicationState::Healthy);
    assert_eq!(report_lagging.practices[0].lag_seconds, Some(5));
    assert_eq!(report_lagging.practices[1].practice_id, "prac-beta");
    assert_eq!(
        report_lagging.practices[1].state,
        ReplicationState::Lagging { lag_seconds: 45 }
    );
    assert_eq!(report_lagging.alerts.len(), 1);
    assert_eq!(report_lagging.alerts[0].practice_id, "prac-beta");
    assert_eq!(report_lagging.alerts[0].severity, AlertSeverity::Warning);
    assert_eq!(report_lagging.alerts[0].lag_seconds, Some(45));
    assert_eq!(
        report_lagging.alerts[0].message,
        "Replication for practice prac-beta is lagging by 45 seconds (warning threshold 30s)."
    );

    let boundary_30 = utc(2026, 11, 26, 15, 0, 25);
    let boundary_obs = BTreeMap::from([
        (
            "prac-alpha".to_string(),
            ReplicationObservation {
                practice_id: "prac-alpha".to_string(),
                last_sync_at: Some(utc(2026, 11, 26, 14, 59, 55)),
                txid: Some(42),
                shadow_wal_size_bytes: Some(0),
                sync_count: 10,
                sync_error_count: 0,
                sync_error_increased_without_sync: false,
                probe_error: None,
            },
        ),
        (
            "prac-beta".to_string(),
            ReplicationObservation {
                practice_id: "prac-beta".to_string(),
                last_sync_at: Some(utc(2026, 11, 26, 14, 58, 25)),
                txid: Some(99),
                shadow_wal_size_bytes: Some(0),
                sync_count: 20,
                sync_error_count: 0,
                sync_error_increased_without_sync: false,
                probe_error: None,
            },
        ),
    ]);
    let boundary_report =
        evaluate_replication_health(&practices, &boundary_obs, boundary_30, 30, 120);
    assert_eq!(
        boundary_report.practices[0].state,
        ReplicationState::Healthy
    );
    assert_eq!(
        boundary_report.practices[1].state,
        ReplicationState::Lagging { lag_seconds: 120 }
    );

    let now_stopped = utc(2026, 11, 26, 15, 2, 15);
    let stopped_prom = format!(
        "litestream_sync_count{{db=\"/var/lib/prakari/practices/prac-alpha.sqlite\"}} 15\n\
         litestream_sync_error_count{{db=\"/var/lib/prakari/practices/prac-alpha.sqlite\"}} 0\n\
         litestream_last_sync_timestamp_seconds{{db=\"/var/lib/prakari/practices/prac-alpha.sqlite\"}} {}\n\
         litestream_sync_count{{db=\"/var/lib/prakari/practices/prac-beta.sqlite\"}} 20\n\
         litestream_sync_error_count{{db=\"/var/lib/prakari/practices/prac-beta.sqlite\"}} 0\n\
         litestream_last_sync_timestamp_seconds{{db=\"/var/lib/prakari/practices/prac-beta.sqlite\"}} {}\n",
        now_stopped.and_utc().timestamp() - 5,
        now_stopped.and_utc().timestamp() - 180,
    );
    fs::write(&metrics_file, &stopped_prom).unwrap();
    let report_stopped = monitor.poll(&file_probe, now_stopped).unwrap();
    assert_eq!(
        report_stopped.overall_status,
        OverallReplicationStatus::Stopped
    );
    assert_eq!(report_stopped.practices[0].state, ReplicationState::Healthy);
    assert_eq!(
        report_stopped.practices[1].state,
        ReplicationState::Stopped {
            lag_seconds: Some(180),
            reason: "Replication lag (180s) exceeded the stopped threshold (120s).".to_string(),
        }
    );
    assert_eq!(report_stopped.alerts.len(), 1);
    assert_eq!(report_stopped.alerts[0].severity, AlertSeverity::Critical);
    assert_eq!(report_stopped.alerts[0].practice_id, "prac-beta");
    assert_eq!(report_stopped.alerts[0].lag_seconds, Some(180));

    let now_sync_err = utc(2026, 11, 26, 15, 2, 20);
    let err_prom = format!(
        "litestream_sync_count{{db=\"/var/lib/prakari/practices/prac-alpha.sqlite\"}} 15\n\
         litestream_sync_error_count{{db=\"/var/lib/prakari/practices/prac-alpha.sqlite\"}} 2\n\
         litestream_last_sync_timestamp_seconds{{db=\"/var/lib/prakari/practices/prac-alpha.sqlite\"}} {}\n\
         litestream_sync_count{{db=\"/var/lib/prakari/practices/prac-beta.sqlite\"}} 21\n\
         litestream_sync_error_count{{db=\"/var/lib/prakari/practices/prac-beta.sqlite\"}} 0\n\
         litestream_last_sync_timestamp_seconds{{db=\"/var/lib/prakari/practices/prac-beta.sqlite\"}} {}\n",
        now_sync_err.and_utc().timestamp() - 5,
        now_sync_err.and_utc().timestamp() - 2,
    );
    fs::write(&metrics_file, &err_prom).unwrap();
    let report_err = monitor.poll(&file_probe, now_sync_err).unwrap();
    assert_eq!(report_err.overall_status, OverallReplicationStatus::Stopped);
    assert_eq!(
        report_err.practices[0].state,
        ReplicationState::Stopped {
            lag_seconds: Some(5),
            reason: "Litestream sync errors increased without a subsequent successful sync."
                .to_string(),
        }
    );
    assert_eq!(report_err.practices[1].state, ReplicationState::Healthy);
    assert_eq!(report_err.alerts.len(), 1);
    assert_eq!(report_err.alerts[0].practice_id, "prac-alpha");
    assert_eq!(report_err.alerts[0].severity, AlertSeverity::Critical);

    let report_still_err = monitor
        .poll(&file_probe, utc(2026, 11, 26, 15, 2, 25))
        .unwrap();
    assert_eq!(
        report_still_err.overall_status,
        OverallReplicationStatus::Stopped
    );
    assert_eq!(report_still_err.alerts[0].practice_id, "prac-alpha");

    let now_recovered = utc(2026, 11, 26, 15, 2, 30);
    let recovered_prom = format!(
        "litestream_sync_count{{db=\"/var/lib/prakari/practices/prac-alpha.sqlite\"}} 16\n\
         litestream_sync_error_count{{db=\"/var/lib/prakari/practices/prac-alpha.sqlite\"}} 2\n\
         litestream_last_sync_timestamp_seconds{{db=\"/var/lib/prakari/practices/prac-alpha.sqlite\"}} {}\n\
         litestream_sync_count{{db=\"/var/lib/prakari/practices/prac-beta.sqlite\"}} 22\n\
         litestream_sync_error_count{{db=\"/var/lib/prakari/practices/prac-beta.sqlite\"}} 0\n\
         litestream_last_sync_timestamp_seconds{{db=\"/var/lib/prakari/practices/prac-beta.sqlite\"}} {}\n",
        now_recovered.and_utc().timestamp() - 3,
        now_recovered.and_utc().timestamp() - 2,
    );
    fs::write(&metrics_file, &recovered_prom).unwrap();
    let report_recovered = monitor.poll(&file_probe, now_recovered).unwrap();
    assert_eq!(
        report_recovered.overall_status,
        OverallReplicationStatus::Healthy
    );
    assert!(report_recovered.alerts.is_empty());
    assert_eq!(
        report_recovered.practices[0].state,
        ReplicationState::Healthy
    );
    assert_eq!(
        report_recovered.practices[1].state,
        ReplicationState::Healthy
    );

    let missing_beta_prom = format!(
        "litestream_sync_count{{db=\"/var/lib/prakari/practices/prac-alpha.sqlite\"}} 17\n\
         litestream_sync_error_count{{db=\"/var/lib/prakari/practices/prac-alpha.sqlite\"}} 2\n\
         litestream_last_sync_timestamp_seconds{{db=\"/var/lib/prakari/practices/prac-alpha.sqlite\"}} {}\n",
        now_recovered.and_utc().timestamp() - 1,
    );
    fs::write(&metrics_file, &missing_beta_prom).unwrap();
    let report_missing = monitor.poll(&file_probe, now_recovered).unwrap();
    assert_eq!(
        report_missing.overall_status,
        OverallReplicationStatus::Stopped
    );
    assert_eq!(report_missing.practices[0].state, ReplicationState::Healthy);
    assert_eq!(
        report_missing.practices[1].state,
        ReplicationState::Stopped {
            lag_seconds: None,
            reason: "No replication metrics reported for this practice.".to_string(),
        }
    );
    assert_eq!(report_missing.alerts.len(), 1);
    assert_eq!(report_missing.alerts[0].practice_id, "prac-beta");
    assert_eq!(report_missing.alerts[0].severity, AlertSeverity::Critical);

    let fake_probe = FakeProbe::returning(BTreeMap::new());
    fake_probe.set_err("connection refused on 127.0.0.1:9090");
    let report_down = monitor.poll(&fake_probe, now_recovered).unwrap();
    assert_eq!(
        report_down.overall_status,
        OverallReplicationStatus::Stopped
    );
    assert_eq!(report_down.alerts.len(), 2);
    assert!(report_down.alerts.iter().all(|alert| {
        alert.severity == AlertSeverity::Critical
            && alert
                .message
                .contains("connection refused on 127.0.0.1:9090")
    }));

    let empty_data_dir = work.join("empty_practices");
    fs::create_dir_all(&empty_data_dir).unwrap();
    let empty_config =
        HostedLitestreamConfig::new(empty_data_dir, TEST_BUCKET, TEST_REGION, TEST_KMS_KEY);
    let empty_monitor = HostedReplicationMonitor::new(empty_config);
    let empty_down = empty_monitor.poll(&fake_probe, now_recovered).unwrap();
    assert_eq!(empty_down.overall_status, OverallReplicationStatus::Stopped);
    assert!(empty_down.practices.is_empty());
    assert_eq!(empty_down.alerts.len(), 1);
    assert_eq!(empty_down.alerts[0].practice_id, "*");
    assert_eq!(empty_down.alerts[0].severity, AlertSeverity::Critical);
    assert!(
        empty_down.alerts[0]
            .message
            .contains("connection refused on 127.0.0.1:9090")
    );

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let body = recovered_prom.clone();
    let server = thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 512];
            let _ = stream.read(&mut buf);
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(response.as_bytes());
        }
    });
    let http_probe = HttpMetricsProbe::new(addr, "/metrics");
    let http_obs = http_probe.probe(now_recovered).unwrap();
    server.join().unwrap();
    assert_eq!(http_obs["prac-alpha"].sync_count, 16);
    assert_eq!(http_obs["prac-beta"].sync_count, 22);
    assert_eq!(
        http_obs["prac-alpha"].last_sync_at,
        Some(utc(2026, 11, 26, 15, 2, 27))
    );
}

#[test]
fn check_pitr_verifies_restored_t1_database_with_balanced_journal_and_refuses_corrupt_or_unbalanced_files()
 {
    let work = crate::common::unique_temp_dir("hosted_pitr");
    let live_db = work.join("prac-pitr.sqlite");
    seed_balanced_journal_db(&live_db, "E-T1", 15_000);

    let restored_t1 = work.join("prac-pitr-t1.sqlite");
    backup::backup(&live_db, &restored_t1, fixed_utc(2026, 11, 26, 12, 5, 0)).unwrap();

    append_balanced_journal_entry(&live_db, "E-T2", 25_000);

    let live_entries: i64 = Db::open(&live_db, Clock::System)
        .unwrap()
        .conn()
        .query_row("SELECT COUNT(*) FROM journal_entry", [], |row| row.get(0))
        .unwrap();
    assert_eq!(live_entries, 2);

    let bytes_before = fs::read(&restored_t1).unwrap();
    let ok_output = run_admin(&[
        "hosted",
        "check-pitr",
        "--db",
        restored_t1.to_str().unwrap(),
    ]);
    assert!(
        ok_output.status.success(),
        "{}",
        String::from_utf8_lossy(&ok_output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&ok_output.stdout).trim(),
        format!(
            "ok: {} passed integrity_check and balanced-journal check",
            restored_t1.display()
        )
    );
    assert_eq!(fs::read(&restored_t1).unwrap(), bytes_before);

    let restored_conn = Db::open(&restored_t1, Clock::System).unwrap();
    let restored_name: String = restored_conn
        .conn()
        .query_row("SELECT name FROM practice WHERE id = 'PRAC-1'", [], |row| {
            row.get(0)
        })
        .unwrap();
    let restored_entries: Vec<String> = restored_conn
        .conn()
        .prepare("SELECT id FROM journal_entry ORDER BY id")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(restored_name, "T1 Dental");
    assert_eq!(restored_entries, vec!["E-T1".to_string()]);
    drop(restored_conn);

    let corrupt_path = work.join("corrupt.sqlite");
    fs::write(&corrupt_path, b"this is not a valid sqlite database file").unwrap();
    let corrupt_output = run_admin(&[
        "hosted",
        "check-pitr",
        "--db",
        corrupt_path.to_str().unwrap(),
    ]);
    assert!(!corrupt_output.status.success());
    let corrupt_err = String::from_utf8_lossy(&corrupt_output.stderr);
    assert!(
        corrupt_err.contains("failed PITR check"),
        "unexpected stderr: {corrupt_err}"
    );

    let unbalanced_path = work.join("unbalanced.sqlite");
    fs::copy(&restored_t1, &unbalanced_path).unwrap();
    Db::open(&unbalanced_path, Clock::System)
        .unwrap()
        .conn()
        .execute_batch(
            "PRAGMA foreign_keys = OFF;
             INSERT INTO journal_entry (id, practice_id, occurred_on, entered_at, entered_by, line_count, command_id)
               VALUES ('E-BAD', 'PRAC-1', '2026-11-26', '2026-11-26T12:10:00.000Z', 'U1', 2, 'CMD-BAD');
             INSERT INTO journal_line (entry_id, account_id, office_id, debit_cents, credit_cents)
               VALUES ('E-BAD', 'ACC-AR', 'OFF-1', 9900, 0);",
        )
        .unwrap();
    let unbalanced_output = run_admin(&[
        "hosted",
        "check-pitr",
        "--db",
        unbalanced_path.to_str().unwrap(),
    ]);
    assert!(!unbalanced_output.status.success());
    let unbalanced_err = String::from_utf8_lossy(&unbalanced_output.stderr);
    assert!(
        unbalanced_err.contains("unbalanced journal entries") && unbalanced_err.contains("E-BAD"),
        "unexpected stderr: {unbalanced_err}"
    );

    let empty_path = work.join("empty.sqlite");
    fs::write(&empty_path, b"").unwrap();
    let empty_output = run_admin(&["hosted", "check-pitr", "--db", empty_path.to_str().unwrap()]);
    assert!(!empty_output.status.success());
    assert!(String::from_utf8_lossy(&empty_output.stderr).contains("database file is empty"));

    let missing_path = work.join("does-not-exist.sqlite");
    let missing_output = run_admin(&[
        "hosted",
        "check-pitr",
        "--db",
        missing_path.to_str().unwrap(),
    ]);
    assert!(!missing_output.status.success());
}

#[tokio::test]
async fn hosted_replication_status_route_enforces_security_admin_query_strictness_and_returns_exact_alerts()
 {
    let store = startup::every_day_demo_store().unwrap();
    let owner_id = store
        .call(|db| prakari::users::owner_user_id(db).unwrap().unwrap())
        .await
        .unwrap();

    let office_scoped_admin = "01JD0000000000000000008811";
    store
        .call(move |db| {
            db.conn()
                .execute(
                    "INSERT INTO user (id, name) VALUES (?1, 'Office Scoped Admin')",
                    [office_scoped_admin],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO user_role (id, user_id, role_id, office_id, effective_from) \
                     SELECT '01JD0000000000000000008812', ?1, id, ?2, '2020-01-01' FROM role WHERE template_key = 'own'",
                    [office_scoped_admin, DEMO_OFFICE_ID],
                )
                .unwrap();
        })
        .await
        .unwrap();

    let disabled_app = router(AppState::new(store.clone(), Mode::Demo), None);

    let (unauth_status, unauth_body, _) = send(
        &disabled_app,
        get_with_cookie("/api/hosted/replication-status", None),
    )
    .await;
    assert_eq!(unauth_status, StatusCode::UNAUTHORIZED);
    assert_eq!(unauth_body, json!({ "error": "unauthenticated" }));

    let front_desk_cookie = sign_in(&disabled_app, DEMO_USER_ID).await;
    let (fd_status, fd_body, _) = send(
        &disabled_app,
        get_with_cookie("/api/hosted/replication-status", Some(&front_desk_cookie)),
    )
    .await;
    assert_eq!(fd_status, StatusCode::FORBIDDEN);
    assert_eq!(fd_body, json!({ "error": "forbidden" }));

    let manager_cookie = sign_in(&disabled_app, DEMO_MANAGER_USER_ID).await;
    let (mgr_status, mgr_body, _) = send(
        &disabled_app,
        get_with_cookie("/api/hosted/replication-status", Some(&manager_cookie)),
    )
    .await;
    assert_eq!(mgr_status, StatusCode::FORBIDDEN);
    assert_eq!(mgr_body, json!({ "error": "forbidden" }));

    let scoped_cookie = sign_in(&disabled_app, office_scoped_admin).await;
    let (scoped_status, scoped_body, _) = send(
        &disabled_app,
        get_with_cookie("/api/hosted/replication-status", Some(&scoped_cookie)),
    )
    .await;
    assert_eq!(scoped_status, StatusCode::FORBIDDEN);
    assert_eq!(scoped_body, json!({ "error": "forbidden" }));

    #[derive(Debug, PartialEq, Eq)]
    struct DeniedAuditRow {
        user_id: String,
        action: String,
        outcome: String,
        permission: Option<String>,
        patient_id: Option<String>,
    }

    let denied_rows: Vec<DeniedAuditRow> = store
        .call(|db| {
            db.conn()
                .prepare(
                    "SELECT user_id, action, outcome, permission, patient_id \
                     FROM audit_event \
                     WHERE action = 'hosted_replication_status' \
                     ORDER BY position",
                )
                .unwrap()
                .query_map([], |row| {
                    Ok(DeniedAuditRow {
                        user_id: row.get(0)?,
                        action: row.get(1)?,
                        outcome: row.get(2)?,
                        permission: row.get(3)?,
                        patient_id: row.get(4)?,
                    })
                })
                .unwrap()
                .map(Result::unwrap)
                .collect()
        })
        .await
        .unwrap();
    assert_eq!(
        denied_rows,
        vec![
            DeniedAuditRow {
                user_id: DEMO_USER_ID.to_string(),
                action: "hosted_replication_status".to_string(),
                outcome: "denied".to_string(),
                permission: Some("security.admin".to_string()),
                patient_id: None,
            },
            DeniedAuditRow {
                user_id: DEMO_MANAGER_USER_ID.to_string(),
                action: "hosted_replication_status".to_string(),
                outcome: "denied".to_string(),
                permission: Some("security.admin".to_string()),
                patient_id: None,
            },
            DeniedAuditRow {
                user_id: office_scoped_admin.to_string(),
                action: "hosted_replication_status".to_string(),
                outcome: "denied".to_string(),
                permission: Some("security.admin".to_string()),
                patient_id: None,
            },
        ]
    );

    let owner_cookie = sign_in(&disabled_app, &owner_id).await;
    let (query_status, query_body, _) = send(
        &disabled_app,
        get_with_cookie("/api/hosted/replication-status?x=1", Some(&owner_cookie)),
    )
    .await;
    assert_eq!(query_status, StatusCode::BAD_REQUEST);
    assert_eq!(query_body, json!({ "error": "malformed_body" }));

    let (disabled_status, disabled_body, _) = send(
        &disabled_app,
        get_with_cookie("/api/hosted/replication-status", Some(&owner_cookie)),
    )
    .await;
    assert_eq!(disabled_status, StatusCode::OK);
    assert_eq!(
        disabled_body,
        json!({
            "enabled": false,
            "overall_status": "disabled",
            "practices": [],
            "alerts": []
        })
    );

    let work = crate::common::unique_temp_dir("hosted_http_status");
    let data_dir = work.join("practices");
    fs::create_dir_all(&data_dir).unwrap();
    create_practice_db(&data_dir.join("prac-alpha.sqlite"), "prac-alpha", "Alpha");
    create_practice_db(&data_dir.join("prac-beta.sqlite"), "prac-beta", "Beta");

    let config =
        HostedLitestreamConfig::new(data_dir.clone(), TEST_BUCKET, TEST_REGION, TEST_KMS_KEY);
    let monitor = HostedReplicationMonitor::new(config);
    let now = utc(2026, 11, 26, 16, 0, 0);
    let probe = Arc::new(FakeProbe::returning(BTreeMap::from([
        (
            "prac-alpha".to_string(),
            ReplicationObservation {
                practice_id: "prac-alpha".to_string(),
                last_sync_at: Some(utc(2026, 11, 26, 15, 59, 55)),
                txid: Some(77),
                shadow_wal_size_bytes: Some(4096),
                sync_count: 100,
                sync_error_count: 0,
                sync_error_increased_without_sync: false,
                probe_error: None,
            },
        ),
        (
            "prac-beta".to_string(),
            ReplicationObservation {
                practice_id: "prac-beta".to_string(),
                last_sync_at: Some(utc(2026, 11, 26, 15, 57, 0)),
                txid: Some(88),
                shadow_wal_size_bytes: Some(65536),
                sync_count: 50,
                sync_error_count: 1,
                sync_error_increased_without_sync: false,
                probe_error: None,
            },
        ),
    ])));
    monitor.poll(probe.as_ref(), now).unwrap();

    let hosted_app = router(
        AppState::new(store.clone(), Mode::Demo).with_hosted_replication(monitor.clone()),
        None,
    );
    let hosted_owner_cookie = sign_in(&hosted_app, &owner_id).await;
    let (ok_status, ok_body, _) = send(
        &hosted_app,
        get_with_cookie("/api/hosted/replication-status", Some(&hosted_owner_cookie)),
    )
    .await;
    assert_eq!(ok_status, StatusCode::OK);
    assert_eq!(
        ok_body,
        json!({
            "enabled": true,
            "overall_status": "stopped",
            "practices": [
                {
                    "practice_id": "prac-alpha",
                    "s3_path": "practices/prac-alpha/db",
                    "state": "healthy",
                    "lag_seconds": 5,
                    "last_sync_at": "2026-11-26T15:59:55.000Z",
                    "txid": 77,
                    "shadow_wal_size_bytes": 4096,
                    "sync_count": 100,
                    "sync_error_count": 0,
                    "reason": null
                },
                {
                    "practice_id": "prac-beta",
                    "s3_path": "practices/prac-beta/db",
                    "state": "stopped",
                    "lag_seconds": 180,
                    "last_sync_at": "2026-11-26T15:57:00.000Z",
                    "txid": 88,
                    "shadow_wal_size_bytes": 65536,
                    "sync_count": 50,
                    "sync_error_count": 1,
                    "reason": "Replication lag (180s) exceeded the stopped threshold (120s)."
                }
            ],
            "alerts": [
                {
                    "practice_id": "prac-beta",
                    "severity": "critical",
                    "state": "stopped",
                    "lag_seconds": 180,
                    "message": "Replication for practice prac-beta is stopped: Replication lag (180s) exceeded the stopped threshold (120s)."
                }
            ]
        })
    );

    probe.set_ok(BTreeMap::from([
        (
            "prac-alpha".to_string(),
            ReplicationObservation {
                practice_id: "prac-alpha".to_string(),
                last_sync_at: Some(utc(2026, 11, 26, 16, 0, 5)),
                txid: Some(78),
                shadow_wal_size_bytes: Some(0),
                sync_count: 101,
                sync_error_count: 0,
                sync_error_increased_without_sync: false,
                probe_error: None,
            },
        ),
        (
            "prac-beta".to_string(),
            ReplicationObservation {
                practice_id: "prac-beta".to_string(),
                last_sync_at: Some(utc(2026, 11, 26, 16, 0, 4)),
                txid: Some(90),
                shadow_wal_size_bytes: Some(0),
                sync_count: 51,
                sync_error_count: 1,
                sync_error_increased_without_sync: false,
                probe_error: None,
            },
        ),
    ]));
    monitor
        .poll(probe.as_ref(), utc(2026, 11, 26, 16, 0, 10))
        .unwrap();

    let (recovered_status, recovered_body, _) = send(
        &hosted_app,
        get_with_cookie("/api/hosted/replication-status", Some(&hosted_owner_cookie)),
    )
    .await;
    assert_eq!(recovered_status, StatusCode::OK);
    assert_eq!(recovered_body["enabled"], json!(true));
    assert_eq!(recovered_body["overall_status"], json!("healthy"));
    assert_eq!(recovered_body["alerts"], json!([]));
    assert_eq!(recovered_body["practices"][0]["state"], json!("healthy"));
    assert_eq!(recovered_body["practices"][1]["state"], json!("healthy"));
}
