use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command as ProcessCommand;

use api::admin::{self, AdminError, Command};
use chrono::{DateTime, FixedOffset};
use prakari::bundle_import::types::*;
use prakari::db::{Clock, Db};
use prakari::sha256::sha256_hex;

use crate::common::TempDir;

fn args(words: &[&str]) -> Vec<String> {
    words.iter().map(|w| (*w).to_string()).collect()
}

fn dir(name: &str) -> TempDir {
    crate::common::unique_temp_dir(&format!("api_bundle_import_{name}"))
}

fn write_minimal_bundle(root: &Path) {
    fs::create_dir_all(root).unwrap();
    let practice = PracticeFile {
        name: "CLI Dental".into(),
        timezone: "America/Denver".into(),
        buildings: vec![BuildingRow {
            source_id: "b1".into(),
            street: "100 Main St".into(),
            city: "Denver".into(),
            region: "CO".into(),
            postal_code: "80202".into(),
            timezone: "America/Denver".into(),
        }],
        offices: vec![OfficeRow {
            source_id: "o1".into(),
            building_source_id: "b1".into(),
            name: "Main".into(),
        }],
    };
    let practice_bytes = serde_json::to_vec_pretty(&practice).unwrap();
    fs::write(root.join(PRACTICE_FILE), &practice_bytes).unwrap();

    let patients_line = serde_json::to_string(&PatientRow {
        source_id: "p1".into(),
        first_name: "Ada".into(),
        last_name: "Lovelace".into(),
        preferred_name: None,
        birth_date: Some("1985-12-10".into()),
        sex: Some("female".into()),
        language: Some("en".into()),
        home_office_source_id: "o1".into(),
        provider_of_record_source_id: None,
        chart_number: Some("C-1".into()),
        additional_external_ids: vec![],
    })
    .unwrap()
        + "\n";
    fs::write(root.join(PATIENTS_FILE), patients_line.as_bytes()).unwrap();

    let mut files = BTreeMap::new();
    files.insert(
        PRACTICE_FILE.into(),
        ManifestFileEntry {
            sha256: sha256_hex(&practice_bytes),
            rows: 1,
        },
    );
    files.insert(
        PATIENTS_FILE.into(),
        ManifestFileEntry {
            sha256: sha256_hex(patients_line.as_bytes()),
            rows: 1,
        },
    );
    let manifest = BundleManifest {
        format_version: FORMAT_VERSION,
        source_system: "legacy_demo".into(),
        source_version: "1.2.3".into(),
        exported_at: "2020-01-01T00:00:00Z".into(),
        cutoff_on: Some("2020-01-01".into()),
        files,
    };
    fs::write(
        root.join(MANIFEST_FILE),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();
}

#[test]
fn parse_and_round_trip_import_command() {
    let parsed = admin::parse(args(&[
        "import",
        "--db",
        "/tmp/new.sqlite",
        "--from",
        "/tmp/bundle",
    ]))
    .unwrap();
    assert_eq!(
        parsed,
        Command::Import {
            database: PathBuf::from("/tmp/new.sqlite"),
            from: PathBuf::from("/tmp/bundle"),
            reconcile: false,
        }
    );
    assert!(!parsed.is_write());
    assert!(!parsed.needs_password());
    assert_eq!(admin::parse(parsed.to_arguments()).unwrap(), parsed);

    let with_reconcile = admin::parse(args(&[
        "import",
        "--db",
        "/tmp/new.sqlite",
        "--from",
        "/tmp/bundle",
        "--reconcile",
    ]))
    .unwrap();
    assert_eq!(
        with_reconcile,
        Command::Import {
            database: PathBuf::from("/tmp/new.sqlite"),
            from: PathBuf::from("/tmp/bundle"),
            reconcile: true,
        }
    );
    assert_eq!(
        admin::parse(with_reconcile.to_arguments()).unwrap(),
        with_reconcile
    );

    let reconcile_cmd = admin::parse(args(&[
        "reconcile",
        "--db",
        "/tmp/new.sqlite",
        "--from",
        "/tmp/bundle",
    ]))
    .unwrap();
    assert_eq!(
        reconcile_cmd,
        Command::Reconcile {
            database: PathBuf::from("/tmp/new.sqlite"),
            from: PathBuf::from("/tmp/bundle"),
        }
    );
    assert!(!reconcile_cmd.is_write());
    assert_eq!(
        admin::parse(reconcile_cmd.to_arguments()).unwrap(),
        reconcile_cmd
    );

    assert_eq!(
        admin::parse(args(&["import", "--db", "/tmp/new.sqlite"])),
        Err(AdminError::MissingArgument("--from"))
    );
    assert_eq!(
        admin::parse(args(&["import", "--from", "/tmp/bundle"])),
        Err(AdminError::MissingArgument("--db"))
    );
    assert_eq!(
        admin::parse(args(&[
            "import",
            "--db",
            "/tmp/new.sqlite",
            "--from",
            "/tmp/bundle",
            "--extra",
            "x",
        ])),
        Err(AdminError::UnknownArgument("--extra".into()))
    );
}

#[test]
fn admin_run_and_binary_import_bundle_and_refuse_existing_db() {
    let temp = dir("cli_e2e");
    let bundle_dir = temp.join("bundle");
    write_minimal_bundle(&bundle_dir);

    // 1. Run via admin::run_with_clock
    let db1 = temp.join("via_api.sqlite");
    let fixed: DateTime<FixedOffset> =
        DateTime::parse_from_rfc3339("2026-11-03T10:00:00-07:00").unwrap();
    let cmd = Command::Import {
        database: db1.clone(),
        from: bundle_dir.clone(),
        reconcile: false,
    };
    let output = admin::run(&cmd, "", Clock::Fixed(fixed)).unwrap();
    assert!(output.contains("source: legacy_demo 1.2.3"));
    assert!(output.contains("patients: 1"));
    // PHI-free CLI output: patient name must not appear on stdout
    assert!(!output.contains("Lovelace"));
    assert!(db1.exists());

    // 2. Run actual prakari-admin binary
    let db2 = temp.join("via_bin.sqlite");
    let proc_out = ProcessCommand::new(env!("CARGO_BIN_EXE_prakari-admin"))
        .args([
            "import",
            "--db",
            db2.to_str().unwrap(),
            "--from",
            bundle_dir.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        proc_out.status.success(),
        "prakari-admin import failed: {}",
        String::from_utf8_lossy(&proc_out.stderr)
    );
    let stdout = String::from_utf8_lossy(&proc_out.stdout);
    assert!(stdout.contains("source: legacy_demo 1.2.3"));
    assert!(stdout.contains("patients: 1"));
    assert!(!stdout.contains("Lovelace"));

    let db = Db::open_prakari(&db2, Clock::System).unwrap();
    let patient_count: i64 = db
        .conn()
        .query_row("SELECT COUNT(*) FROM patient", [], |r| r.get(0))
        .unwrap();
    assert_eq!(patient_count, 1);

    // 3. Re-running against existing DB refuses with non-zero exit
    let retry = ProcessCommand::new(env!("CARGO_BIN_EXE_prakari-admin"))
        .args([
            "import",
            "--db",
            db2.to_str().unwrap(),
            "--from",
            bundle_dir.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!retry.status.success());
    let stderr = String::from_utf8_lossy(&retry.stderr);
    assert!(stderr.contains("already exists"));

    let ok_reconcile = ProcessCommand::new(env!("CARGO_BIN_EXE_prakari-admin"))
        .args([
            "reconcile",
            "--db",
            db2.to_str().unwrap(),
            "--from",
            bundle_dir.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        ok_reconcile.status.success(),
        "prakari-admin reconcile failed: {}",
        String::from_utf8_lossy(&ok_reconcile.stderr)
    );
    let rec_stdout = String::from_utf8_lossy(&ok_reconcile.stdout);
    assert!(rec_stdout.contains("status: PASS"));
    assert!(rec_stdout.contains("net_ar_variance_cents: 0"));
    assert!(temp.join("via_bin.sqlite.reconciliation.md").is_file());
    assert!(temp.join("via_bin.sqlite.reconciliation.json").is_file());

    let v2_dir = temp.join("bundle_v2_mismatch");
    write_minimal_bundle(&v2_dir);
    let totals = prakari::bundle_import::ReconciliationTotalsFile {
        positive_ar_cents: 1,
        patient_credit_cents: 0,
        net_ar_cents: 1,
        open_claim_billed_cents: 0,
        counts: prakari::bundle_import::ReconciliationCounts {
            active_patients: 1,
            ..Default::default()
        },
        account_balances: vec![prakari::bundle_import::ExpectedAccountBalance {
            patient_source_id: "pat1".into(),
            balance_cents: 1,
        }],
        accounted_exceptions: std::collections::BTreeMap::new(),
    };
    let totals_bytes = serde_json::to_vec_pretty(&totals).unwrap();
    fs::write(
        v2_dir.join(prakari::bundle_import::RECONCILIATION_TOTALS_FILE),
        &totals_bytes,
    )
    .unwrap();
    let mut manifest: prakari::bundle_import::BundleManifest = serde_json::from_str(
        &fs::read_to_string(v2_dir.join(prakari::bundle_import::MANIFEST_FILE)).unwrap(),
    )
    .unwrap();
    manifest.format_version = prakari::bundle_import::FORMAT_VERSION_V2;
    manifest.files.insert(
        prakari::bundle_import::RECONCILIATION_TOTALS_FILE.to_string(),
        prakari::bundle_import::ManifestFileEntry {
            sha256: prakari::sha256::sha256_hex(&totals_bytes),
            rows: 1,
        },
    );
    fs::write(
        v2_dir.join(prakari::bundle_import::MANIFEST_FILE),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();

    let bad_reconcile = ProcessCommand::new(env!("CARGO_BIN_EXE_prakari-admin"))
        .args([
            "reconcile",
            "--db",
            db2.to_str().unwrap(),
            "--from",
            v2_dir.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!bad_reconcile.status.success());
    let bad_stderr = String::from_utf8_lossy(&bad_reconcile.stderr);
    assert!(bad_stderr.contains("status: FAIL"));
    assert!(bad_stderr.contains("net_ar_variance_cents: -1"));
}
