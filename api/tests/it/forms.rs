use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use api::app::{AppState, Mode, router};
use api::store::Store;
use api::test_peer::PeerOverride;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use chrono::DateTime;
use prakari::commands::CommandRequest;
use prakari::db::{Clock, Db};
use prakari::demo;
use prakari::documents::{DocumentKind, NewDocument, register_document};
use serde_json::{Value, json};
use tower::ServiceExt;

const PDF_BYTES: &[u8] = b"%PDF-1.4\n1 0 obj\n<<>>\nendobj\n%%EOF\n";
const HTML_BYTES: &[u8] = b"<!doctype html><html><body><script>alert(1)</script></body></html>";
const PNG_BYTES: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D', b'R',
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, b'I', b'D', b'A', b'T', 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N', b'D', 0xAE,
    0x42, 0x60, 0x82,
];
const MISSING_ID: &str = "01JD00000000000000000099ZZ";
const FRONT_DESK_USER: &str = demo::DEMO_STOCK_FRONT_DESK_USER_ID;
const BILLING_USER: &str = demo::DEMO_BILLING_USER_ID;
const CLINICIAN_USER: &str = demo::DEMO_USER_ID;

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

struct ShareDir {
    root: PathBuf,
}

impl ShareDir {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "prakari-api-forms-{}-{}",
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
    store: Store,
    share: ShareDir,
    peer_override: PeerOverride,
    patient_id: String,
    person_id: String,
    chart_id: String,
    other_patient_id: String,
    office_id: String,
    today: String,
    cookie_fd: String,
    cookie_bil: String,
    cookie_clinician: String,
}

impl Harness {
    async fn new(with_share: bool) -> Self {
        let share = ShareDir::new();
        let fixed = DateTime::parse_from_rfc3339("2026-04-15T16:30:00.000Z").unwrap();
        let mut db = Db::create_prakari_in_memory(Clock::Fixed(fixed)).unwrap();
        let seeded_day = demo::seed_demo_today(&db, &demo::EVERY_WEEKDAY).unwrap();
        if with_share {
            db.set_share_root(share.root.clone());
        }
        let day_prefix = format!("{seeded_day}%");
        let (patient_id, person_id, chart_id, office_id): (String, String, String, String) = db
            .conn()
            .query_row(
                "SELECT patient.id, patient.person_id, chart.id, patient.home_office_id \
                 FROM patient \
                 JOIN chart ON chart.patient_id = patient.id AND chart.role = 'office' \
                 JOIN appointment ON appointment.chart_id = chart.id \
                   AND appointment.office_id = patient.home_office_id \
                   AND appointment.starts_local LIKE ?1 \
                   AND appointment.status <> 'cancelled' \
                 ORDER BY patient.id LIMIT 1",
                [&day_prefix],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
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
        let peer_override = PeerOverride::default();
        let store = Store::spawn(db);
        let state =
            AppState::new(store.clone(), Mode::Demo).with_peer_override(peer_override.clone());
        let app = router(state, None);
        let cookie_fd = sign_in(&app, FRONT_DESK_USER).await;
        let cookie_bil = sign_in(&app, BILLING_USER).await;
        let cookie_clinician = sign_in(&app, CLINICIAN_USER).await;
        Harness {
            app,
            store,
            share,
            peer_override,
            patient_id,
            person_id,
            chart_id,
            other_patient_id,
            office_id,
            today: seeded_day.format("%Y-%m-%d").to_string(),
            cookie_fd,
            cookie_bil,
            cookie_clinician,
        }
    }

    fn put(&self, name: &str, bytes: &[u8]) -> String {
        let path = format!("{}/{name}", self.chart_id);
        self.share.write(&path, bytes);
        path
    }

    async fn send(&self, request: Request<Body>) -> Reply {
        let response = self.app.clone().oneshot(request).await.unwrap();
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
}

async fn sign_in(app: &Router, user_id: &str) -> String {
    let response = app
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
    assert_eq!(response.status(), StatusCode::OK);
    response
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

fn json_request(method: Method, uri: &str, cookie: Option<&str>, body: Value) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    builder.body(Body::from(body.to_string())).unwrap()
}

fn get_request(uri: &str, cookie: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder().method(Method::GET).uri(uri);
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    builder.body(Body::empty()).unwrap()
}

fn assert_refusal(reply: &Reply, code: &str, message: &str) {
    assert_eq!(reply.status, StatusCode::CONFLICT, "{:?}", reply.json());
    assert_eq!(
        reply.json(),
        json!({ "error": code, "message": message }),
        "{code}"
    );
}

#[tokio::test]
async fn filing_captures_peer_socket_address_not_forwarded_header() {
    let harness = Harness::new(true).await;
    let path = harness.put("hipaa.pdf", PDF_BYTES);
    let mut file_req = json_request(
        Method::POST,
        &format!("/api/patients/{}/forms", harness.patient_id),
        Some(&harness.cookie_fd),
        json!({
            "idempotency_key": "peer-file-1",
            "relative_path": path,
            "form_type": "financial_policy",
            "signer_name": "Marisol Vega",
            "signer_person_id": harness.person_id,
            "signed_on": harness.today,
        }),
    );
    file_req
        .headers_mut()
        .insert("x-forwarded-for", "203.0.113.99".parse().unwrap());
    file_req
        .headers_mut()
        .insert("x-real-ip", "203.0.113.88".parse().unwrap());
    file_req
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::from((
            Ipv4Addr::new(192, 168, 10, 42),
            51234,
        ))));
    let created = harness.send(file_req).await;
    assert_eq!(created.status, StatusCode::CREATED);

    harness
        .peer_override
        .set(Some(IpAddr::V4(Ipv4Addr::new(10, 0, 5, 77))));
    let mut refusal_req = json_request(
        Method::POST,
        &format!("/api/patients/{}/forms/hipaa-refusal", harness.patient_id),
        Some(&harness.cookie_fd),
        json!({
            "idempotency_key": "peer-refusal-1",
            "reason": "communication_barrier",
            "note": "Interpreter scheduled for next visit",
            "signed_on": harness.today,
        }),
    );
    refusal_req
        .headers_mut()
        .insert("x-forwarded-for", "198.51.100.7".parse().unwrap());
    let refused_created = harness.send(refusal_req).await;
    assert_eq!(refused_created.status, StatusCode::CREATED);

    let forms = harness
        .send(get_request(
            &format!("/api/patients/{}/forms", harness.patient_id),
            Some(&harness.cookie_fd),
        ))
        .await;
    assert_eq!(forms.status, StatusCode::OK);
    let body = forms.json();
    assert_eq!(body["forms"][0]["status"], json!("declined"));
    assert_eq!(body["forms"][0]["filed_from"], json!("10.0.5.77"));
    assert_eq!(body["forms"][1]["status"], json!("on_file"));
    assert_eq!(body["forms"][1]["filed_from"], json!("192.168.10.42"));
    assert_eq!(body["missing_count"], json!(1));
}

#[tokio::test]
async fn forms_routes_return_exact_refusal_codes_sentences_and_400_on_malformed_or_stray_fields() {
    let harness = Harness::new(true).await;
    let path = harness.put("consent.pdf", PDF_BYTES);
    let url = format!("/api/patients/{}/forms", harness.patient_id);
    let refusal_url = format!("/api/patients/{}/forms/hipaa-refusal", harness.patient_id);

    let stray = harness
        .send(json_request(
            Method::POST,
            &url,
            Some(&harness.cookie_fd),
            json!({
                "idempotency_key": "stray-1",
                "relative_path": path,
                "form_type": "treatment_consent",
                "signer_name": "Marisol Vega",
                "signed_on": harness.today,
                "extra": true,
            }),
        ))
        .await;
    assert_eq!(stray.status, StatusCode::BAD_REQUEST);

    let bad_type = harness
        .send(json_request(
            Method::POST,
            &url,
            Some(&harness.cookie_fd),
            json!({
                "idempotency_key": "bad-type",
                "relative_path": path,
                "form_type": "unknown_form",
                "signer_name": "Marisol Vega",
                "signed_on": harness.today,
            }),
        ))
        .await;
    assert_eq!(bad_type.status, StatusCode::BAD_REQUEST);

    let bad_date = harness
        .send(json_request(
            Method::POST,
            &url,
            Some(&harness.cookie_fd),
            json!({
                "idempotency_key": "bad-date",
                "relative_path": path,
                "form_type": "treatment_consent",
                "signer_name": "Marisol Vega",
                "signed_on": "2026-02-30",
            }),
        ))
        .await;
    assert_eq!(bad_date.status, StatusCode::BAD_REQUEST);

    let bad_refusal = harness
        .send(json_request(
            Method::POST,
            &refusal_url,
            Some(&harness.cookie_fd),
            json!({
                "idempotency_key": "bad-reason",
                "reason": "no_pen",
                "signed_on": harness.today,
            }),
        ))
        .await;
    assert_eq!(bad_refusal.status, StatusCode::BAD_REQUEST);

    let empty_key = harness
        .send(json_request(
            Method::POST,
            &refusal_url,
            Some(&harness.cookie_fd),
            json!({
                "idempotency_key": "",
                "reason": "other",
                "signed_on": harness.today,
            }),
        ))
        .await;
    assert_eq!(empty_key.status, StatusCode::BAD_REQUEST);

    let unknown_patient = harness
        .send(json_request(
            Method::POST,
            &format!("/api/patients/{MISSING_ID}/forms"),
            Some(&harness.cookie_fd),
            json!({
                "idempotency_key": "unknown-patient",
                "relative_path": path,
                "form_type": "treatment_consent",
                "signer_name": "Marisol Vega",
                "signed_on": harness.today,
            }),
        ))
        .await;
    assert_eq!(unknown_patient.status, StatusCode::NOT_FOUND);

    let blank_signer = harness
        .send(json_request(
            Method::POST,
            &url,
            Some(&harness.cookie_fd),
            json!({
                "idempotency_key": "blank-signer",
                "relative_path": path,
                "form_type": "treatment_consent",
                "signer_name": "   ",
                "signed_on": harness.today,
            }),
        ))
        .await;
    assert_refusal(
        &blank_signer,
        "signer_name_blank",
        "Enter the name written on the signed form.",
    );

    let unknown_signer = harness
        .send(json_request(
            Method::POST,
            &url,
            Some(&harness.cookie_fd),
            json!({
                "idempotency_key": "unknown-signer",
                "relative_path": path,
                "form_type": "treatment_consent",
                "signer_name": "Marisol Vega",
                "signer_person_id": MISSING_ID,
                "signed_on": harness.today,
            }),
        ))
        .await;
    assert_refusal(
        &unknown_signer,
        "signer_person_unknown",
        "That signer is not an active person on file.",
    );

    let future_date = harness
        .send(json_request(
            Method::POST,
            &url,
            Some(&harness.cookie_fd),
            json!({
                "idempotency_key": "future-date",
                "relative_path": path,
                "form_type": "treatment_consent",
                "signer_name": "Marisol Vega",
                "signed_on": "2026-04-16",
            }),
        ))
        .await;
    assert_refusal(
        &future_date,
        "signed_on_in_future",
        "The signed date cannot be after today.",
    );

    let future_refusal = harness
        .send(json_request(
            Method::POST,
            &refusal_url,
            Some(&harness.cookie_fd),
            json!({
                "idempotency_key": "future-refusal",
                "reason": "emergency",
                "signed_on": "2026-04-16",
            }),
        ))
        .await;
    assert_refusal(
        &future_refusal,
        "signed_on_in_future",
        "The signed date cannot be after today.",
    );

    let invalid_path = harness
        .send(json_request(
            Method::POST,
            &url,
            Some(&harness.cookie_fd),
            json!({
                "idempotency_key": "bad-path",
                "relative_path": "../escape.pdf",
                "form_type": "treatment_consent",
                "signer_name": "Marisol Vega",
                "signed_on": harness.today,
            }),
        ))
        .await;
    assert_refusal(
        &invalid_path,
        "document_path_invalid",
        "Choose a file from the patient's folder.",
    );

    let outside_folder = harness
        .send(json_request(
            Method::POST,
            &url,
            Some(&harness.cookie_fd),
            json!({
                "idempotency_key": "outside-folder",
                "relative_path": "other-folder/consent.pdf",
                "form_type": "treatment_consent",
                "signer_name": "Marisol Vega",
                "signed_on": harness.today,
            }),
        ))
        .await;
    assert_refusal(
        &outside_folder,
        "document_outside_patient_folder",
        "That file is not in this patient's folder.",
    );

    let missing_file = harness
        .send(json_request(
            Method::POST,
            &url,
            Some(&harness.cookie_fd),
            json!({
                "idempotency_key": "missing-file",
                "relative_path": format!("{}/gone.pdf", harness.chart_id),
                "form_type": "treatment_consent",
                "signer_name": "Marisol Vega",
                "signed_on": harness.today,
            }),
        ))
        .await;
    assert_refusal(
        &missing_file,
        "document_file_unreadable",
        "The file is not in the patient's folder or cannot be read. Check the document share.",
    );

    let first = harness
        .send(json_request(
            Method::POST,
            &url,
            Some(&harness.cookie_fd),
            json!({
                "idempotency_key": "good-file",
                "relative_path": path,
                "form_type": "treatment_consent",
                "signer_name": "Marisol Vega",
                "signed_on": harness.today,
            }),
        ))
        .await;
    assert_eq!(first.status, StatusCode::CREATED);

    let duplicate = harness
        .send(json_request(
            Method::POST,
            &url,
            Some(&harness.cookie_fd),
            json!({
                "idempotency_key": "dup-file",
                "relative_path": path,
                "form_type": "financial_policy",
                "signer_name": "Marisol Vega",
                "signed_on": harness.today,
            }),
        ))
        .await;
    assert_refusal(
        &duplicate,
        "document_already_registered",
        "That file is already filed on a chart.",
    );

    let reused_key = harness
        .send(json_request(
            Method::POST,
            &url,
            Some(&harness.cookie_fd),
            json!({
                "idempotency_key": "good-file",
                "relative_path": path,
                "form_type": "financial_policy",
                "signer_name": "Different Name",
                "signed_on": harness.today,
            }),
        ))
        .await;
    assert_eq!(reused_key.status, StatusCode::CONFLICT);
    assert_eq!(reused_key.json()["error"], json!("idempotency_key_reused"));

    let inactive_patient_id = harness.other_patient_id.clone();
    harness
        .store
        .call(move |db| {
            db.conn()
                .execute(
                    "UPDATE patient SET record_state = 'entered_in_error' WHERE id = ?1",
                    [&inactive_patient_id],
                )
                .unwrap();
        })
        .await
        .unwrap();
    let inactive = harness
        .send(json_request(
            Method::POST,
            &format!(
                "/api/patients/{}/forms/hipaa-refusal",
                harness.other_patient_id
            ),
            Some(&harness.cookie_fd),
            json!({
                "idempotency_key": "inactive-refusal",
                "reason": "patient_refused",
                "signed_on": harness.today,
            }),
        ))
        .await;
    assert_refusal(
        &inactive,
        "patient_not_active",
        "This patient record was entered in error.",
    );

    let no_share = Harness::new(false).await;
    let share_refused = no_share
        .send(json_request(
            Method::POST,
            &format!("/api/patients/{}/forms", no_share.patient_id),
            Some(&no_share.cookie_fd),
            json!({
                "idempotency_key": "no-share-1",
                "relative_path": format!("{}/hipaa.pdf", no_share.chart_id),
                "form_type": "hipaa_acknowledgment",
                "signer_name": "Marisol Vega",
                "signed_on": no_share.today,
            }),
        ))
        .await;
    assert_refusal(
        &share_refused,
        "share_not_configured",
        "This server was started without a document share, so documents cannot be filed or opened. Ask whoever runs the server to start it with --share.",
    );
}

#[tokio::test]
async fn signed_form_file_enforces_security_headers_inline_allowlist_and_non_form_404() {
    let harness = Harness::new(true).await;
    let pdf_path = harness.put("hipaa.pdf", PDF_BYTES);
    let html_path = harness.put("policy.html", HTML_BYTES);
    let xray_path = harness.put("bitewing.png", PNG_BYTES);
    let chart_id = harness.chart_id.clone();
    let xray_path_copy = xray_path.clone();
    let xray_id = harness
        .store
        .call(move |db| {
            register_document(
                db,
                &CommandRequest {
                    user_id: CLINICIAN_USER,
                    idempotency_key: "xray-doc-1",
                    request_hash: "xray-doc-1",
                },
                &NewDocument {
                    chart_id: &chart_id,
                    relative_path: &xray_path_copy,
                    kind: DocumentKind::Radiograph,
                    teeth: &["14"],
                    procedure_id: None,
                    provider_id: None,
                    acquired_on: None,
                },
            )
            .unwrap()
        })
        .await
        .unwrap();

    let pdf_filed = harness
        .send(json_request(
            Method::POST,
            &format!("/api/patients/{}/forms", harness.patient_id),
            Some(&harness.cookie_fd),
            json!({
                "idempotency_key": "file-pdf",
                "relative_path": pdf_path,
                "form_type": "hipaa_acknowledgment",
                "signer_name": "Marisol Vega",
                "signed_on": harness.today,
            }),
        ))
        .await;
    assert_eq!(pdf_filed.status, StatusCode::CREATED);
    let pdf_sig_id = pdf_filed.json()["form_signature_id"]
        .as_str()
        .unwrap()
        .to_string();

    let html_filed = harness
        .send(json_request(
            Method::POST,
            &format!("/api/patients/{}/forms", harness.patient_id),
            Some(&harness.cookie_fd),
            json!({
                "idempotency_key": "file-html",
                "relative_path": html_path,
                "form_type": "financial_policy",
                "signer_name": "Marisol Vega",
                "signed_on": harness.today,
            }),
        ))
        .await;
    assert_eq!(html_filed.status, StatusCode::CREATED);
    let html_sig_id = html_filed.json()["form_signature_id"]
        .as_str()
        .unwrap()
        .to_string();

    let inline_pdf = harness
        .send(get_request(
            &format!(
                "/api/patients/{}/forms/{pdf_sig_id}/file",
                harness.patient_id
            ),
            Some(&harness.cookie_bil),
        ))
        .await;
    assert_eq!(inline_pdf.status, StatusCode::OK);
    assert_eq!(inline_pdf.bytes, PDF_BYTES);
    assert_eq!(
        inline_pdf.header(header::CONTENT_TYPE),
        Some("application/pdf")
    );
    assert_eq!(
        inline_pdf.header(header::CACHE_CONTROL),
        Some("private, no-store")
    );
    assert_eq!(
        inline_pdf.header(header::X_CONTENT_TYPE_OPTIONS),
        Some("nosniff")
    );
    assert_eq!(
        inline_pdf.header(header::CONTENT_SECURITY_POLICY),
        Some("sandbox")
    );
    assert_eq!(inline_pdf.header(header::CONTENT_DISPOSITION), None);

    let html_download = harness
        .send(get_request(
            &format!(
                "/api/patients/{}/forms/{html_sig_id}/file",
                harness.patient_id
            ),
            Some(&harness.cookie_bil),
        ))
        .await;
    assert_eq!(html_download.status, StatusCode::OK);
    assert_eq!(html_download.bytes, HTML_BYTES);
    assert_eq!(
        html_download.header(header::CONTENT_TYPE),
        Some("application/octet-stream")
    );
    assert_eq!(
        html_download.header(header::CONTENT_DISPOSITION),
        Some("attachment; filename=\"policy.html\"")
    );
    assert_eq!(
        html_download.header(header::X_CONTENT_TYPE_OPTIONS),
        Some("nosniff")
    );
    assert_eq!(
        html_download.header(header::CONTENT_SECURITY_POLICY),
        Some("sandbox")
    );

    let xray_attempt = harness
        .send(get_request(
            &format!("/api/patients/{}/forms/{xray_id}/file", harness.patient_id),
            Some(&harness.cookie_bil),
        ))
        .await;
    assert_eq!(xray_attempt.status, StatusCode::NOT_FOUND);
    assert_eq!(
        xray_attempt.header(header::X_CONTENT_TYPE_OPTIONS),
        Some("nosniff")
    );
    assert_eq!(
        xray_attempt.header(header::CONTENT_SECURITY_POLICY),
        Some("sandbox")
    );

    let wrong_patient = harness
        .send(get_request(
            &format!(
                "/api/patients/{}/forms/{pdf_sig_id}/file",
                harness.other_patient_id
            ),
            Some(&harness.cookie_bil),
        ))
        .await;
    assert_eq!(wrong_patient.status, StatusCode::NOT_FOUND);

    let unauth = harness
        .send(get_request(
            &format!(
                "/api/patients/{}/forms/{pdf_sig_id}/file",
                harness.patient_id
            ),
            None,
        ))
        .await;
    assert_eq!(unauth.status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        unauth.header(header::X_CONTENT_TYPE_OPTIONS),
        Some("nosniff")
    );
    assert_eq!(
        unauth.header(header::CONTENT_SECURITY_POLICY),
        Some("sandbox")
    );
}

#[tokio::test]
async fn patient_forms_payload_serializes_all_three_statuses_literally_and_populates_summary_and_day_book()
 {
    let harness = Harness::new(true).await;
    harness
        .peer_override
        .set(Some(IpAddr::V4(Ipv4Addr::new(10, 1, 2, 3))));
    let policy_path = harness.put("financial.pdf", PDF_BYTES);

    let refusal = harness
        .send(json_request(
            Method::POST,
            &format!("/api/patients/{}/forms/hipaa-refusal", harness.patient_id),
            Some(&harness.cookie_fd),
            json!({
                "idempotency_key": "lit-refusal",
                "reason": "patient_refused",
                "note": "Patient declined to sign after receiving copy",
                "signed_on": harness.today,
            }),
        ))
        .await;
    assert_eq!(refusal.status, StatusCode::CREATED);
    let refusal_id = refusal.json()["form_signature_id"]
        .as_str()
        .unwrap()
        .to_string();

    let filed = harness
        .send(json_request(
            Method::POST,
            &format!("/api/patients/{}/forms", harness.patient_id),
            Some(&harness.cookie_fd),
            json!({
                "idempotency_key": "lit-policy",
                "relative_path": policy_path,
                "form_type": "financial_policy",
                "signer_name": "Marisol Vega",
                "signer_person_id": harness.person_id,
                "signed_on": harness.today,
            }),
        ))
        .await;
    assert_eq!(filed.status, StatusCode::CREATED);
    let filed_sig_id = filed.json()["form_signature_id"]
        .as_str()
        .unwrap()
        .to_string();
    let filed_doc_id = filed.json()["document_id"].as_str().unwrap().to_string();

    let forms = harness
        .send(get_request(
            &format!("/api/patients/{}/forms", harness.patient_id),
            Some(&harness.cookie_fd),
        ))
        .await;
    assert_eq!(forms.status, StatusCode::OK);
    let fd_name: String = harness
        .store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT name FROM user WHERE id = ?1",
                    [FRONT_DESK_USER],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(
        forms.json(),
        json!({
            "forms": [
                {
                    "status": "declined",
                    "form_type": "hipaa_acknowledgment",
                    "form_signature_id": refusal_id,
                    "refusal_reason": "patient_refused",
                    "refusal_note": "Patient declined to sign after receiving copy",
                    "signed_on": harness.today,
                    "filed_at": "2026-04-15T16:30:00.000Z",
                    "filed_by": fd_name,
                    "filed_from": "10.1.2.3",
                },
                {
                    "status": "on_file",
                    "form_type": "financial_policy",
                    "form_signature_id": filed_sig_id,
                    "document_id": filed_doc_id,
                    "signed_on": harness.today,
                    "signer_name": "Marisol Vega",
                    "signer_person_id": harness.person_id,
                    "filed_at": "2026-04-15T16:30:00.000Z",
                    "filed_by": fd_name,
                    "filed_from": "10.1.2.3",
                },
                {
                    "status": "missing",
                    "form_type": "treatment_consent",
                },
            ],
            "missing_count": 1,
        })
    );

    let summary = harness
        .send(get_request(
            &format!("/api/charts/{}/summary", harness.chart_id),
            Some(&harness.cookie_clinician),
        ))
        .await;
    assert_eq!(summary.status, StatusCode::OK);
    assert_eq!(summary.json()["missing_forms_count"], json!(1));

    let book = harness
        .send(get_request(
            &format!(
                "/api/day-book?office_id={}&date={}",
                harness.office_id, harness.today
            ),
            Some(&harness.cookie_fd),
        ))
        .await;
    assert_eq!(book.status, StatusCode::OK);
    let card = book.json()["appointments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["patient_id"] == json!(harness.patient_id))
        .expect("patient appointment on day book")
        .clone();
    assert_eq!(card["missing_forms_count"], json!(1));
}
