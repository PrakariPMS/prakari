use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use api::app::{AppState, Mode, router};
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use chrono::DateTime;
use prakari::db::{Clock, Db};
use prakari::demo;
use serde_json::{Value, json};
use tower::ServiceExt;

const PNG_BYTES: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D', b'R',
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, b'I', b'D', b'A', b'T', 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N', b'D', 0xAE,
    0x42, 0x60, 0x82,
];
const HTML_BYTES: &[u8] = b"<!doctype html><html><body><script>alert(1)</script></body></html>";
const MISSING_ID: &str = "01JD00000000000000000099ZZ";
const FRONT_DESK_USER: &str = demo::DEMO_STOCK_FRONT_DESK_USER_ID;
const OWNER_USER: &str = "01JD0000000000000000000013";
const TECH_USER: &str = "01JD0000000000000000000022";

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

struct ShareDir {
    root: PathBuf,
}

impl ShareDir {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "prakari-api-card-scan-{}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir_all(&root).unwrap();
        ShareDir { root }
    }

    fn write(&self, relative: &str, bytes: &[u8]) {
        let path = self.root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
}

impl Drop for ShareDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    bytes: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.bytes).unwrap()
    }

    fn header(&self, name: header::HeaderName) -> Option<&str> {
        self.headers.get(name).and_then(|value| value.to_str().ok())
    }
}

struct Harness {
    app: Router,
    share: ShareDir,
    patient_id: String,
    person_id: String,
    chart_folder: String,
    other_patient_id: String,
    plan_a: String,
    plan_b: String,
    cookie_fd: String,
    cookie_owner: String,
    cookie_tech: String,
}

impl Harness {
    async fn new() -> Self {
        let share = ShareDir::new();
        let fixed = DateTime::parse_from_rfc3339("2026-04-15T16:30:00.000Z").unwrap();
        let mut db = Db::create_prakari_in_memory(Clock::Fixed(fixed)).unwrap();
        demo::seed_demo_today(&db, &demo::EVERY_WEEKDAY).unwrap();
        db.set_share_root(share.root.clone());
        let (patient_id, person_id, chart_folder): (String, String, String) = db
            .conn()
            .query_row(
                "SELECT patient.id, patient.person_id, chart.document_folder \
                 FROM patient \
                 JOIN chart ON chart.patient_id = patient.id AND chart.role = 'office' \
                 WHERE NOT EXISTS (SELECT 1 FROM coverage WHERE coverage.chart_id = chart.id) \
                 ORDER BY patient.id LIMIT 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        let other_patient_id: String = db
            .conn()
            .query_row(
                "SELECT id FROM patient WHERE id <> ?1 ORDER BY id LIMIT 1",
                [&patient_id],
                |row| row.get(0),
            )
            .unwrap();
        let plans: Vec<String> = {
            let mut stmt = db
                .conn()
                .prepare("SELECT id FROM insurance_plan ORDER BY id LIMIT 2")
                .unwrap();
            stmt.query_map([], |row| row.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        let store = Store::spawn(db);
        let app = router(AppState::new(store, Mode::Demo), None);
        let cookie_fd = sign_in(&app, FRONT_DESK_USER).await;
        let cookie_owner = sign_in(&app, OWNER_USER).await;
        let cookie_tech = sign_in(&app, TECH_USER).await;
        Harness {
            app,
            share,
            patient_id,
            person_id,
            chart_folder,
            other_patient_id,
            plan_a: plans[0].clone(),
            plan_b: plans[1].clone(),
            cookie_fd,
            cookie_owner,
            cookie_tech,
        }
    }

    async fn get(&self, path: &str, cookie: &str) -> Reply {
        send(
            &self.app,
            Request::builder()
                .method(Method::GET)
                .uri(path)
                .header(header::COOKIE, cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
    }

    async fn post(&self, path: &str, cookie: &str, body: Value) -> Reply {
        send(
            &self.app,
            Request::builder()
                .method(Method::POST)
                .uri(path)
                .header(header::COOKIE, cookie)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
    }
}

async fn send(app: &Router, request: Request<Body>) -> Reply {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec();
    Reply {
        status,
        headers,
        bytes,
    }
}

async fn sign_in(app: &Router, user_id: &str) -> String {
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
        .header(header::SET_COOKIE)
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

#[tokio::test]
async fn front_desk_scans_new_card_verifies_future_plan_and_downloads_card_with_security_headers() {
    let h = Harness::new().await;
    let card_path = format!("{}/new-card.png", h.chart_folder);
    h.share.write(&card_path, PNG_BYTES);

    let prior = h
        .post(
            &format!("/api/patients/{}/coverage", h.patient_id),
            &h.cookie_fd,
            json!({
                "idempotency_key": "prior-cov",
                "insurance_plan_id": h.plan_a,
                "subscriber_person_id": h.person_id,
                "subscriber_relationship": "self",
                "member_id": "OLD-1",
                "ordinal": "primary",
                "effective_from": "2026-01-01",
            }),
        )
        .await;
    assert_eq!(prior.status, StatusCode::OK);
    let prior_id = prior.json()["coverage_id"].as_str().unwrap().to_string();

    let files = h
        .get(
            &format!("/api/patients/{}/coverage-cards/files", h.patient_id),
            &h.cookie_fd,
        )
        .await;
    assert_eq!(files.status, StatusCode::OK);
    assert_eq!(files.json(), json!([card_path]));

    let scanned = h
        .post(
            &format!("/api/patients/{}/coverage-cards", h.patient_id),
            &h.cookie_fd,
            json!({
                "idempotency_key": "scan-1",
                "relative_path": card_path,
                "side": "front",
                "insurance_plan_id": h.plan_b,
                "subscriber_person_id": h.person_id,
                "subscriber_relationship": "self",
                "member_id": "NEW-2",
                "ordinal": "primary",
                "effective_from": "2026-05-01",
            }),
        )
        .await;
    assert_eq!(scanned.status, StatusCode::CREATED);
    let new_coverage_id = scanned.json()["coverage_id"].as_str().unwrap().to_string();
    let document_id = scanned.json()["document_id"].as_str().unwrap().to_string();
    assert_ne!(new_coverage_id, prior_id);

    let verified = h
        .post(
            &format!(
                "/api/patients/{}/coverage/{new_coverage_id}/verifications",
                h.patient_id
            ),
            &h.cookie_fd,
            json!({
                "idempotency_key": "ver-future",
                "outcome": "benefits_confirmed",
                "verified_on": "2026-04-15",
                "source": "portal",
                "reference": "PRE-VER-1",
            }),
        )
        .await;
    assert_eq!(verified.status, StatusCode::OK);

    let reg = h
        .get(
            &format!("/api/patients/{}/registration", h.patient_id),
            &h.cookie_owner,
        )
        .await;
    assert_eq!(reg.status, StatusCode::OK);
    let coverages = reg.json()["coverage"].as_array().unwrap().clone();
    assert_eq!(coverages.len(), 2);
    assert_eq!(coverages[0]["coverage_id"], json!(prior_id));
    assert_eq!(coverages[0]["effective_to"], json!("2026-05-01"));
    assert_eq!(coverages[0]["card_documents"], json!([]));
    assert_eq!(coverages[1]["coverage_id"], json!(new_coverage_id));
    assert_eq!(
        coverages[1]["card_documents"][0]["document_id"],
        json!(document_id)
    );
    assert_eq!(coverages[1]["card_documents"][0]["side"], json!("front"));
    assert_eq!(
        coverages[1]["card_documents"][0]["file_name"],
        json!("new-card.png")
    );
    assert_eq!(
        coverages[1]["card_documents"][0]["media_type"],
        json!("image/png")
    );
    assert_eq!(
        coverages[1]["verifications"][0]["reference"],
        json!("PRE-VER-1")
    );

    let file_path = format!(
        "/api/patients/{}/coverage/{new_coverage_id}/cards/{document_id}",
        h.patient_id
    );
    let file = h.get(&file_path, &h.cookie_owner).await;
    assert_eq!(file.status, StatusCode::OK);
    assert_eq!(file.bytes, PNG_BYTES);
    assert_eq!(file.header(header::CONTENT_TYPE), Some("image/png"));
    assert_eq!(file.header(header::X_CONTENT_TYPE_OPTIONS), Some("nosniff"));
    assert_eq!(
        file.header(header::CONTENT_SECURITY_POLICY),
        Some("sandbox")
    );
    assert_eq!(
        file.header(header::CACHE_CONTROL),
        Some("private, no-store")
    );

    let foreign = h
        .get(
            &format!(
                "/api/patients/{}/coverage/{new_coverage_id}/cards/{document_id}",
                h.other_patient_id
            ),
            &h.cookie_owner,
        )
        .await;
    let missing = h
        .get(
            &format!(
                "/api/patients/{}/coverage/{MISSING_ID}/cards/{MISSING_ID}",
                h.patient_id
            ),
            &h.cookie_owner,
        )
        .await;
    assert_eq!(foreign.status, StatusCode::NOT_FOUND);
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    assert_eq!(foreign.bytes, missing.bytes);
    assert_eq!(
        foreign.header(header::X_CONTENT_TYPE_OPTIONS),
        Some("nosniff")
    );
    assert_eq!(
        foreign.header(header::CONTENT_SECURITY_POLICY),
        Some("sandbox")
    );

    let denied_download = h.get(&file_path, &h.cookie_tech).await;
    assert_eq!(denied_download.status, StatusCode::FORBIDDEN);
    assert_eq!(
        denied_download.header(header::X_CONTENT_TYPE_OPTIONS),
        Some("nosniff")
    );
    assert_eq!(
        denied_download.header(header::CONTENT_SECURITY_POLICY),
        Some("sandbox")
    );
}

#[tokio::test]
async fn scan_card_refuses_unsupported_media_type_and_denies_caller_without_patient_edit() {
    let h = Harness::new().await;
    let html_path = format!("{}/bad.html", h.chart_folder);
    h.share.write(&html_path, HTML_BYTES);

    let denied_files = h
        .get(
            &format!("/api/patients/{}/coverage-cards/files", h.patient_id),
            &h.cookie_owner,
        )
        .await;
    assert_eq!(denied_files.status, StatusCode::FORBIDDEN);

    let denied_post = h
        .post(
            &format!("/api/patients/{}/coverage-cards", h.patient_id),
            &h.cookie_owner,
            json!({
                "idempotency_key": "bil-scan",
                "relative_path": html_path,
                "side": "front",
                "insurance_plan_id": h.plan_a,
                "subscriber_person_id": h.person_id,
                "subscriber_relationship": "self",
                "ordinal": "primary",
                "effective_from": "2026-04-15",
            }),
        )
        .await;
    assert_eq!(denied_post.status, StatusCode::FORBIDDEN);

    let bad_type = h
        .post(
            &format!("/api/patients/{}/coverage-cards", h.patient_id),
            &h.cookie_fd,
            json!({
                "idempotency_key": "fd-html-scan",
                "relative_path": html_path,
                "side": "front",
                "insurance_plan_id": h.plan_a,
                "subscriber_person_id": h.person_id,
                "subscriber_relationship": "self",
                "ordinal": "primary",
                "effective_from": "2026-04-15",
            }),
        )
        .await;
    assert_eq!(bad_type.status, StatusCode::CONFLICT);
    assert_eq!(
        bad_type.json(),
        json!({
            "error": "unsupported_card_media_type",
            "message": "Choose a PNG, JPEG, WebP, or PDF file for the insurance card.",
        })
    );
}
