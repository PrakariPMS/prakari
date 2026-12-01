use std::fs;
use std::path::PathBuf;

use api::app::{AppState, Mode, router};
use api::startup;
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use prakari::db::{Clock, Db};
use prakari::demo;
use prakari::migrations::STEPS;
use prakari::sha256::sha256_hex;
use serde_json::{Value, json};
use tower::ServiceExt;

use crate::common::{TempDir, TempPath, unique_temp_dir};

const FIRST_USER: u64 = 7_000_000;
const MISSING: &str = "01JD00000000000000000099ZZ";
const MALFORMED: &str = "not-an-id";
const BITEWING_BYTES: &[u8] = b"bitewing bytes";
const PANO_BYTES: &[u8] = b"panoramic bytes";
const SECRET_BYTES: &[u8] = b"secret bytes";
const FORGED_ID: &str = "01JD0000000000000000000F01";
const DEMO_DENTIST_ID: &str = "01JD0000000000000000000030";
const DEMO_DENTIST_NAME: &str = "Dr. Naomi Abernathy";
const RECORDER_PERMISSIONS: [&str; 3] = ["chart.view", "chart.record", "chart.correct_any"];

fn office_file(name: &str) -> TempPath {
    let path = unique_temp_dir(name).file("office.sqlite");
    Db::create_prakari_file(&path, Clock::System).unwrap();
    path
}

#[tokio::test]
async fn database_store_gives_the_database_the_share_directory_it_was_told() {
    let path = office_file("share_root");
    let share = path.with_file_name("share");
    fs::create_dir(&share).unwrap();
    let store = startup::database_store(&path, Clock::System, STEPS, Some(&share)).unwrap();
    let root: Option<PathBuf> = store
        .call(|db| db.share_root().map(PathBuf::from))
        .await
        .unwrap();
    assert_eq!(root, Some(share));
}

#[tokio::test]
async fn database_store_without_a_share_leaves_the_root_unset() {
    let path = office_file("no_share_root");
    let store = startup::database_store(&path, Clock::System, STEPS, None).unwrap();
    let root: Option<PathBuf> = store
        .call(|db| db.share_root().map(PathBuf::from))
        .await
        .unwrap();
    assert_eq!(root, None);
}

#[test]
fn database_store_refuses_a_share_that_is_not_a_directory() {
    let path = office_file("share_not_directory");
    let missing = path.with_file_name("nowhere");
    let failure = startup::database_store(&path, Clock::System, STEPS, Some(&missing))
        .err()
        .expect("a missing share must stop startup");
    assert_eq!(
        failure.to_string(),
        format!("--share {} is not a directory", missing.display())
    );
}

#[tokio::test]
async fn demo_store_gives_the_demo_database_the_share_directory_it_was_told() {
    let share = unique_temp_dir("demo_share_root");
    let store = startup::demo_store_sharing(Some(&*share), &prakari::demo::EVERY_WEEKDAY).unwrap();
    let root: Option<PathBuf> = store
        .call(|db| db.share_root().map(PathBuf::from))
        .await
        .unwrap();
    assert_eq!(root, Some(share.to_path_buf()));
}

#[test]
fn demo_store_refuses_a_share_that_is_not_a_directory() {
    let parent = unique_temp_dir("demo_share_missing");
    let missing = parent.join("nowhere");
    let failure = startup::demo_store_sharing(Some(&missing), &prakari::demo::EVERY_WEEKDAY)
        .err()
        .expect("a missing share must stop startup");
    assert_eq!(
        failure.to_string(),
        format!("--share {} is not a directory", missing.display())
    );
}

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }
}

struct Office {
    app: Router,
    store: Store,
    share: TempDir,
    chart_id: String,
    patient_id: String,
    procedure_id: String,
    other_chart_procedure_id: String,
    recorder: String,
    viewer: String,
}

fn request(method: Method, path: &str, cookie: &str, body: Option<Value>) -> Request<Body> {
    let builder = Request::builder()
        .method(method)
        .uri(path)
        .header(header::COOKIE, cookie);
    match body {
        Some(body) => builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    }
}

fn text(db: &Db, sql: &str) -> String {
    db.conn().query_row(sql, [], |row| row.get(0)).unwrap()
}

fn create_user(db: &Db, number: u64, permissions: &[&str]) -> String {
    let id = format!("01JD{number:022}");
    let conn = db.conn();
    conn.execute("INSERT INTO user (id, name) VALUES (?1, 'Fixture')", [&id])
        .unwrap();
    conn.execute("INSERT INTO role (id, name) VALUES (?1, 'Fixture')", [&id])
        .unwrap();
    conn.execute(
        "INSERT INTO user_role (id, user_id, role_id, effective_from) \
         VALUES (?1, ?1, ?1, '2000-01-01')",
        [&id],
    )
    .unwrap();
    for permission in permissions {
        conn.execute(
            "INSERT INTO role_permission (role_id, permission) VALUES (?1, ?2)",
            [id.as_str(), *permission],
        )
        .unwrap();
    }
    id
}

async fn office() -> Office {
    let share = unique_temp_dir("document_share");
    let mut db = Db::create_prakari_in_memory(Clock::System).unwrap();
    demo::seed_demo_today(&db, &demo::EVERY_WEEKDAY).unwrap();
    db.set_share_root(share.to_path_buf());
    let chart_id = text(
        &db,
        "SELECT chart_id FROM procedure GROUP BY chart_id ORDER BY COUNT(*) DESC LIMIT 1",
    );
    let patient_id = text(
        &db,
        &format!("SELECT patient_id FROM chart WHERE id = '{chart_id}'"),
    );
    let procedure_id = text(
        &db,
        &format!("SELECT id FROM procedure WHERE chart_id = '{chart_id}' LIMIT 1"),
    );
    let other_chart_procedure_id = text(
        &db,
        &format!("SELECT id FROM procedure WHERE chart_id <> '{chart_id}' LIMIT 1"),
    );
    let recorder = create_user(&db, FIRST_USER, &RECORDER_PERMISSIONS);
    let viewer = create_user(&db, FIRST_USER + 1, &["chart.view"]);
    let store = Store::spawn(db);
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    Office {
        app,
        store,
        share,
        chart_id,
        patient_id,
        procedure_id,
        other_chart_procedure_id,
        recorder,
        viewer,
    }
}

impl Office {
    async fn send(&self, request: Request<Body>) -> Reply {
        let response = self.app.clone().oneshot(request).await.unwrap();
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

    async fn sign_in(&self, user_id: &str) -> String {
        let reply = self
            .app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/session")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(json!({ "user_id": user_id }).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(reply.status(), StatusCode::OK);
        reply
            .headers()
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string()
    }

    async fn get(&self, cookie: &str, path: &str) -> Reply {
        self.send(request(Method::GET, path, cookie, None)).await
    }

    async fn register(&self, cookie: &str, key: &str, command: Value) -> Reply {
        self.send(request(
            Method::POST,
            &format!("/api/charts/{}/commands", self.chart_id),
            cookie,
            Some(json!({ "idempotency_key": key, "commands": [command] })),
        ))
        .await
    }

    fn put(&self, file_name: &str, bytes: &[u8]) -> String {
        let relative = format!("{}/{file_name}", self.chart_id);
        let path = self.share.join(&relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
        relative
    }

    fn register_command(&self, relative_path: &str) -> Value {
        json!({
            "command": "register_document",
            "relative_path": relative_path,
            "kind": "other",
            "teeth": [],
        })
    }

    async fn registered(&self, file_name: &str, bytes: &[u8]) -> String {
        let cookie = self.sign_in(&self.recorder).await;
        let relative = self.put(file_name, bytes);
        let reply = self
            .register(&cookie, file_name, self.register_command(&relative))
            .await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
        self.document_id(&relative).await
    }

    async fn document_id(&self, relative_path: &str) -> String {
        let relative = relative_path.to_string();
        self.store
            .call(move |db| {
                db.conn()
                    .query_row(
                        "SELECT id FROM document WHERE relative_path = ?1",
                        [relative],
                        |row| row.get(0),
                    )
                    .unwrap()
            })
            .await
            .unwrap()
    }

    async fn forge_document(&self, relative_path: &str, bytes: &[u8]) -> String {
        let relative = relative_path.to_string();
        let checksum = sha256_hex(bytes);
        let chart_id = self.chart_id.clone();
        self.store
            .call(move |db| {
                db.conn()
                    .execute(
                        "INSERT INTO document (id, chart_id, relative_path, checksum, kind, \
                                               media_type, status, teeth, last_event_id) \
                         SELECT ?1, ?2, ?3, ?4, 'other', 'image/png', 'registered', '[]', id \
                         FROM chart_event WHERE chart_id = ?2 LIMIT 1",
                        (FORGED_ID, chart_id, relative, checksum),
                    )
                    .unwrap();
            })
            .await
            .unwrap();
        FORGED_ID.to_string()
    }

    async fn file_audit(&self, outcome: &'static str) -> i64 {
        let patient_id = self.patient_id.clone();
        self.store
            .call(move |db| {
                db.conn()
                    .query_row(
                        "SELECT COUNT(*) FROM audit_event WHERE action = 'document_file' \
                         AND outcome = ?1 AND patient_id = ?2",
                        (outcome, patient_id),
                        |row| row.get(0),
                    )
                    .unwrap()
            })
            .await
            .unwrap()
    }

    async fn count(&self, sql: &'static str) -> i64 {
        self.store
            .call(move |db| db.conn().query_row(sql, [], |row| row.get(0)).unwrap())
            .await
            .unwrap()
    }
}

fn refused(reply: &Reply, status: StatusCode, code: &str, message: &str) {
    assert_eq!(
        reply.status,
        status,
        "{}",
        String::from_utf8_lossy(&reply.body)
    );
    assert_eq!(reply.json()["error"], code);
    assert_eq!(reply.json()["message"], message);
}

#[tokio::test]
async fn a_registered_document_lists_with_its_own_links_and_cannot_be_undone() {
    let office = office().await;
    let cookie = office.sign_in(&office.recorder).await;
    let relative = office.put("bitewing.png", BITEWING_BYTES);
    let reply = office
        .register(
            &cookie,
            "link",
            json!({
                "command": "register_document",
                "relative_path": relative,
                "kind": "radiograph",
                "teeth": ["14", "15"],
                "procedure_id": office.procedure_id,
                "provider_id": DEMO_DENTIST_ID,
                "acquired_on": "2026-03-09",
            }),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
    assert_eq!(reply.json()["undoable"], false);
    let listed = office
        .get(
            &cookie,
            &format!("/api/charts/{}/documents", office.chart_id),
        )
        .await;
    assert_eq!(listed.status, StatusCode::OK);
    let documents = listed.json();
    assert_eq!(documents.as_array().unwrap().len(), 1);
    let document = &documents[0];
    assert_eq!(document["id"], office.document_id(&relative).await);
    assert_eq!(document["kind"], "radiograph");
    assert_eq!(document["media_type"], "text/plain");
    assert_eq!(document["status"], "registered");
    assert_eq!(document["teeth"], json!(["14", "15"]));
    assert_eq!(document["procedure_id"], office.procedure_id);
    assert_eq!(document["provider_name"], DEMO_DENTIST_NAME);
    assert_eq!(document["acquired_on"], "2026-03-09");
    let registered_at = document["registered_at"].as_str().unwrap();
    assert_eq!(registered_at.len(), "2026-03-09T12:00:00.000Z".len());
    assert!(registered_at.ends_with('Z'));
}

#[tokio::test]
async fn every_document_kind_registers_as_itself() {
    let office = office().await;
    let cookie = office.sign_in(&office.recorder).await;
    for kind in [
        "radiograph",
        "photo",
        "scan",
        "form",
        "perio_chart",
        "narrative",
        "other",
    ] {
        let relative = office.put(&format!("{kind}.txt"), kind.as_bytes());
        let mut command = office.register_command(&relative);
        command["kind"] = json!(kind);
        let reply = office.register(&cookie, kind, command).await;
        assert_eq!(reply.status, StatusCode::OK, "{kind}: {}", reply.json());
        let stored = office.count_kind(kind).await;
        assert_eq!(stored, 1, "{kind}");
    }
}

impl Office {
    async fn count_kind(&self, kind: &str) -> i64 {
        let chart_id = self.chart_id.clone();
        let kind = kind.to_string();
        self.store
            .call(move |db| {
                db.conn()
                    .query_row(
                        "SELECT COUNT(*) FROM document WHERE chart_id = ?1 AND kind = ?2",
                        [chart_id, kind],
                        |row| row.get(0),
                    )
                    .unwrap()
            })
            .await
            .unwrap()
    }

    async fn chart_document_count(&self) -> i64 {
        let chart_id = self.chart_id.clone();
        self.store
            .call(move |db| {
                db.conn()
                    .query_row(
                        "SELECT COUNT(*) FROM document WHERE chart_id = ?1",
                        [chart_id],
                        |row| row.get(0),
                    )
                    .unwrap()
            })
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn files_route_lists_the_patient_folder_files_that_are_not_registered_yet() {
    let office = office().await;
    let cookie = office.sign_in(&office.viewer).await;
    let kept = office.put("pano.png", PANO_BYTES);
    office.registered("bitewing.png", BITEWING_BYTES).await;
    let reply = office
        .get(
            &cookie,
            &format!("/api/charts/{}/documents/files", office.chart_id),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.json(), json!([kept]));
}

const JPEG_BYTES: &[u8] = &[0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F'];
const PDF_BYTES: &[u8] = b"%PDF-1.4\n1 0 obj\n<<>>\nendobj\n";
const HTML_BYTES: &[u8] = b"<script>alert(document.cookie)</script>";
const SVG_BYTES: &[u8] = b"<?xml version=\"1.0\"?><svg xmlns=\"http://www.w3.org/2000/svg\"><script>alert(1)</script></svg>";

impl Office {
    async fn served(&self, file_name: &str, bytes: &[u8]) -> Reply {
        let document_id = self.registered(file_name, bytes).await;
        let cookie = self.sign_in(&self.viewer).await;
        let reply = self
            .get(&cookie, &format!("/api/documents/{document_id}/file"))
            .await;
        assert_eq!(reply.status, StatusCode::OK);
        assert_eq!(reply.body, bytes);
        assert_eq!(reply.headers[header::CACHE_CONTROL], "private, no-store");
        assert_eq!(reply.headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        reply
    }
}

fn assert_hardened(reply: &Reply) {
    assert_eq!(reply.headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert_eq!(reply.headers[header::CONTENT_SECURITY_POLICY], "sandbox");
}

fn assert_served_as_download(reply: &Reply, file_name: &str) {
    assert_eq!(
        reply.headers[header::CONTENT_TYPE],
        "application/octet-stream"
    );
    assert_eq!(
        reply.headers[header::CONTENT_DISPOSITION],
        format!("attachment; filename=\"{file_name}\"").as_str()
    );
    assert_eq!(reply.headers[header::CONTENT_SECURITY_POLICY], "sandbox");
}

#[tokio::test]
async fn a_file_that_looks_like_html_is_served_as_a_download_never_as_a_page() {
    let office = office().await;
    let reply = office.served("note.html", HTML_BYTES).await;
    assert_served_as_download(&reply, "note.html");
}

#[tokio::test]
async fn an_svg_with_a_script_is_served_as_a_download_never_as_an_image() {
    let office = office().await;
    let reply = office.served("logo.svg", SVG_BYTES).await;
    assert_served_as_download(&reply, "logo.svg");
}

#[tokio::test]
async fn plain_text_is_served_as_a_download() {
    let office = office().await;
    let reply = office.served("bitewing.png", BITEWING_BYTES).await;
    assert_served_as_download(&reply, "bitewing.png");
}

#[tokio::test]
async fn a_jpeg_is_served_inline_with_its_own_type() {
    let office = office().await;
    let reply = office.served("bitewing.jpg", JPEG_BYTES).await;
    assert_eq!(reply.headers[header::CONTENT_TYPE], "image/jpeg");
    assert!(!reply.headers.contains_key(header::CONTENT_DISPOSITION));
    assert_eq!(reply.headers[header::CONTENT_SECURITY_POLICY], "sandbox");
}

#[tokio::test]
async fn a_pdf_is_served_inline_with_its_own_type() {
    let office = office().await;
    let reply = office.served("consent.pdf", PDF_BYTES).await;
    assert_eq!(reply.headers[header::CONTENT_TYPE], "application/pdf");
    assert_eq!(reply.headers[header::CONTENT_SECURITY_POLICY], "sandbox");
    assert!(!reply.headers.contains_key(header::CONTENT_DISPOSITION));
}

#[tokio::test]
async fn a_download_file_name_cannot_break_out_of_the_disposition_header() {
    let office = office().await;
    let reply = office.served("a\"b \u{e9}.html", HTML_BYTES).await;
    assert_eq!(
        reply.headers[header::CONTENT_DISPOSITION],
        "attachment; filename=\"a_b _.html\""
    );
}

#[tokio::test]
async fn each_view_of_a_document_file_writes_exactly_one_read_audit_row_naming_the_patient() {
    let office = office().await;
    let document_id = office.registered("bitewing.png", BITEWING_BYTES).await;
    let cookie = office.sign_in(&office.viewer).await;
    let path = format!("/api/documents/{document_id}/file");
    assert_eq!(office.file_audit("success").await, 0);
    office.get(&cookie, &path).await;
    assert_eq!(office.file_audit("success").await, 1);
    office.get(&cookie, &path).await;
    assert_eq!(office.file_audit("success").await, 2);
}

#[tokio::test]
async fn listing_documents_and_files_writes_one_read_audit_row_each() {
    let office = office().await;
    let cookie = office.sign_in(&office.viewer).await;
    office
        .get(
            &cookie,
            &format!("/api/charts/{}/documents", office.chart_id),
        )
        .await;
    office
        .get(
            &cookie,
            &format!("/api/charts/{}/documents/files", office.chart_id),
        )
        .await;
    assert_eq!(
        office
            .count(
                "SELECT COUNT(*) FROM audit_event WHERE action = 'chart_documents' AND outcome = 'success'"
            )
            .await,
        1
    );
    assert_eq!(
        office
            .count(
                "SELECT COUNT(*) FROM audit_event WHERE action = 'unregistered_files' AND outcome = 'success'"
            )
            .await,
        1
    );
}

#[tokio::test]
async fn a_changed_file_is_refused_with_a_staff_sentence_and_audited_as_failed() {
    let office = office().await;
    let document_id = office.registered("bitewing.png", BITEWING_BYTES).await;
    office.put("bitewing.png", b"tampered");
    let cookie = office.sign_in(&office.viewer).await;
    let reply = office
        .get(&cookie, &format!("/api/documents/{document_id}/file"))
        .await;
    refused(
        &reply,
        StatusCode::CONFLICT,
        "document_changed",
        "This file has changed since it was filed, so it was not opened. Ask the practice manager to check the share.",
    );
    assert_hardened(&reply);
    assert_ne!(reply.body, BITEWING_BYTES);
    assert_ne!(reply.body, b"tampered");
    assert_eq!(office.file_audit("failed").await, 1);
    assert_eq!(office.file_audit("success").await, 0);
}

#[tokio::test]
async fn a_stored_path_that_climbs_out_of_the_share_is_refused() {
    let office = office().await;
    let outside = unique_temp_dir("document_outside");
    fs::write(outside.join("secret.png"), SECRET_BYTES).unwrap();
    let climbing = format!(
        "{}/../../{}/secret.png",
        office.chart_id,
        outside.file_name().unwrap().to_str().unwrap()
    );
    office.put("placeholder.png", PANO_BYTES);
    let document_id = office.forge_document(&climbing, SECRET_BYTES).await;
    let cookie = office.sign_in(&office.viewer).await;
    let reply = office
        .get(&cookie, &format!("/api/documents/{document_id}/file"))
        .await;
    refused(
        &reply,
        StatusCode::CONFLICT,
        "document_outside_share",
        "That file resolves to a place outside the document share, so it was not opened.",
    );
    assert_hardened(&reply);
    assert_ne!(reply.body, SECRET_BYTES);
    assert_eq!(office.file_audit("failed").await, 1);
    assert_eq!(office.file_audit("success").await, 0);
}

#[cfg(unix)]
#[tokio::test]
async fn a_symlink_pointing_out_of_the_share_is_refused() {
    let office = office().await;
    let outside = unique_temp_dir("document_symlink_target");
    fs::write(outside.join("secret.png"), SECRET_BYTES).unwrap();
    let folder = office.share.join(&office.chart_id);
    fs::create_dir_all(&folder).unwrap();
    std::os::unix::fs::symlink(outside.join("secret.png"), folder.join("link.png")).unwrap();
    let document_id = office
        .forge_document(&format!("{}/link.png", office.chart_id), SECRET_BYTES)
        .await;
    let cookie = office.sign_in(&office.viewer).await;
    let reply = office
        .get(&cookie, &format!("/api/documents/{document_id}/file"))
        .await;
    refused(
        &reply,
        StatusCode::CONFLICT,
        "document_outside_share",
        "That file resolves to a place outside the document share, so it was not opened.",
    );
    assert_hardened(&reply);
    assert_ne!(reply.body, SECRET_BYTES);
    assert_eq!(office.file_audit("failed").await, 1);
    assert_eq!(office.file_audit("success").await, 0);
}

#[tokio::test]
async fn a_file_gone_from_the_share_is_refused_and_audited_as_failed() {
    let office = office().await;
    let document_id = office.registered("bitewing.png", BITEWING_BYTES).await;
    fs::remove_file(office.share.join(&office.chart_id).join("bitewing.png")).unwrap();
    let cookie = office.sign_in(&office.viewer).await;
    let reply = office
        .get(&cookie, &format!("/api/documents/{document_id}/file"))
        .await;
    refused(
        &reply,
        StatusCode::CONFLICT,
        "document_file_unreadable",
        "The file is not in the patient's folder or cannot be read. Check the document share.",
    );
    assert_eq!(office.file_audit("failed").await, 1);
    assert_hardened(&reply);
}

#[tokio::test]
async fn unknown_and_malformed_document_ids_are_not_found_for_a_user_who_may_view_charts() {
    let office = office().await;
    let cookie = office.sign_in(&office.viewer).await;
    for id in [MISSING, MALFORMED] {
        let reply = office
            .get(&cookie, &format!("/api/documents/{id}/file"))
            .await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{id}");
        assert_eq!(reply.json(), json!({ "error": "not_found" }));
        assert_hardened(&reply);
    }
    assert_eq!(
        office
            .count("SELECT COUNT(*) FROM audit_event WHERE action = 'document_file'")
            .await,
        0
    );
}

#[tokio::test]
async fn a_user_without_chart_view_gets_the_same_403_and_no_bytes_for_every_kind_of_document_id() {
    let office = office().await;
    let document_id = office.registered("bitewing.png", BITEWING_BYTES).await;
    let nobody = office
        .store
        .call(|db| create_user(db, FIRST_USER + 2, &["chart.record"]))
        .await
        .unwrap();
    let cookie = office.sign_in(&nobody).await;
    let mut bodies = Vec::new();
    for id in [document_id.as_str(), MISSING, MALFORMED] {
        let reply = office
            .get(&cookie, &format!("/api/documents/{id}/file"))
            .await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{id}");
        assert!(!reply.headers.contains_key(header::CACHE_CONTROL), "{id}");
        assert_hardened(&reply);
        assert_ne!(reply.body, BITEWING_BYTES);
        bodies.push(reply.body);
    }
    assert_eq!(bodies[0], bodies[1]);
    assert_eq!(bodies[0], bodies[2]);
    assert_eq!(office.file_audit("success").await, 0);
}

#[tokio::test]
async fn registering_checks_the_permission_before_it_looks_at_the_procedure_or_provider() {
    let office = office().await;
    let cookie = office.sign_in(&office.viewer).await;
    let relative = office.put("bitewing.png", BITEWING_BYTES);
    let procedures = [
        office.procedure_id.as_str(),
        office.other_chart_procedure_id.as_str(),
        MISSING,
        MALFORMED,
    ];
    let providers = [DEMO_DENTIST_ID, MISSING, MALFORMED, DEMO_DENTIST_ID];
    let mut bodies = Vec::new();
    let mut audit_shapes = Vec::new();
    for (index, (procedure_id, provider_id)) in procedures.iter().zip(providers).enumerate() {
        let before = office.denied_register_rows().await;
        let mut command = office.register_command(&relative);
        command["procedure_id"] = json!(procedure_id);
        command["provider_id"] = json!(provider_id);
        let reply = office
            .register(&cookie, &format!("no-permission-{index}"), command)
            .await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{procedure_id}");
        assert_eq!(reply.json(), json!({ "error": "forbidden" }));
        bodies.push(reply.body);
        let after = office.denied_register_rows().await;
        assert_eq!(after.len(), before.len() + 1, "{procedure_id}");
        audit_shapes.push(after.last().unwrap().clone());
    }
    for body in &bodies {
        assert_eq!(body, &bodies[0]);
    }
    assert_eq!(
        audit_shapes[0],
        (
            "register_document".to_string(),
            Some("chart.record".to_string()),
            "denied".to_string(),
            office.patient_id.clone()
        )
    );
    for shape in &audit_shapes {
        assert_eq!(shape, &audit_shapes[0]);
    }
    assert_eq!(office.chart_document_count().await, 0);
}

impl Office {
    async fn denied_register_rows(&self) -> Vec<(String, Option<String>, String, String)> {
        self.store
            .call(|db| {
                db.conn()
                    .prepare(
                        "SELECT action, permission, outcome, patient_id FROM audit_event \
                         WHERE action = 'register_document' AND outcome = 'denied' \
                         ORDER BY position",
                    )
                    .unwrap()
                    .query_map([], |row| {
                        Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
                    })
                    .unwrap()
                    .map(Result::unwrap)
                    .collect()
            })
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn each_document_refusal_has_its_own_code_and_staff_sentence() {
    let office = office().await;
    let cookie = office.sign_in(&office.recorder).await;
    let relative = office.put("bitewing.png", BITEWING_BYTES);
    let entered_in_error = office.entered_in_error_procedure(&cookie).await;
    let table: Vec<(&str, Value, &str, &str)> = vec![
        (
            "procedure entered in error",
            json!({ "procedure_id": entered_in_error }),
            "document_procedure_entered_in_error",
            "That procedure was entered in error, so a document cannot be linked to it.",
        ),
        (
            "unknown provider",
            json!({ "provider_id": MISSING }),
            "document_provider_unknown",
            "That provider was not found. Choose a provider from the list.",
        ),
        (
            "blank tooth",
            json!({ "teeth": ["14", "  "] }),
            "document_tooth_blank",
            "Name each tooth by its number, or leave the teeth empty.",
        ),
        (
            "path with a parent segment",
            json!({ "relative_path": format!("{}/../x.png", office.chart_id) }),
            "document_path_invalid",
            "Choose a file from the patient's folder.",
        ),
        (
            "path in another folder",
            json!({ "relative_path": "someone-else/x.png" }),
            "document_outside_patient_folder",
            "That file is not in this patient's folder.",
        ),
        (
            "file that is not on the share",
            json!({ "relative_path": format!("{}/missing.png", office.chart_id) }),
            "document_file_unreadable",
            "The file is not in the patient's folder or cannot be read. Check the document share.",
        ),
    ];
    for (index, (name, changes, code, message)) in table.into_iter().enumerate() {
        let mut command = office.register_command(&relative);
        for (key, value) in changes.as_object().unwrap() {
            command[key] = value.clone();
        }
        let reply = office
            .register(&cookie, &format!("refusal-{index}"), command)
            .await;
        assert_eq!(reply.status, StatusCode::CONFLICT, "{name}");
        assert_eq!(reply.json()["error"], code, "{name}");
        assert_eq!(reply.json()["message"], message, "{name}");
    }
    assert_eq!(office.chart_document_count().await, 0);
}

impl Office {
    async fn entered_in_error_procedure(&self, cookie: &str) -> String {
        let chart_id = self.chart_id.clone();
        let linked = self.procedure_id.clone();
        let procedure_id: String = self
            .store
            .call(move |db| {
                db.conn()
                    .query_row(
                        "SELECT id FROM procedure WHERE chart_id = ?1 AND id <> ?2 LIMIT 1",
                        (chart_id, linked),
                        |row| row.get(0),
                    )
                    .unwrap()
            })
            .await
            .unwrap();
        let reply = self
            .register(
                cookie,
                "enter-in-error",
                json!({
                    "command": "enter_in_error",
                    "stream": { "procedure": procedure_id },
                    "reason": "Wrong entry",
                }),
            )
            .await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
        procedure_id
    }
}

#[tokio::test]
async fn a_procedure_on_another_chart_is_refused_exactly_like_an_unknown_procedure() {
    let office = office().await;
    let cookie = office.sign_in(&office.recorder).await;
    let relative = office.put("bitewing.png", BITEWING_BYTES);
    let mut unknown = office.register_command(&relative);
    unknown["procedure_id"] = json!(MISSING);
    let mut elsewhere = office.register_command(&relative);
    elsewhere["procedure_id"] = json!(office.other_chart_procedure_id);
    let first = office.register(&cookie, "unknown", unknown).await;
    let second = office.register(&cookie, "elsewhere", elsewhere).await;
    assert_eq!(first.status, StatusCode::NOT_FOUND);
    assert_eq!(first.json(), json!({ "error": "unknown_procedure" }));
    assert_eq!(first.status, second.status);
    assert_eq!(first.body, second.body);
    assert_eq!(office.chart_document_count().await, 0);
}

#[tokio::test]
async fn registering_a_file_already_filed_is_refused_with_its_own_code() {
    let office = office().await;
    let cookie = office.sign_in(&office.recorder).await;
    let relative = office.put("bitewing.png", BITEWING_BYTES);
    let first = office
        .register(&cookie, "first", office.register_command(&relative))
        .await;
    assert_eq!(first.status, StatusCode::OK);
    let second = office
        .register(&cookie, "second", office.register_command(&relative))
        .await;
    refused(
        &second,
        StatusCode::CONFLICT,
        "document_already_registered",
        "That file is already filed on a chart.",
    );
}

#[cfg(unix)]
#[tokio::test]
async fn registering_a_symlink_that_leaves_the_share_is_refused() {
    let office = office().await;
    let cookie = office.sign_in(&office.recorder).await;
    let outside = unique_temp_dir("document_register_symlink");
    fs::write(outside.join("secret.png"), SECRET_BYTES).unwrap();
    let folder = office.share.join(&office.chart_id);
    fs::create_dir_all(&folder).unwrap();
    std::os::unix::fs::symlink(outside.join("secret.png"), folder.join("link.png")).unwrap();
    let reply = office
        .register(
            &cookie,
            "symlink",
            office.register_command(&format!("{}/link.png", office.chart_id)),
        )
        .await;
    refused(
        &reply,
        StatusCode::CONFLICT,
        "document_outside_share",
        "That file resolves to a place outside the document share, so it was not opened.",
    );
    assert_eq!(office.chart_document_count().await, 0);
}

#[tokio::test]
async fn a_server_started_without_a_share_refuses_to_file_documents_with_a_staff_sentence() {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    let (chart_id, user_id) = store
        .call(|db| {
            (
                text(db, "SELECT chart_id FROM procedure LIMIT 1"),
                create_user(db, FIRST_USER, &RECORDER_PERMISSIONS),
            )
        })
        .await
        .unwrap();
    let session = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/session")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({ "user_id": user_id }).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let cookie = session
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let response = app
        .oneshot(request(
            Method::POST,
            &format!("/api/charts/{chart_id}/commands"),
            &cookie,
            Some(json!({
                "idempotency_key": "no-share",
                "commands": [{
                    "command": "register_document",
                    "relative_path": format!("{chart_id}/x.png"),
                    "kind": "other",
                    "teeth": [],
                }],
            })),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await.unwrap()).unwrap();
    assert_eq!(body["error"], "share_not_configured");
    assert_eq!(
        body["message"],
        "This server was started without a document share, so documents cannot be filed or opened. Ask whoever runs the server to start it with --share."
    );
}

const OUTSIDE_FOLDER_SENTENCE: &str = "That file is not in this patient's folder.";

impl Office {
    fn link_into_neighbour(&self, link_name: &str) {
        let neighbour = self.share.join(format!("{}X", self.chart_id));
        fs::create_dir_all(&neighbour).unwrap();
        fs::write(neighbour.join("secret.png"), SECRET_BYTES).unwrap();
        let folder = self.share.join(&self.chart_id);
        fs::create_dir_all(&folder).unwrap();
        std::os::unix::fs::symlink(neighbour.join("secret.png"), folder.join(link_name)).unwrap();
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_file_linked_into_a_neighbouring_patient_folder_is_not_listed_and_is_refused_on_register_and_read()
 {
    let office = office().await;
    let kept = office.put("pano.png", PANO_BYTES);
    office.link_into_neighbour("link.png");
    let viewer = office.sign_in(&office.viewer).await;
    let listing = office
        .get(
            &viewer,
            &format!("/api/charts/{}/documents/files", office.chart_id),
        )
        .await;
    assert_eq!(listing.json(), json!([kept]));

    let recorder = office.sign_in(&office.recorder).await;
    let registered = office
        .register(
            &recorder,
            "linked",
            office.register_command(&format!("{}/link.png", office.chart_id)),
        )
        .await;
    refused(
        &registered,
        StatusCode::CONFLICT,
        "document_outside_patient_folder",
        OUTSIDE_FOLDER_SENTENCE,
    );
    assert_eq!(office.chart_document_count().await, 0);

    let document_id = office
        .forge_document(&format!("{}/link.png", office.chart_id), SECRET_BYTES)
        .await;
    let read = office
        .get(&viewer, &format!("/api/documents/{document_id}/file"))
        .await;
    refused(
        &read,
        StatusCode::CONFLICT,
        "document_outside_patient_folder",
        OUTSIDE_FOLDER_SENTENCE,
    );
    assert_hardened(&read);
    assert_ne!(read.body, SECRET_BYTES);
    assert_eq!(office.file_audit("failed").await, 1);
    assert_eq!(office.file_audit("success").await, 0);
}

#[tokio::test]
async fn a_file_in_a_nested_subfolder_of_the_patient_folder_is_served() {
    let office = office().await;
    let reply = office.served("studies/pano.png", PANO_BYTES).await;
    assert_eq!(reply.body, PANO_BYTES);
}
