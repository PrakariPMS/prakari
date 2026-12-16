use std::collections::BTreeMap;
use std::fs;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use api::admin::{self, AdminError};
use api::managed_backup::bucket::{
    BucketCredential, BucketError, LocalDirectoryBucket, OperatorBucket, S3BucketConfig,
    S3CompatibleBucket, WriteOnlyBucket,
};
use api::managed_backup::images::{
    ImageBackupError, RusticWriteOnlyBackend, backup_images_offsite, image_repo_prefix,
    restore_images_offsite,
};
use api::managed_backup::keys::{
    KeyError, ManagedBackupKeys, default_rustic_meta_dir, init_or_rotate_keys_and_pdf,
};
use api::managed_backup::recovery_pdf::render_recovery_sheet_pdf;
use api::managed_backup::snapshot::{
    AGE_HEADER_PREFIX, SnapshotError, backup_database_offsite, decrypt_snapshot, encrypt_snapshot,
    restore_database_offsite,
};
use api::snapshots::{
    ManagedBackupWorker, run_managed_backup_after_snapshot, spawn_with_managed_backup,
};
use api::startup;
use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path as AxumPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::put;
use chrono::{DateTime, FixedOffset};
use prakari::backup::{Scheduler, SnapshotSchedule};
use prakari::db::{Clock, Db};
use prakari::migrations::STEPS;
use prakari::sha256::sha256_hex;
use qrcode::{Color, QrCode};
use rustic_core::{FileType, Id, WriteBackend};
use tokio::net::TcpListener;

use crate::common::{TempDir, unique_temp_dir};

const TEST_PRACTICE_ID: &str = "practice_alder_01";
const TEST_PRACTICE_NAME: &str = "Alder Creek (Main) Dental";
const SECRET_FIRST_NAME: &str = "Zephaniah";
const SECRET_LAST_NAME: &str = "Quattlebaum";
const SECRET_EMAIL: &str = "zephaniah.quattlebaum@secret.example";
const DEADLINE_SECS: u64 = 30;

fn fixed_time(iso: &str) -> DateTime<FixedOffset> {
    DateTime::parse_from_rfc3339(iso).unwrap()
}

fn dir(label: &str) -> TempDir {
    unique_temp_dir(&format!("managed_backup_{label}"))
}

fn text(path: &Path) -> &str {
    path.to_str().unwrap()
}

fn run_admin(words: &[&str]) -> Output {
    ProcessCommand::new(env!("CARGO_BIN_EXE_prakari-admin"))
        .args(words)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap()
}

fn seed_practice_db(path: &Path) {
    let db = Db::create_prakari_file(path, Clock::System).unwrap();
    db.conn()
        .execute_batch(&format!(
            "INSERT INTO practice (id, name, timezone)
                VALUES ('{TEST_PRACTICE_ID}', '{TEST_PRACTICE_NAME}', 'America/Denver');
             INSERT INTO building (id, street, city, region, postal_code, timezone)
                VALUES ('BLD1', '100 Main St', 'Denver', 'CO', '80202', 'America/Denver');
             INSERT INTO office (id, practice_id, building_id, name)
                VALUES ('OFF1', '{TEST_PRACTICE_ID}', 'BLD1', 'Denver');
             INSERT INTO person (id, first_name, last_name, birth_date, email)
                VALUES ('PER1', '{SECRET_FIRST_NAME}', '{SECRET_LAST_NAME}', '1979-04-17', '{SECRET_EMAIL}');"
        ))
        .unwrap();
}

fn seed_image_share(share_dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut expected = BTreeMap::new();
    expected.insert(
        "QuattlebaumZephaniah/panoramic-xray-01.png".to_string(),
        b"\x89PNG\r\n\x1a\nSECRET-PANORAMIC-PIXEL-DATA-9918".to_vec(),
    );
    expected.insert(
        "QuattlebaumZephaniah/bitewings/bw-left.jpg".to_string(),
        b"\xFF\xD8\xFF\xE0SECRET-BITEWING-IMAGE-7742".to_vec(),
    );
    expected.insert(
        "QuattlebaumZephaniah/bitewings/bw-duplicate.jpg".to_string(),
        b"\xFF\xD8\xFF\xE0SECRET-BITEWING-IMAGE-7742".to_vec(),
    );
    expected.insert(
        "Shared/consent-form.pdf".to_string(),
        b"%PDF-1.4\nSECRET-CONSENT-BODY-5501\n%%EOF".to_vec(),
    );
    for (rel, bytes) in &expected {
        let full = share_dir.join(rel);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(&full, bytes).unwrap();
    }
    expected
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack
            .windows(needle.len())
            .any(|window| window == needle)
}

fn collect_all_files_recursive(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect_all_files_recursive(&path, out);
        } else if path.is_file() {
            out.push(path);
        }
    }
}

fn extract_pdf_line_after(pdf_text: &str, heading: &str) -> String {
    let after = pdf_text
        .split_once(heading)
        .expect("heading must appear in PDF")
        .1;
    let first_open = after.find('(').expect("next PDF text operator must exist");
    let rest = &after[first_open + 1..];
    let close = rest.find(')').expect("closing parenthesis must exist");
    rest[..close].to_string()
}

fn verify_pdf_xref_offsets(pdf_bytes: &[u8]) {
    let xref_marker = b"\nxref\n";
    let xref_pos = pdf_bytes
        .windows(xref_marker.len())
        .rposition(|window| window == xref_marker)
        .expect("PDF must contain xref table")
        + 1;
    let startxref_marker = b"\nstartxref\n";
    let startxref_pos = pdf_bytes
        .windows(startxref_marker.len())
        .rposition(|window| window == startxref_marker)
        .expect("PDF must contain startxref")
        + 1;
    let tail_text = std::str::from_utf8(&pdf_bytes[startxref_pos + "startxref\n".len()..]).unwrap();
    let recorded_xref: usize = tail_text.lines().next().unwrap().trim().parse().unwrap();
    assert_eq!(recorded_xref, xref_pos);

    let xref_section = std::str::from_utf8(&pdf_bytes[xref_pos..startxref_pos]).unwrap();
    let mut lines = xref_section.lines();
    assert_eq!(lines.next(), Some("xref"));
    let count_line = lines.next().unwrap();
    let total_entries: usize = count_line
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(total_entries, 8);
    assert_eq!(lines.next(), Some("0000000000 65535 f "));
    for obj_num in 1..total_entries {
        let entry = lines.next().unwrap();
        let offset: usize = entry[..10].parse().unwrap();
        let expected_header = format!("{obj_num} 0 obj\n");
        assert!(
            pdf_bytes[offset..].starts_with(expected_header.as_bytes()),
            "xref offset {offset} did not point to {expected_header:?}"
        );
    }
}

fn count_dark_modules(code: &QrCode) -> usize {
    let width = code.width();
    let mut count = 0;
    for row in 0..width {
        for col in 0..width {
            if code[(col, row)] == Color::Dark {
                count += 1;
            }
        }
    }
    count
}

fn unescape_pdf_literal(escaped: &str) -> String {
    let mut out = String::with_capacity(escaped.len());
    let mut chars = escaped.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            if let Some(next) = chars.next() {
                out.push(next);
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn verify_pdf_lines_fit_printable_margins(pdf_text: &str) {
    let right_margin_pt = 612.0 - 48.0;
    let mut checked = 0usize;
    for line in pdf_text.lines() {
        let Some(rest) = line.strip_prefix("BT /") else {
            continue;
        };
        let Some((header, text_tail)) = rest.split_once(" Td (") else {
            continue;
        };
        let Some(escaped) = text_tail.strip_suffix(") Tj ET") else {
            continue;
        };
        let parts: Vec<&str> = header.split_whitespace().collect();
        let font = parts[0];
        let size: f64 = parts[1].parse().unwrap();
        let x: f64 = parts[3].parse().unwrap();
        let plain = unescape_pdf_literal(escaped);
        let char_factor = match font {
            "F3" => 0.60,
            "F2" => 0.56,
            _ => 0.52,
        };
        let estimated_right = x + (plain.chars().count() as f64) * size * char_factor;
        assert!(
            estimated_right <= right_margin_pt,
            "PDF line exceeds right margin ({estimated_right:.2} > {right_margin_pt:.2}): {plain:?}"
        );
        checked += 1;
    }
    assert!(
        checked >= 20,
        "expected at least 20 PDF text lines, got {checked}"
    );
}

#[test]
fn zero_plaintext_leaves_the_building_with_standard_age_and_restic_v2_layout() {
    let root = dir("zero_plaintext");
    let db_path = root.join("office.sqlite");
    let share_dir = root.join("share");
    let bucket_dir = root.join("bucket");
    let meta_dir = root.join("rustic-meta");
    seed_practice_db(&db_path);
    seed_image_share(&share_dir);

    let now = fixed_time("2026-11-26T20:00:00Z");
    let keys = ManagedBackupKeys::generate(TEST_PRACTICE_ID, TEST_PRACTICE_NAME, now).unwrap();
    assert!(keys.db_snapshot_key.starts_with("AGE-SECRET-KEY-1"));
    assert!(keys.db_snapshot_recipient.starts_with("age1"));

    let office_bucket = Arc::new(LocalDirectoryBucket::office_write_only(bucket_dir.clone()));
    let operator_bucket = LocalDirectoryBucket::operator(bucket_dir.clone());

    let db_receipt = backup_database_offsite(&db_path, office_bucket.as_ref(), &keys, now).unwrap();
    let db_receipt_2 =
        backup_database_offsite(&db_path, office_bucket.as_ref(), &keys, now).unwrap();
    let image_receipt =
        backup_images_offsite(&share_dir, office_bucket.clone(), &meta_dir, &keys).unwrap();

    assert_ne!(db_receipt.object_key, db_receipt_2.object_key);
    assert_ne!(db_receipt.ciphertext_sha256, db_receipt_2.ciphertext_sha256);
    assert!(db_receipt.object_key.ends_with(".sqlite.age"));

    let db_ciphertext = operator_bucket.get_object(&db_receipt.object_key).unwrap();
    assert!(
        db_ciphertext.starts_with(AGE_HEADER_PREFIX),
        "DB snapshot must use standard age-encryption.org/v1 format"
    );

    let repo_prefix = image_repo_prefix(TEST_PRACTICE_ID);
    let repo_keys = operator_bucket
        .list_prefix(&format!("{repo_prefix}/"))
        .unwrap();
    assert!(repo_keys.contains(&format!("{repo_prefix}/config")));
    assert!(
        repo_keys
            .iter()
            .any(|k| k.starts_with(&format!("{repo_prefix}/keys/")))
    );
    assert!(
        repo_keys
            .iter()
            .any(|k| k.starts_with(&format!("{repo_prefix}/data/")))
    );
    assert!(
        repo_keys
            .iter()
            .any(|k| k.starts_with(&format!("{repo_prefix}/index/")))
    );
    assert!(repo_keys.contains(&image_receipt.snapshot_key));
    for data_key in repo_keys
        .iter()
        .filter(|k| k.starts_with(&format!("{repo_prefix}/data/")))
    {
        let tail = data_key
            .strip_prefix(&format!("{repo_prefix}/data/"))
            .unwrap();
        let (fanout, pack_id) = tail.split_once('/').expect("restic v2 data/<2-hex>/<id>");
        assert_eq!(fanout.len(), 2);
        assert_eq!(pack_id.len(), 64);
        assert_eq!(&pack_id[..2], fanout);
    }

    let mut uploaded_files = Vec::new();
    collect_all_files_recursive(&bucket_dir, &mut uploaded_files);
    assert!(uploaded_files.len() >= 7);

    let forbidden_literals: &[&[u8]] = &[
        b"SQLite format 3",
        SECRET_FIRST_NAME.as_bytes(),
        SECRET_LAST_NAME.as_bytes(),
        SECRET_EMAIL.as_bytes(),
        b"Alder Creek",
        b"SECRET-PANORAMIC-PIXEL-DATA-9918",
        b"SECRET-BITEWING-IMAGE-7742",
        b"SECRET-CONSENT-BODY-5501",
        b"panoramic-xray-01",
        b"bitewings",
        b"consent-form",
    ];

    for file in &uploaded_files {
        let rel_display = file.strip_prefix(&bucket_dir).unwrap().to_string_lossy();
        for forbidden in forbidden_literals {
            let forbidden_str = String::from_utf8_lossy(forbidden);
            assert!(
                !rel_display.contains(forbidden_str.as_ref()),
                "bucket key {rel_display} leaked plaintext {forbidden_str:?}"
            );
        }
        let raw = fs::read(file).unwrap();
        for forbidden in forbidden_literals {
            assert!(
                !contains_subslice(&raw, forbidden),
                "bucket object {} leaked plaintext {:?}",
                file.display(),
                String::from_utf8_lossy(forbidden)
            );
        }
    }
}

#[test]
fn write_only_credentials_refuse_overwrite_and_delete_leaving_backups_intact() {
    let root = dir("write_only");
    let db_path = root.join("office.sqlite");
    let share_dir = root.join("share");
    let bucket_dir = root.join("bucket");
    let meta_dir = root.join("rustic-meta");
    seed_practice_db(&db_path);
    seed_image_share(&share_dir);

    let now = fixed_time("2026-11-26T20:05:00Z");
    let keys = ManagedBackupKeys::generate(TEST_PRACTICE_ID, TEST_PRACTICE_NAME, now).unwrap();
    let office_bucket = Arc::new(LocalDirectoryBucket::office_write_only(bucket_dir.clone()));
    let operator_bucket = LocalDirectoryBucket::operator(bucket_dir.clone());

    assert_eq!(
        office_bucket.credential(),
        BucketCredential::OfficeWriteOnly
    );
    assert_eq!(operator_bucket.credential(), BucketCredential::OperatorFull);

    let db_receipt = backup_database_offsite(&db_path, office_bucket.as_ref(), &keys, now).unwrap();
    let img_receipt =
        backup_images_offsite(&share_dir, office_bucket.clone(), &meta_dir, &keys).unwrap();

    let all_keys = operator_bucket.list_prefix("practices/").unwrap();
    assert!(all_keys.contains(&db_receipt.object_key));
    assert!(all_keys.contains(&img_receipt.snapshot_key));

    let hashes_before: BTreeMap<String, String> = all_keys
        .iter()
        .map(|key| {
            let bytes = operator_bucket.get_object(key).unwrap();
            (key.clone(), sha256_hex(&bytes))
        })
        .collect();

    assert_eq!(
        office_bucket.put_object_once(&db_receipt.object_key, b"ransomware-overwrite"),
        Err(BucketError::AlreadyExists(db_receipt.object_key.clone()))
    );
    assert_eq!(
        office_bucket.put_object_once(&img_receipt.snapshot_key, b"ransomware-overwrite"),
        Err(BucketError::AlreadyExists(img_receipt.snapshot_key.clone()))
    );
    assert_eq!(
        office_bucket.delete_object(&db_receipt.object_key),
        Err(BucketError::DeleteForbidden(db_receipt.object_key.clone()))
    );
    assert_eq!(
        office_bucket.delete_object(&img_receipt.snapshot_key),
        Err(BucketError::DeleteForbidden(
            img_receipt.snapshot_key.clone()
        ))
    );
    assert_eq!(
        office_bucket.get_object(&db_receipt.object_key),
        Err(BucketError::ReadForbidden(db_receipt.object_key.clone()))
    );
    assert_eq!(
        office_bucket.list_prefix("practices/"),
        Err(BucketError::ReadForbidden("practices/".to_string()))
    );

    let rustic_office = RusticWriteOnlyBackend::new(
        office_bucket.clone(),
        image_repo_prefix(TEST_PRACTICE_ID),
        meta_dir,
    );
    let snap_id: Id = img_receipt.snapshot_id.parse().unwrap();
    let remove_err = rustic_office
        .remove(FileType::Snapshot, &snap_id, false)
        .unwrap_err();
    assert!(
        remove_err.display_log().contains("append-only"),
        "{}",
        remove_err.display_log()
    );

    for bad_key in [
        "",
        "/leading",
        "trailing/",
        "../escape",
        "a/../b",
        "a\\b",
        ".prk-stage-1",
    ] {
        assert_eq!(
            office_bucket.put_object_once(bad_key, b"x"),
            Err(BucketError::InvalidKey(bad_key.to_string()))
        );
    }

    for (key, expected_hash) in &hashes_before {
        let actual_hash = sha256_hex(&operator_bucket.get_object(key).unwrap());
        assert_eq!(&actual_hash, expected_hash, "object {key} was modified");
    }

    operator_bucket
        .delete_object(&db_receipt.object_key)
        .unwrap();
    assert_eq!(
        operator_bucket.get_object(&db_receipt.object_key),
        Err(BucketError::NotFound(db_receipt.object_key))
    );
}

#[derive(Default)]
struct FakeS3State {
    objects: BTreeMap<String, Vec<u8>>,
    recorded_put_auths: Vec<String>,
    recorded_if_none_match: Vec<Option<String>>,
}

async fn fake_s3_put(
    State(state): State<Arc<Mutex<FakeS3State>>>,
    AxumPath((bucket, key)): AxumPath<(String, String)>,
    headers: HeaderMap,
    body: Bytes,
) -> StatusCode {
    let auth = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let if_none_match = headers
        .get("if-none-match")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let content_sha = headers
        .get("x-amz-content-sha256")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    if content_sha != sha256_hex(&body) {
        return StatusCode::BAD_REQUEST;
    }
    let full_key = format!("{bucket}/{key}");
    let mut guard = state.lock().unwrap();
    guard.recorded_put_auths.push(auth);
    guard.recorded_if_none_match.push(if_none_match.clone());
    if if_none_match.as_deref() == Some("*") && guard.objects.contains_key(&full_key) {
        return StatusCode::PRECONDITION_FAILED;
    }
    guard.objects.insert(full_key, body.to_vec());
    StatusCode::OK
}

async fn fake_s3_get(
    State(state): State<Arc<Mutex<FakeS3State>>>,
    AxumPath((bucket, key)): AxumPath<(String, String)>,
) -> (StatusCode, Vec<u8>) {
    let full_key = format!("{bucket}/{key}");
    let guard = state.lock().unwrap();
    match guard.objects.get(&full_key) {
        Some(bytes) => (StatusCode::OK, bytes.clone()),
        None => (StatusCode::NOT_FOUND, Vec::new()),
    }
}

async fn fake_s3_delete(
    State(state): State<Arc<Mutex<FakeS3State>>>,
    AxumPath((bucket, key)): AxumPath<(String, String)>,
    headers: HeaderMap,
) -> StatusCode {
    let auth = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    if auth.contains("AKIAOFFICE/") {
        return StatusCode::FORBIDDEN;
    }
    let full_key = format!("{bucket}/{key}");
    let mut guard = state.lock().unwrap();
    if guard.objects.remove(&full_key).is_some() {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::NOT_FOUND
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn s3_compatible_bucket_enforces_if_none_match_sigv4_and_write_only_policy_over_http() {
    let state = Arc::new(Mutex::new(FakeS3State::default()));
    let app = Router::new()
        .route(
            "/{bucket}/{*key}",
            put(fake_s3_put).get(fake_s3_get).delete(fake_s3_delete),
        )
        .layer(axum::extract::DefaultBodyLimit::max(32 * 1024 * 1024))
        .with_state(state.clone());

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let root = dir("s3_http");
    let db_path = root.join("office.sqlite");
    seed_practice_db(&db_path);
    let now = fixed_time("2026-11-26T20:10:00Z");
    let keys = ManagedBackupKeys::generate(TEST_PRACTICE_ID, TEST_PRACTICE_NAME, now).unwrap();

    let office_s3 = S3CompatibleBucket::office_write_only(S3BucketConfig {
        endpoint: format!("http://{addr}"),
        bucket: "prakari-backups".to_string(),
        region: "us-west-2".to_string(),
        access_key_id: "AKIAOFFICE".to_string(),
        secret_access_key: "office-secret-key".to_string(),
        credential: BucketCredential::OfficeWriteOnly,
    });
    let operator_s3 = S3CompatibleBucket::operator(S3BucketConfig {
        endpoint: format!("http://{addr}"),
        bucket: "prakari-backups".to_string(),
        region: "us-west-2".to_string(),
        access_key_id: "AKIAOPERATOR".to_string(),
        secret_access_key: "operator-secret-key".to_string(),
        credential: BucketCredential::OperatorFull,
    });

    let receipt = backup_database_offsite(&db_path, &office_s3, &keys, now).unwrap();
    assert_eq!(
        office_s3.put_object_once(&receipt.object_key, b"overwrite-attempt"),
        Err(BucketError::AlreadyExists(receipt.object_key.clone()))
    );
    assert_eq!(
        office_s3.delete_object(&receipt.object_key),
        Err(BucketError::DeleteForbidden(receipt.object_key.clone()))
    );
    assert_eq!(
        office_s3.get_object(&receipt.object_key),
        Err(BucketError::ReadForbidden(receipt.object_key.clone()))
    );

    {
        let guard = state.lock().unwrap();
        assert_eq!(guard.recorded_put_auths.len(), 2);
        assert!(
            guard.recorded_put_auths[0].starts_with("AWS4-HMAC-SHA256 Credential=AKIAOFFICE/"),
            "{}",
            guard.recorded_put_auths[0]
        );
        assert!(guard.recorded_put_auths[0].contains("if-none-match"));
        assert_eq!(guard.recorded_if_none_match[0].as_deref(), Some("*"));
        let stored = guard
            .objects
            .get(&format!("prakari-backups/{}", receipt.object_key))
            .unwrap();
        assert!(stored.starts_with(AGE_HEADER_PREFIX));
        assert!(!contains_subslice(stored, b"SQLite format 3"));
        assert!(!contains_subslice(stored, SECRET_LAST_NAME.as_bytes()));
    }

    let restored_db = root.join("restored.sqlite");
    restore_database_offsite(
        &operator_s3,
        &receipt.object_key,
        &keys.db_snapshot_key,
        &restored_db,
        now,
    )
    .unwrap();

    let name: String = Db::open(&restored_db, Clock::System)
        .unwrap()
        .conn()
        .query_row(
            "SELECT first_name || ' ' || last_name FROM person WHERE id = 'PER1'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(name, format!("{SECRET_FIRST_NAME} {SECRET_LAST_NAME}"));

    server.abort();
}

#[test]
fn full_round_trip_restore_from_printed_recovery_pdf_keys_only() {
    let root = dir("full_roundtrip");
    let keys_dir = root.join("keys");
    let db_path = root.join("office.sqlite");
    let share_dir = root.join("share");
    let bucket_dir = root.join("bucket");

    seed_practice_db(&db_path);
    let expected_images = seed_image_share(&share_dir);

    let now = fixed_time("2026-11-26T20:15:00Z");
    let init = init_or_rotate_keys_and_pdf(
        &keys_dir,
        None,
        TEST_PRACTICE_ID,
        TEST_PRACTICE_NAME,
        false,
        now,
    )
    .unwrap();
    assert!(!init.rotated);

    let pdf_bytes = fs::read(&init.pdf_path).unwrap();
    assert!(pdf_bytes.starts_with(b"%PDF-1.4\n"));
    assert!(pdf_bytes.ends_with(b"%%EOF\n"));
    verify_pdf_xref_offsets(&pdf_bytes);

    let pdf_text = String::from_utf8_lossy(&pdf_bytes);
    verify_pdf_lines_fit_printable_margins(&pdf_text);
    let page_markers = pdf_text.matches("/Type /Page ").count();
    assert_eq!(page_markers, 1, "recovery sheet must be exactly one page");
    assert!(pdf_text.contains("/Count 1"));
    assert!(pdf_text.contains("Practice: Alder Creek \\(Main\\) Dental"));
    assert!(pdf_text.contains(&format!("Practice ID: {TEST_PRACTICE_ID}")));
    assert!(pdf_text.contains("Created \\(UTC\\): 2026-11-26T20:15:00Z"));
    assert!(pdf_text.contains(&format!("Fingerprint: {}", init.keys.fingerprint)));
    assert!(pdf_text.contains(&init.keys.db_snapshot_key));
    assert!(pdf_text.contains(&init.keys.db_snapshot_recipient));
    assert!(pdf_text.contains(&init.keys.image_repo_password));
    assert!(pdf_text.contains("prakari-admin managed-backup restore-db"));
    assert!(pdf_text.contains("age -d -i <key-file> <snapshot.sqlite.age> > office.sqlite"));
    assert!(pdf_text.contains("prakari-admin managed-backup restore-images"));
    assert!(pdf_text.contains(
        "RESTIC_PASSWORD=<pwd> restic -r <bucket>/practices/<id>/images restore latest --target <share-dir>"
    ));

    let db_qr = QrCode::new(init.keys.db_snapshot_key.as_bytes()).unwrap();
    let img_qr = QrCode::new(init.keys.image_repo_password.as_bytes()).unwrap();
    let expected_dark_modules = count_dark_modules(&db_qr) + count_dark_modules(&img_qr);
    let rendered_filled_rects = pdf_text.matches(" re f\n").count();
    assert_eq!(
        rendered_filled_rects,
        expected_dark_modules + 2,
        "PDF must draw every QR dark module plus 2 quiet-zone backgrounds"
    );

    let printed_db_key = extract_pdf_line_after(
        &pdf_text,
        "1. Database Snapshot Encryption Key \\(age identity\\)",
    );
    let printed_image_password = extract_pdf_line_after(
        &pdf_text,
        "2. Image Repository Password \\(rustic / restic\\)",
    );
    assert_eq!(printed_db_key, init.keys.db_snapshot_key);
    assert_eq!(printed_image_password, init.keys.image_repo_password);

    let office_bucket = Arc::new(LocalDirectoryBucket::office_write_only(bucket_dir.clone()));
    let meta_dir = default_rustic_meta_dir(&init.keys_path);
    let db_receipt =
        backup_database_offsite(&db_path, office_bucket.as_ref(), &init.keys, now).unwrap();
    let img_receipt_1 =
        backup_images_offsite(&share_dir, office_bucket.clone(), &meta_dir, &init.keys).unwrap();
    assert_eq!(img_receipt_1.files_new, 4);
    assert!(img_receipt_1.data_added > 0);

    let img_receipt_2 =
        backup_images_offsite(&share_dir, office_bucket.clone(), &meta_dir, &init.keys).unwrap();
    assert_ne!(img_receipt_2.snapshot_id, img_receipt_1.snapshot_id);
    assert_eq!(img_receipt_2.data_added, 0);

    fs::remove_file(&db_path).unwrap();
    fs::remove_dir_all(&share_dir).unwrap();
    fs::remove_dir_all(&keys_dir).unwrap();

    let operator_bucket = Arc::new(LocalDirectoryBucket::operator(bucket_dir.clone()));
    let restored_db = root.join("recovered/office.sqlite");
    fs::create_dir_all(restored_db.parent().unwrap()).unwrap();
    let restore_db_receipt = restore_database_offsite(
        operator_bucket.as_ref(),
        &db_receipt.object_key,
        &printed_db_key,
        &restored_db,
        fixed_time("2026-11-26T22:00:00Z"),
    )
    .unwrap();
    assert_eq!(restore_db_receipt.replaced_path, None);

    let ro_db = Db::open_prakari_for_reading(&restored_db, Clock::System).unwrap();
    let integrity: String = ro_db
        .conn()
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .unwrap();
    assert_eq!(integrity, "ok");
    let (first, last, email): (String, String, String) = ro_db
        .conn()
        .query_row(
            "SELECT first_name, last_name, email FROM person WHERE id = 'PER1'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(first, SECRET_FIRST_NAME);
    assert_eq!(last, SECRET_LAST_NAME);
    assert_eq!(email, SECRET_EMAIL);
    drop(ro_db);

    Db::open(&restored_db, Clock::System)
        .unwrap()
        .conn()
        .execute(
            "UPDATE person SET first_name = 'OverwrittenLocally' WHERE id = 'PER1'",
            [],
        )
        .unwrap();
    let second_restore = restore_database_offsite(
        operator_bucket.as_ref(),
        &db_receipt.object_key,
        &printed_db_key,
        &restored_db,
        fixed_time("2026-11-26T22:05:00Z"),
    )
    .unwrap();
    let replaced = second_restore
        .replaced_path
        .expect("restoring over an existing database must keep the replaced file");
    assert!(replaced.is_file());
    let replaced_name: String = Db::open(&replaced, Clock::System)
        .unwrap()
        .conn()
        .query_row(
            "SELECT first_name FROM person WHERE id = 'PER1'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(replaced_name, "OverwrittenLocally");

    let _running_store = startup::database_store(&restored_db, Clock::System, STEPS, None).unwrap();
    let blocked = restore_database_offsite(
        operator_bucket.as_ref(),
        &db_receipt.object_key,
        &printed_db_key,
        &restored_db,
        fixed_time("2026-11-26T22:10:00Z"),
    );
    assert!(
        matches!(blocked, Err(SnapshotError::Backup(_))),
        "restore must refuse while server holds lock: {blocked:?}"
    );
    drop(_running_store);

    let restored_share = root.join("recovered/share");
    let restore_img_receipt = restore_images_offsite(
        operator_bucket.clone(),
        TEST_PRACTICE_ID,
        "latest",
        &printed_image_password,
        &restored_share,
    )
    .unwrap();
    assert_eq!(
        restore_img_receipt.files_restored,
        expected_images.len() as u64
    );
    for (rel, expected_bytes) in &expected_images {
        let actual_bytes = fs::read(restored_share.join(rel)).unwrap();
        assert_eq!(&actual_bytes, expected_bytes, "mismatch on {rel}");
    }
}

#[test]
fn tampered_ciphertext_wrong_key_and_corrupt_source_db_are_refused() {
    let root = dir("tamper_and_corrupt");
    let db_path = root.join("office.sqlite");
    let share_dir = root.join("share");
    let bucket_dir = root.join("bucket");
    let meta_dir = root.join("rustic-meta");
    seed_practice_db(&db_path);
    seed_image_share(&share_dir);

    let now = fixed_time("2026-11-26T20:20:00Z");
    let keys = ManagedBackupKeys::generate(TEST_PRACTICE_ID, TEST_PRACTICE_NAME, now).unwrap();
    let wrong_keys =
        ManagedBackupKeys::generate(TEST_PRACTICE_ID, TEST_PRACTICE_NAME, now).unwrap();
    let recipient = keys.db_age_recipient().unwrap();
    let identity = keys.db_age_identity().unwrap();
    let wrong_identity = wrong_keys.db_age_identity().unwrap();

    let encrypted = encrypt_snapshot(b"SQLite format 3\0secret-payload", &recipient).unwrap();
    assert!(encrypted.starts_with(AGE_HEADER_PREFIX));
    assert!(matches!(
        decrypt_snapshot(&encrypted, &wrong_identity),
        Err(SnapshotError::AuthenticationFailed)
    ));

    let mut bad_header = encrypted.clone();
    bad_header[0] ^= 0x01;
    assert!(matches!(
        decrypt_snapshot(&bad_header, &identity),
        Err(SnapshotError::InvalidFormat(_))
    ));

    let mut bad_body = encrypted.clone();
    let last_idx = bad_body.len() - 1;
    bad_body[last_idx] ^= 0x01;
    assert!(matches!(
        decrypt_snapshot(&bad_body, &identity),
        Err(SnapshotError::AuthenticationFailed)
    ));

    let office_bucket = Arc::new(LocalDirectoryBucket::office_write_only(bucket_dir.clone()));
    let operator_bucket = Arc::new(LocalDirectoryBucket::operator(bucket_dir.clone()));
    let db_receipt = backup_database_offsite(&db_path, office_bucket.as_ref(), &keys, now).unwrap();
    let _img_receipt =
        backup_images_offsite(&share_dir, office_bucket.clone(), &meta_dir, &keys).unwrap();

    let wrong_db_dest = root.join("wrong_db.sqlite");
    assert!(matches!(
        restore_database_offsite(
            operator_bucket.as_ref(),
            &db_receipt.object_key,
            &wrong_keys.db_snapshot_key,
            &wrong_db_dest,
            now
        ),
        Err(SnapshotError::AuthenticationFailed)
    ));
    assert!(!wrong_db_dest.exists());

    let wrong_img_dest = root.join("wrong_share");
    assert!(matches!(
        restore_images_offsite(
            operator_bucket.clone(),
            TEST_PRACTICE_ID,
            "latest",
            &wrong_keys.image_repo_password,
            &wrong_img_dest
        ),
        Err(ImageBackupError::AuthenticationFailed(_))
    ));

    let data_keys = operator_bucket
        .list_prefix(&format!("{}/data/", image_repo_prefix(TEST_PRACTICE_ID)))
        .unwrap();
    assert!(!data_keys.is_empty());
    for data_key in &data_keys {
        let pack_disk_path = bucket_dir.join(data_key);
        let original_pack = fs::read(&pack_disk_path).unwrap();
        let mut tampered_pack = original_pack.clone();
        let flip_at = tampered_pack.len() / 2;
        tampered_pack[flip_at] ^= 0xff;
        fs::write(&pack_disk_path, &tampered_pack).unwrap();
        let tampered_img_dest = root.join("tampered_share");
        assert!(matches!(
            restore_images_offsite(
                operator_bucket.clone(),
                TEST_PRACTICE_ID,
                "latest",
                &keys.image_repo_password,
                &tampered_img_dest
            ),
            Err(ImageBackupError::AuthenticationFailed(_))
        ));
        assert!(!tampered_img_dest.exists());
        fs::write(&pack_disk_path, &original_pack).unwrap();
    }

    let bad_db = root.join("unbalanced.sqlite");
    seed_practice_db(&bad_db);
    Db::open(&bad_db, Clock::System)
        .unwrap()
        .conn()
        .execute_batch(
            "PRAGMA foreign_keys = OFF;
             INSERT INTO journal_entry (id, practice_id, occurred_on, entered_at, entered_by, line_count, command_id)
               VALUES ('E-BAD', 'practice_alder_01', '2026-11-26', '2026-11-26T20:00:00.000Z', 'U1', 2, 'C1');",
        )
        .unwrap();
    let clean_bucket_dir = root.join("clean_bucket");
    let clean_office = LocalDirectoryBucket::office_write_only(clean_bucket_dir.clone());
    let clean_operator = LocalDirectoryBucket::operator(clean_bucket_dir);
    assert!(matches!(
        backup_database_offsite(&bad_db, &clean_office, &keys, now),
        Err(SnapshotError::Backup(_))
    ));
    assert!(clean_operator.list_prefix("").unwrap().is_empty());
}

#[test]
fn managed_backup_database_leaves_rollback_mode_source_file_byte_identical() {
    let root = dir("readonly_rollback");
    let db_path = root.join("rollback.sqlite");
    seed_practice_db(&db_path);
    {
        let db = Db::open(&db_path, Clock::System).unwrap();
        let mode: String = db
            .conn()
            .query_row("PRAGMA journal_mode = DELETE", [], |row| row.get(0))
            .unwrap();
        assert_eq!(mode, "delete");
    }
    let wal_path = root.join("rollback.sqlite-wal");
    let shm_path = root.join("rollback.sqlite-shm");
    assert!(!wal_path.exists());
    assert!(!shm_path.exists());

    let bytes_before = fs::read(&db_path).unwrap();
    assert_eq!(&bytes_before[18..20], &[1, 1]);
    let hash_before = sha256_hex(&bytes_before);

    let keys_dir = root.join("keys");
    let bucket_dir = root.join("bucket");
    let now = fixed_time("2026-11-26T20:25:00Z");
    let init = init_or_rotate_keys_and_pdf(
        &keys_dir,
        None,
        TEST_PRACTICE_ID,
        TEST_PRACTICE_NAME,
        false,
        now,
    )
    .unwrap();
    let office_bucket = LocalDirectoryBucket::office_write_only(bucket_dir.clone());

    backup_database_offsite(&db_path, &office_bucket, &init.keys, now).unwrap();
    let bytes_after_api = fs::read(&db_path).unwrap();
    assert_eq!(sha256_hex(&bytes_after_api), hash_before);
    assert_eq!(bytes_after_api, bytes_before);
    assert_eq!(&bytes_after_api[18..20], &[1, 1]);
    assert!(!wal_path.exists());
    assert!(!shm_path.exists());

    let cli_out = run_admin(&[
        "managed-backup",
        "backup-db",
        "--db",
        text(&db_path),
        "--keys",
        text(&init.keys_path),
        "--bucket-dir",
        text(&bucket_dir),
    ]);
    assert!(
        cli_out.status.success(),
        "{}",
        String::from_utf8_lossy(&cli_out.stderr)
    );
    let bytes_after_cli = fs::read(&db_path).unwrap();
    assert_eq!(sha256_hex(&bytes_after_cli), hash_before);
    assert_eq!(bytes_after_cli, bytes_before);
    assert_eq!(&bytes_after_cli[18..20], &[1, 1]);
    assert!(!wal_path.exists());
    assert!(!shm_path.exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn background_snapshot_scheduler_encrypts_and_uploads_to_write_only_bucket() {
    let root = dir("background_scheduler");
    let db_path = root.join("office.sqlite");
    let snap_dir = root.join("snapshots");
    let share_dir = root.join("share");
    let bucket_dir = root.join("bucket");
    let meta_dir = root.join("rustic-meta");
    seed_practice_db(&db_path);
    let expected_images = seed_image_share(&share_dir);

    let now = fixed_time("2026-11-26T20:30:00Z");
    let keys = ManagedBackupKeys::generate(TEST_PRACTICE_ID, TEST_PRACTICE_NAME, now).unwrap();
    let office_bucket = Arc::new(LocalDirectoryBucket::office_write_only(bucket_dir.clone()));
    let operator_bucket = Arc::new(LocalDirectoryBucket::operator(bucket_dir.clone()));

    let worker = ManagedBackupWorker {
        keys: keys.clone(),
        bucket: office_bucket.clone(),
        share_dir: Some(share_dir.clone()),
        rustic_meta_dir: Some(meta_dir),
    };
    let schedule = SnapshotSchedule {
        directory: snap_dir,
        interval: Duration::from_secs(3600),
        keep: NonZeroUsize::new(5).unwrap(),
        keep_daily: 0,
        keep_weekly: 0,
    };
    let handle = spawn_with_managed_backup(
        Scheduler::new(db_path.clone(), schedule),
        Clock::Fixed(now),
        Some(worker.clone()),
    );

    let db_prefix = format!("practices/{TEST_PRACTICE_ID}/db/");
    let snap_prefix = format!("{}/snapshots/", image_repo_prefix(TEST_PRACTICE_ID));
    let deadline = Instant::now() + Duration::from_secs(DEADLINE_SECS);
    let (db_key, img_snaps) = loop {
        let dbs = operator_bucket.list_prefix(&db_prefix).unwrap();
        let imgs = operator_bucket.list_prefix(&snap_prefix).unwrap();
        if !dbs.is_empty() && !imgs.is_empty() {
            break (dbs[0].clone(), imgs);
        }
        assert!(
            Instant::now() < deadline,
            "background managed-backup worker did not upload DB and image snapshots in time"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    handle.abort();

    assert!(db_key.ends_with(".sqlite.age"));
    assert!(!img_snaps.is_empty());
    let uploaded_db = operator_bucket.get_object(&db_key).unwrap();
    assert!(uploaded_db.starts_with(AGE_HEADER_PREFIX));
    assert!(!contains_subslice(&uploaded_db, b"SQLite format 3"));
    assert!(!contains_subslice(
        &uploaded_db,
        SECRET_LAST_NAME.as_bytes()
    ));

    let restored_db = root.join("bg_restored.sqlite");
    restore_database_offsite(
        operator_bucket.as_ref(),
        &db_key,
        &keys.db_snapshot_key,
        &restored_db,
        now,
    )
    .unwrap();
    let restored_last: String = Db::open_prakari_for_reading(&restored_db, Clock::System)
        .unwrap()
        .conn()
        .query_row(
            "SELECT last_name FROM person WHERE id = 'PER1'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(restored_last, SECRET_LAST_NAME);

    let restored_share = root.join("bg_restored_share");
    restore_images_offsite(
        operator_bucket.clone(),
        TEST_PRACTICE_ID,
        "latest",
        &keys.image_repo_password,
        &restored_share,
    )
    .unwrap();
    for (rel, expected_bytes) in &expected_images {
        assert_eq!(&fs::read(restored_share.join(rel)).unwrap(), expected_bytes);
    }

    let bad_db = root.join("bad_bg.sqlite");
    seed_practice_db(&bad_db);
    Db::open(&bad_db, Clock::System)
        .unwrap()
        .conn()
        .execute_batch(
            "PRAGMA foreign_keys = OFF;
             INSERT INTO journal_entry (id, practice_id, occurred_on, entered_at, entered_by, line_count, command_id)
               VALUES ('E-BG-BAD', 'practice_alder_01', '2026-11-26', '2026-11-26T20:00:00.000Z', 'U1', 2, 'C1');",
        )
        .unwrap();
    let failed_bucket_dir = root.join("failed_bg_bucket");
    let failed_worker = ManagedBackupWorker {
        keys,
        bucket: Arc::new(LocalDirectoryBucket::office_write_only(
            failed_bucket_dir.clone(),
        )),
        share_dir: None,
        rustic_meta_dir: None,
    };
    let mut bad_scheduler = Scheduler::new(
        bad_db,
        SnapshotSchedule {
            directory: root.join("bad_snaps"),
            interval: Duration::from_secs(60),
            keep: NonZeroUsize::new(2).unwrap(),
            keep_daily: 0,
            keep_weekly: 0,
        },
    );
    let bad_attempt = bad_scheduler.tick(now);
    let lines = run_managed_backup_after_snapshot(bad_attempt.as_ref(), &failed_worker, now);
    assert!(lines.is_empty());
    assert!(
        LocalDirectoryBucket::operator(failed_bucket_dir)
            .list_prefix("")
            .unwrap()
            .is_empty()
    );
}

#[test]
fn key_rotation_permissions_symlink_escape_and_non_empty_restore_guards() {
    let root = dir("guards");
    let keys_dir = root.join("keys");
    let t1 = fixed_time("2026-11-26T20:00:00Z");
    let t2 = fixed_time("2026-11-27T08:00:00Z");

    let first = init_or_rotate_keys_and_pdf(
        &keys_dir,
        None,
        TEST_PRACTICE_ID,
        TEST_PRACTICE_NAME,
        false,
        t1,
    )
    .unwrap();

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&keys_dir).unwrap().permissions().mode() & 0o077,
            0
        );
        assert_eq!(
            fs::metadata(&first.keys_path).unwrap().permissions().mode() & 0o077,
            0
        );
        assert_eq!(
            fs::metadata(&first.pdf_path).unwrap().permissions().mode() & 0o077,
            0
        );
    }

    assert!(matches!(
        init_or_rotate_keys_and_pdf(
            &keys_dir,
            None,
            TEST_PRACTICE_ID,
            TEST_PRACTICE_NAME,
            false,
            t2
        ),
        Err(KeyError::AlreadyExists(_))
    ));

    let rotated = init_or_rotate_keys_and_pdf(
        &keys_dir,
        None,
        TEST_PRACTICE_ID,
        TEST_PRACTICE_NAME,
        true,
        t2,
    )
    .unwrap();
    assert!(rotated.rotated);
    assert_ne!(rotated.keys.db_snapshot_key, first.keys.db_snapshot_key);
    assert_ne!(
        rotated.keys.db_snapshot_recipient,
        first.keys.db_snapshot_recipient
    );
    assert_ne!(
        rotated.keys.image_repo_password,
        first.keys.image_repo_password
    );
    assert_ne!(rotated.keys.fingerprint, first.keys.fingerprint);

    let rotated_pdf = String::from_utf8_lossy(&fs::read(&rotated.pdf_path).unwrap()).into_owned();
    assert!(rotated_pdf.contains(&rotated.keys.fingerprint));
    assert!(rotated_pdf.contains(&rotated.keys.db_snapshot_key));
    assert!(rotated_pdf.contains(&rotated.keys.image_repo_password));
    assert!(!rotated_pdf.contains(&first.keys.db_snapshot_key));

    let reloaded = ManagedBackupKeys::load_from_file(&rotated.keys_path).unwrap();
    assert_eq!(reloaded, rotated.keys);

    let mut tampered_json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&rotated.keys_path).unwrap()).unwrap();
    tampered_json["fingerprint"] = serde_json::Value::String("sha256:0000".to_string());
    let bad_keys_file = root.join("bad_keys.json");
    fs::write(&bad_keys_file, tampered_json.to_string()).unwrap();
    assert!(matches!(
        ManagedBackupKeys::load_from_file(&bad_keys_file),
        Err(KeyError::FingerprintMismatch { .. })
    ));

    let pdf_only = render_recovery_sheet_pdf(&rotated.keys.recovery_sheet_info()).unwrap();
    assert_eq!(pdf_only, fs::read(&rotated.pdf_path).unwrap());

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let shared_dir = root.join("shared_pdf_parent");
        fs::create_dir_all(&shared_dir).unwrap();
        fs::set_permissions(&shared_dir, fs::Permissions::from_mode(0o755)).unwrap();
        let custom_keys_dir = root.join("custom_pdf_keys");
        let custom_pdf = shared_dir.join("sheet.pdf");
        let custom_outcome = init_or_rotate_keys_and_pdf(
            &custom_keys_dir,
            Some(&custom_pdf),
            TEST_PRACTICE_ID,
            TEST_PRACTICE_NAME,
            false,
            t1,
        )
        .unwrap();
        assert_eq!(
            fs::metadata(&shared_dir).unwrap().permissions().mode() & 0o777,
            0o755
        );
        assert_eq!(
            fs::metadata(&custom_outcome.pdf_path)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert_eq!(
            fs::metadata(&custom_keys_dir).unwrap().permissions().mode() & 0o077,
            0
        );
        assert_eq!(
            fs::metadata(&custom_outcome.keys_path)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }

    let orphan_keys_dir = root.join("orphan_check_keys");
    let blocking_dir = root.join("pdf_target_is_a_dir");
    fs::create_dir_all(&blocking_dir).unwrap();
    assert!(
        init_or_rotate_keys_and_pdf(
            &orphan_keys_dir,
            Some(&blocking_dir),
            TEST_PRACTICE_ID,
            TEST_PRACTICE_NAME,
            false,
            t1,
        )
        .is_err()
    );
    assert!(!orphan_keys_dir.join("keys.json").exists());

    #[cfg(unix)]
    {
        let share_dir = root.join("share_escape");
        let outside = root.join("outside_secret.txt");
        fs::create_dir_all(&share_dir).unwrap();
        fs::write(&outside, b"top-secret-outside-share").unwrap();
        std::os::unix::fs::symlink(&outside, share_dir.join("escape.txt")).unwrap();
        let bucket_dir = root.join("escape_bucket");
        let meta_dir = root.join("escape_meta");
        let office_bucket = Arc::new(LocalDirectoryBucket::office_write_only(bucket_dir.clone()));
        let operator_bucket = LocalDirectoryBucket::operator(bucket_dir);
        assert!(matches!(
            backup_images_offsite(&share_dir, office_bucket, &meta_dir, &rotated.keys),
            Err(ImageBackupError::SymlinkEscape { .. })
        ));
        assert!(operator_bucket.list_prefix("").unwrap().is_empty());
    }

    let ok_share = root.join("ok_share");
    seed_image_share(&ok_share);
    let bucket_dir = root.join("non_empty_bucket");
    let meta_dir = root.join("non_empty_meta");
    let office_bucket = Arc::new(LocalDirectoryBucket::office_write_only(bucket_dir.clone()));
    let operator_bucket = Arc::new(LocalDirectoryBucket::operator(bucket_dir));
    let _img_receipt =
        backup_images_offsite(&ok_share, office_bucket, &meta_dir, &rotated.keys).unwrap();

    let non_empty_dest = root.join("non_empty_dest");
    fs::create_dir_all(&non_empty_dest).unwrap();
    fs::write(non_empty_dest.join("existing.txt"), b"keep-me").unwrap();
    assert!(matches!(
        restore_images_offsite(
            operator_bucket,
            TEST_PRACTICE_ID,
            "latest",
            &rotated.keys.image_repo_password,
            &non_empty_dest
        ),
        Err(ImageBackupError::DestinationNotEmpty(_))
    ));
}

#[test]
fn prakari_admin_managed_backup_cli_end_to_end() {
    let parsed_init = admin::parse(
        [
            "managed-backup",
            "init-keys",
            "--keys-dir",
            "/tmp/keys",
            "--practice-id",
            "P1",
            "--practice-name",
            "Main Dental",
            "--rotate",
        ]
        .into_iter()
        .map(String::from),
    )
    .unwrap();
    assert!(!parsed_init.is_write());
    assert!(!parsed_init.needs_password());
    assert_eq!(
        admin::parse(
            ["managed-backup", "unknown-sub"]
                .into_iter()
                .map(String::from)
        ),
        Err(AdminError::UnknownCommand(
            "managed-backup unknown-sub".to_string()
        ))
    );
    assert_eq!(
        admin::parse(
            ["managed-backup", "backup-db", "--db", "office.sqlite"]
                .into_iter()
                .map(String::from)
        ),
        Err(AdminError::MissingArgument("--keys"))
    );

    let root = dir("cli_e2e");
    let keys_dir = root.join("keys");
    let pdf_path = root.join("printed-sheet.pdf");
    let db_path = root.join("office.sqlite");
    let share_dir = root.join("share");
    let bucket_dir = root.join("bucket");
    seed_practice_db(&db_path);
    let expected_images = seed_image_share(&share_dir);

    let init_out = run_admin(&[
        "managed-backup",
        "init-keys",
        "--keys-dir",
        text(&keys_dir),
        "--practice-id",
        TEST_PRACTICE_ID,
        "--practice-name",
        TEST_PRACTICE_NAME,
        "--pdf",
        text(&pdf_path),
    ]);
    assert!(
        init_out.status.success(),
        "{}",
        String::from_utf8_lossy(&init_out.stderr)
    );
    assert!(pdf_path.is_file());
    let keys_file = keys_dir.join("keys.json");
    assert!(keys_file.is_file());

    let db_out = run_admin(&[
        "managed-backup",
        "backup-db",
        "--db",
        text(&db_path),
        "--keys",
        text(&keys_file),
        "--bucket-dir",
        text(&bucket_dir),
    ]);
    assert!(
        db_out.status.success(),
        "{}",
        String::from_utf8_lossy(&db_out.stderr)
    );
    let db_stdout = String::from_utf8_lossy(&db_out.stdout);
    let db_object_key = db_stdout
        .lines()
        .next()
        .unwrap()
        .strip_prefix("uploaded encrypted database snapshot ")
        .unwrap()
        .to_string();
    assert!(db_object_key.ends_with(".sqlite.age"));

    let img_out = run_admin(&[
        "managed-backup",
        "backup-images",
        "--share",
        text(&share_dir),
        "--keys",
        text(&keys_file),
        "--bucket-dir",
        text(&bucket_dir),
    ]);
    assert!(
        img_out.status.success(),
        "{}",
        String::from_utf8_lossy(&img_out.stderr)
    );

    let pdf_text = String::from_utf8_lossy(&fs::read(&pdf_path).unwrap()).into_owned();
    let db_key = extract_pdf_line_after(
        &pdf_text,
        "1. Database Snapshot Encryption Key \\(age identity\\)",
    );
    let image_pwd = extract_pdf_line_after(
        &pdf_text,
        "2. Image Repository Password \\(rustic / restic\\)",
    );

    let restored_db = root.join("cli_restored.sqlite");
    let restore_db_out = run_admin(&[
        "managed-backup",
        "restore-db",
        "--db",
        text(&restored_db),
        "--bucket-dir",
        text(&bucket_dir),
        "--object",
        &db_object_key,
        "--db-key",
        &db_key,
    ]);
    assert!(
        restore_db_out.status.success(),
        "{}",
        String::from_utf8_lossy(&restore_db_out.stderr)
    );
    let restored_last_name: String = Db::open(&restored_db, Clock::System)
        .unwrap()
        .conn()
        .query_row(
            "SELECT last_name FROM person WHERE id = 'PER1'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(restored_last_name, SECRET_LAST_NAME);

    let restored_share = root.join("cli_restored_share");
    let restore_img_out = run_admin(&[
        "managed-backup",
        "restore-images",
        "--practice-id",
        TEST_PRACTICE_ID,
        "--to",
        text(&restored_share),
        "--bucket-dir",
        text(&bucket_dir),
        "--image-password",
        &image_pwd,
    ]);
    assert!(
        restore_img_out.status.success(),
        "{}",
        String::from_utf8_lossy(&restore_img_out.stderr)
    );
    for (rel, expected_bytes) in &expected_images {
        assert_eq!(&fs::read(restored_share.join(rel)).unwrap(), expected_bytes);
    }
}
