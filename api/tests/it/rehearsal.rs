use std::fs;
use std::path::Path;

use api::admin;
use api::app::{AppState, Mode, router};
use api::export;
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use chrono::NaiveDate;
use prakari::backup;
use prakari::db::{Clock, Db};
use prakari::demo::{self, DEMO_BILLING_USER_ID, DEMO_OFFICE_ID, DEMO_USER_ID, EVERY_WEEKDAY};
use prakari::documents::{DocumentKind, NewDocument, register_document};
use prakari::sha256::sha256_hex;
use serde_json::{Value, json};
use tower::ServiceExt;

use crate::common::unique_temp_dir;

struct Reply {
    status: StatusCode,
    headers: axum::http::HeaderMap,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }
}

async fn send(app: &Router, request: Request<Body>) -> Reply {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec();
    Reply {
        status,
        headers,
        body,
    }
}

async fn sign_in_demo(app: &Router, user_id: &str) -> String {
    let reply = send(
        app,
        Request::builder()
            .method(Method::POST)
            .uri("/api/session")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json!({ "user_id": user_id }).to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    reply
        .headers
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

fn copy_dir_recursive(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for entry in fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        if src_path.is_dir() {
            copy_dir_recursive(&src_path, &dst_path);
        } else {
            fs::copy(&src_path, &dst_path).unwrap();
        }
    }
}

#[tokio::test]
async fn exit_package_round_trip_restore_boots_server_with_zero_checksum_or_ar_variance() {
    let dir = unique_temp_dir("exit-package-roundtrip");
    let source_db_path = dir.join("source.sqlite");
    let source_share = dir.join("source-share");
    let export_dir = dir.join("exit-package");
    let restored_dir = dir.join("restored-server");
    let restored_db_path = restored_dir.join("prakari.sqlite");
    let restored_share = restored_dir.join("documents");
    fs::create_dir_all(&source_share).unwrap();

    let radiograph_bytes = b"PNG-EXIT-PACKAGE-RADIOGRAPH-TOOTH-14-BYTES";

    let (patient_id, chart_id, doc_id, source_ar_cents) = {
        let mut db = Db::create_prakari_file(&source_db_path, Clock::System).unwrap();
        demo::seed_demo(
            &db,
            NaiveDate::from_ymd_opt(2026, 12, 2).unwrap(),
            &EVERY_WEEKDAY,
        )
        .unwrap();
        let seeded_paths: Vec<String> = db
            .conn()
            .prepare("SELECT relative_path FROM document ORDER BY id")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        for relative_path in seeded_paths {
            let full = source_share.join(&relative_path);
            fs::create_dir_all(full.parent().unwrap()).unwrap();
            fs::write(&full, demo::DEMO_RADIOGRAPH_BYTES).unwrap();
        }
        db.set_share_root(source_share.clone());
        let (patient_id, chart_id, document_folder): (String, String, String) = db
            .conn()
            .query_row(
                "SELECT patient.id, chart.id, chart.document_folder FROM patient \
                 JOIN chart ON chart.patient_id = patient.id AND chart.role = 'office' \
                 ORDER BY patient.id LIMIT 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        fs::create_dir_all(source_share.join(&document_folder)).unwrap();
        let rel_path = format!("{document_folder}/radiograph-tooth-14.png");
        fs::write(source_share.join(&rel_path), radiograph_bytes).unwrap();
        let clinician_id = "01JD0000000000000000000012";
        let doc_id = register_document(
            &db,
            &prakari::commands::CommandRequest {
                user_id: clinician_id,
                idempotency_key: "rehearsal-doc-1",
                request_hash: "rehearsal-doc-1",
            },
            &NewDocument {
                chart_id: &chart_id,
                kind: DocumentKind::Radiograph,
                teeth: &["14"],
                procedure_id: None,
                provider_id: None,
                relative_path: &rel_path,
                acquired_on: Some(NaiveDate::from_ymd_opt(2026, 12, 2).unwrap()),
            },
        )
        .unwrap();
        let ar_cents: i64 = db
            .conn()
            .query_row(
                "SELECT COALESCE(SUM(line.debit_cents - line.credit_cents), 0) \
                 FROM journal_line line \
                 JOIN account ON account.id = line.account_id \
                 WHERE account.role = 'accounts_receivable'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        (patient_id, chart_id, doc_id, ar_cents)
    };

    let export_report = export::export(
        &source_db_path,
        Some(&source_share),
        &export_dir,
        Clock::System,
    )
    .unwrap();
    assert!(
        export_report.problems().is_empty(),
        "export problems: {:?}",
        export_report.problems()
    );

    let verify_cmd = admin::parse([
        "verify-export".to_string(),
        "--from".to_string(),
        export_dir.to_string_lossy().to_string(),
    ])
    .unwrap();
    let verify_summary = admin::run(&verify_cmd, "", Clock::System).unwrap();
    assert!(verify_summary.contains("integrity=ok"));
    assert!(verify_summary.contains("checksum_mismatches=0"));
    assert!(verify_summary.contains("ar_variance_cents=0"));

    let verify_report = export::verify_export(&export_dir, Clock::System).unwrap();
    assert!(verify_report.integrity_ok);
    assert_eq!(verify_report.checksum_mismatches, 0);
    assert_eq!(verify_report.missing_files, 0);
    assert_eq!(verify_report.association_mismatches, 0);
    assert_eq!(verify_report.foreign_key_violations, 0);
    assert_eq!(verify_report.ar_variance_cents, 0);
    assert_eq!(verify_report.accounts_receivable_cents, source_ar_cents);
    assert_eq!(verify_report.debits_cents, verify_report.credits_cents);
    assert!(verify_report.documents_verified >= 1);

    fs::create_dir_all(&restored_dir).unwrap();
    fs::copy(export_dir.join(export::DATABASE_FILE), &restored_db_path).unwrap();
    copy_dir_recursive(&export_dir.join(export::DOCUMENTS_FOLDER), &restored_share);

    let mut restored_db = Db::open_prakari(&restored_db_path, Clock::System).unwrap();
    restored_db.set_share_root(restored_share.clone());
    let restored_store = Store::spawn(restored_db);
    let app = router(AppState::new(restored_store.clone(), Mode::Demo), None);

    let clinician_cookie = sign_in_demo(&app, "01JD0000000000000000000012").await;
    let billing_cookie = sign_in_demo(&app, DEMO_BILLING_USER_ID).await;

    let docs_reply = send(
        &app,
        Request::builder()
            .method(Method::GET)
            .uri(format!("/api/charts/{chart_id}/documents"))
            .header("cookie", &clinician_cookie)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(docs_reply.status, StatusCode::OK);
    let docs_json = docs_reply.json();
    assert!(
        docs_json
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["id"] == json!(doc_id))
    );

    let file_reply = send(
        &app,
        Request::builder()
            .method(Method::GET)
            .uri(format!("/api/charts/{chart_id}/documents/{doc_id}/file"))
            .header("cookie", &clinician_cookie)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(file_reply.status, StatusCode::OK);
    assert_eq!(file_reply.body.as_slice(), radiograph_bytes);

    let ledger_reply = send(
        &app,
        Request::builder()
            .method(Method::GET)
            .uri(format!("/api/patients/{patient_id}/ledger"))
            .header("cookie", &billing_cookie)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(ledger_reply.status, StatusCode::OK);

    let restored_ar_cents: i64 = restored_store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT COALESCE(SUM(line.debit_cents - line.credit_cents), 0) \
                     FROM journal_line line \
                     JOIN account ON account.id = line.account_id \
                     WHERE account.role = 'accounts_receivable'",
                    [],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(restored_ar_cents, source_ar_cents);

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn concurrent_workload_interrupted_request_restart_and_upgrade_rehearsal() {
    let dir = unique_temp_dir("concurrent-recovery-rehearsal");
    fs::create_dir_all(&dir).unwrap();
    let db_path = dir.join("office.sqlite");

    let (patient_id, chart_id, initial_receipt_count) = {
        let db = Db::create_prakari_file(&db_path, Clock::System).unwrap();
        demo::seed_demo(
            &db,
            NaiveDate::from_ymd_opt(2026, 12, 2).unwrap(),
            &EVERY_WEEKDAY,
        )
        .unwrap();
        let (patient_id, chart_id) = db
            .conn()
            .query_row(
                "SELECT patient.id, chart.id FROM patient \
                 JOIN chart ON chart.patient_id = patient.id AND chart.role = 'office' \
                 ORDER BY patient.id LIMIT 1",
                [],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .unwrap();
        let initial_receipt_count: i64 = db
            .conn()
            .query_row("SELECT COUNT(*) FROM receipt", [], |row| row.get(0))
            .unwrap();
        (patient_id, chart_id, initial_receipt_count)
    };

    let note_idem_key = "rehearsal-interrupted-note-key-1";
    let payment_idem_key = "rehearsal-interrupted-payment-key-1";
    let note_text = "S: Concurrent operatory note under LAN retry rehearsal.";

    let pre_restart_note_count: usize;
    let pre_restart_payment_count: i64;
    {
        let store = Store::spawn(Db::open_prakari(&db_path, Clock::System).unwrap());
        let app = router(AppState::new(store.clone(), Mode::Demo), None);

        let clinician_cookie = sign_in_demo(&app, "01JD0000000000000000000012").await;
        let billing_cookie = sign_in_demo(&app, DEMO_BILLING_USER_ID).await;
        let front_desk_cookie = sign_in_demo(&app, DEMO_USER_ID).await;
        let manager_cookie = sign_in_demo(&app, "01JD0000000000000000000015").await;

        let seat_clinician_1 = {
            let app = app.clone();
            let cookie = clinician_cookie.clone();
            let chart = chart_id.clone();
            tokio::spawn(async move {
                send(
                    &app,
                    Request::builder()
                        .method(Method::POST)
                        .uri(format!("/api/charts/{chart}/commands"))
                        .header(header::CONTENT_TYPE, "application/json")
                        .header("cookie", &cookie)
                        .body(Body::from(
                            json!({
                                "idempotency_key": note_idem_key,
                                "commands": [{
                                    "command": "add_note_revision",
                                    "body": note_text,
                                    "teeth": []
                                }]
                            })
                            .to_string(),
                        ))
                        .unwrap(),
                )
                .await
            })
        };

        let seat_clinician_retry = {
            let app = app.clone();
            let cookie = clinician_cookie.clone();
            let chart = chart_id.clone();
            tokio::spawn(async move {
                send(
                    &app,
                    Request::builder()
                        .method(Method::POST)
                        .uri(format!("/api/charts/{chart}/commands"))
                        .header(header::CONTENT_TYPE, "application/json")
                        .header("cookie", &cookie)
                        .body(Body::from(
                            json!({
                                "idempotency_key": note_idem_key,
                                "commands": [{
                                    "command": "add_note_revision",
                                    "body": note_text,
                                    "teeth": []
                                }]
                            })
                            .to_string(),
                        ))
                        .unwrap(),
                )
                .await
            })
        };

        let seat_billing = {
            let app = app.clone();
            let cookie = billing_cookie.clone();
            let patient = patient_id.clone();
            tokio::spawn(async move {
                let mut statuses = Vec::new();
                for _ in 0..2 {
                    let reply = send(
                        &app,
                        Request::builder()
                            .method(Method::POST)
                            .uri(format!("/api/patients/{patient}/receipts"))
                            .header(header::CONTENT_TYPE, "application/json")
                            .header("cookie", &cookie)
                            .body(Body::from(
                                json!({
                                    "idempotency_key": payment_idem_key,
                                    "amount_cents": 5000,
                                    "tender": "card"
                                })
                                .to_string(),
                            ))
                            .unwrap(),
                    )
                    .await;
                    statuses.push(reply.status);
                }
                statuses
            })
        };

        let seat_front_desk = {
            let app = app.clone();
            let cookie = front_desk_cookie.clone();
            tokio::spawn(async move {
                send(
                    &app,
                    Request::builder()
                        .method(Method::GET)
                        .uri(format!(
                            "/api/day-book?office_id={DEMO_OFFICE_ID}&date=2026-12-02"
                        ))
                        .header("cookie", &cookie)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
            })
        };

        let seat_manager = {
            let app = app.clone();
            let cookie = manager_cookie.clone();
            tokio::spawn(async move {
                send(
                    &app,
                    Request::builder()
                        .method(Method::GET)
                        .uri("/api/reports/production")
                        .header("cookie", &cookie)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
            })
        };

        let (r1, r2, rb, rfd, rm) = tokio::join!(
            seat_clinician_1,
            seat_clinician_retry,
            seat_billing,
            seat_front_desk,
            seat_manager
        );
        assert_eq!(r1.unwrap().status, StatusCode::OK);
        assert_eq!(r2.unwrap().status, StatusCode::OK);
        let billing_statuses = rb.unwrap();
        assert!(
            billing_statuses
                .iter()
                .all(|s| *s == StatusCode::OK || *s == StatusCode::CREATED),
            "unexpected billing statuses: {billing_statuses:?}"
        );
        assert_eq!(rfd.unwrap().status, StatusCode::OK);
        assert_eq!(rm.unwrap().status, StatusCode::OK);

        let notes_reply = send(
            &app,
            Request::builder()
                .method(Method::GET)
                .uri(format!("/api/charts/{chart_id}/notes"))
                .header("cookie", &clinician_cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(notes_reply.status, StatusCode::OK);
        let matching_notes = notes_reply
            .json()
            .as_array()
            .unwrap()
            .iter()
            .filter(|note| note["body"] == json!(note_text))
            .count();
        assert_eq!(matching_notes, 1);
        pre_restart_note_count = notes_reply.json().as_array().unwrap().len();

        pre_restart_payment_count = store
            .call(|db| {
                db.conn()
                    .query_row("SELECT COUNT(*) FROM receipt", [], |row| row.get(0))
                    .unwrap()
            })
            .await
            .unwrap();
        assert_eq!(pre_restart_payment_count, initial_receipt_count + 1);
    }

    let pre_upgrade_tmp = dir.join("office.sqlite.pre-v1.tmp");
    let pre_upgrade_backup = dir.join("office.sqlite.pre-v1");
    backup::backup(&db_path, &pre_upgrade_tmp, Clock::System.now()).unwrap();
    fs::rename(&pre_upgrade_tmp, &pre_upgrade_backup).unwrap();

    let release_v1 = dir.join("releases").join("1.0.0");
    let release_v2 = dir.join("releases").join("1.1.0");
    fs::create_dir_all(&release_v1).unwrap();
    fs::create_dir_all(&release_v2).unwrap();
    let v2_artifact = b"prakari-server-1.1.0-signed-bundle";
    let v2_sha = sha256_hex(v2_artifact);
    fs::write(release_v2.join("bundle.tar.gz"), v2_artifact).unwrap();
    let current_path = dir.join("current.json");
    let staged_state = json!({
        "format": 1,
        "active": "1.0.0",
        "active_seq": 10,
        "previous": null,
        "pending": "1.1.0",
        "pending_attempts": 1,
        "failed_version": null,
        "pending_sha256": v2_sha,
    });
    fs::write(
        &current_path,
        serde_json::to_vec_pretty(&staged_state).unwrap(),
    )
    .unwrap();
    let verified_sha = sha256_hex(&fs::read(release_v2.join("bundle.tar.gz")).unwrap());
    assert_eq!(
        verified_sha,
        staged_state["pending_sha256"].as_str().unwrap()
    );

    let promoted_state = json!({
        "format": 1,
        "active": "1.1.0",
        "active_seq": 11,
        "previous": "1.0.0",
        "pending": null,
        "pending_attempts": 0,
        "failed_version": null,
    });
    let current_tmp = dir.join("current.json.tmp");
    fs::write(
        &current_tmp,
        serde_json::to_vec_pretty(&promoted_state).unwrap(),
    )
    .unwrap();
    fs::rename(&current_tmp, &current_path).unwrap();

    let restarted_store = Store::spawn(Db::open_prakari(&db_path, Clock::System).unwrap());
    let restarted_app = router(AppState::new(restarted_store.clone(), Mode::Demo), None);
    let clinician_cookie = sign_in_demo(&restarted_app, "01JD0000000000000000000012").await;
    let billing_cookie = sign_in_demo(&restarted_app, DEMO_BILLING_USER_ID).await;

    let post_restart_retry_note = send(
        &restarted_app,
        Request::builder()
            .method(Method::POST)
            .uri(format!("/api/charts/{chart_id}/commands"))
            .header(header::CONTENT_TYPE, "application/json")
            .header("cookie", &clinician_cookie)
            .body(Body::from(
                json!({
                    "idempotency_key": note_idem_key,
                    "commands": [{
                        "command": "add_note_revision",
                        "body": note_text,
                        "teeth": []
                    }]
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(post_restart_retry_note.status, StatusCode::OK);

    let post_restart_retry_payment = send(
        &restarted_app,
        Request::builder()
            .method(Method::POST)
            .uri(format!("/api/patients/{patient_id}/receipts"))
            .header(header::CONTENT_TYPE, "application/json")
            .header("cookie", &billing_cookie)
            .body(Body::from(
                json!({
                    "idempotency_key": payment_idem_key,
                    "amount_cents": 5000,
                    "tender": "card"
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert!(
        post_restart_retry_payment.status == StatusCode::OK
            || post_restart_retry_payment.status == StatusCode::CREATED
    );

    let post_notes = send(
        &restarted_app,
        Request::builder()
            .method(Method::GET)
            .uri(format!("/api/charts/{chart_id}/notes"))
            .header("cookie", &clinician_cookie)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(
        post_notes.json().as_array().unwrap().len(),
        pre_restart_note_count
    );

    let post_payment_count: i64 = restarted_store
        .call(|db| {
            db.conn()
                .query_row("SELECT COUNT(*) FROM receipt", [], |row| row.get(0))
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(post_payment_count, pre_restart_payment_count);

    let backup_db = Db::open_prakari_for_reading(&pre_upgrade_backup, Clock::System).unwrap();
    let backup_integrity: String = backup_db
        .conn()
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .unwrap();
    assert_eq!(backup_integrity, "ok");

    let _ = fs::remove_dir_all(&dir);
}
