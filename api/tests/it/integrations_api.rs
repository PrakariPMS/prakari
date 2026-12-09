use std::fs;

use api::app::{AppState, Mode, router};
use api::startup;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use chrono::Duration;
use prakari::dates::date_text;
use prakari::demo::{
    DEMO_BILLING_USER_ID, DEMO_OFFICE_ID, DEMO_STOCK_FRONT_DESK_USER_ID, DEMO_USER_ID,
    EVERY_WEEKDAY,
};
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
    assert_eq!(reply.status, StatusCode::OK, "sign in failed for {user_id}");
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

fn post_json(uri: &str, auth_header: Option<(&str, &str)>, body: Value) -> Request<Body> {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some((name, value)) = auth_header {
        builder = builder.header(name, value);
    }
    builder.body(Body::from(body.to_string())).unwrap()
}

fn get_with(uri: &str, auth_header: Option<(&str, &str)>) -> Request<Body> {
    let mut builder = Request::builder().method(Method::GET).uri(uri);
    if let Some((name, value)) = auth_header {
        builder = builder.header(name, value);
    }
    builder.body(Body::empty()).unwrap()
}

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in input.chunks(3) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);
        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(((b1 & 0x0F) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(b2 & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[tokio::test]
async fn published_openapi_reference_is_versioned_and_documents_every_v1_route_and_sandbox() {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store, Mode::Demo), None);

    let reply = send(&app, get_with("/api/v1/openapi.json", None)).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.headers.get("x-prakari-api-version").unwrap(), "1");
    let spec = reply.json();
    assert_eq!(spec["openapi"], json!("3.1.0"));
    assert_eq!(spec["info"]["version"], json!("1.0.0"));
    assert_eq!(
        spec["components"]["securitySchemes"]["bearerAuth"]["scheme"],
        json!("bearer")
    );
    let paths = spec["paths"].as_object().unwrap();
    for required in [
        "/openapi.json",
        "/sandbox/status",
        "/production",
        "/appointments",
        "/payments",
        "/imaging/ingest",
        "/integrations",
    ] {
        assert!(paths.contains_key(required), "OpenAPI missing {required}");
    }
}

#[tokio::test]
async fn scoped_analytics_client_reads_production_and_appointments_enforces_scopes_rate_limits_with_retry_after_and_logs_requests()
 {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);

    let owner_id = store
        .call(|db| prakari::users::owner_user_id(db).unwrap().unwrap())
        .await
        .unwrap();
    let today = store
        .call(|db| date_text(db.now_utc().date()))
        .await
        .unwrap();
    let owner_cookie = sign_in_demo(&app, &owner_id).await;
    let fd_cookie = sign_in_demo(&app, DEMO_STOCK_FRONT_DESK_USER_ID).await;

    let denied_list = send(
        &app,
        get_with("/api/api-clients", Some(("cookie", &fd_cookie))),
    )
    .await;
    assert_eq!(denied_list.status, StatusCode::FORBIDDEN);

    let created = send(
        &app,
        post_json(
            "/api/api-clients",
            Some(("cookie", &owner_cookie)),
            json!({
                "idempotency_key": "http-create-analytics",
                "name": "Nightly Analytics HTTP",
                "scopes": ["report.production", "schedule.view"],
                "office_id": DEMO_OFFICE_ID,
                "rate_limit_per_minute": 3,
                "sandbox": true
            }),
        ),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED);
    let created_body = created.json();
    let client_id = created_body["id"].as_str().unwrap().to_string();
    let token = created_body["token"].as_str().unwrap().to_string();
    assert!(token.starts_with("pk_sandbox_"));
    let bearer = format!("Bearer {token}");

    let status_reply = send(
        &app,
        get_with("/api/v1/sandbox/status", Some(("authorization", &bearer))),
    )
    .await;
    assert_eq!(status_reply.status, StatusCode::OK);
    assert_eq!(
        status_reply.headers.get("x-prakari-api-version").unwrap(),
        "1"
    );
    assert_eq!(
        status_reply.headers.get("x-prakari-environment").unwrap(),
        "sandbox"
    );
    assert_eq!(status_reply.json()["sandbox"], json!(true));

    let prod_reply = send(
        &app,
        get_with(
            &format!("/api/v1/production?from={today}&to={today}"),
            Some(("authorization", &bearer)),
        ),
    )
    .await;
    assert_eq!(prod_reply.status, StatusCode::OK);
    assert!(prod_reply.json().is_array());

    let appt_reply = send(
        &app,
        get_with(
            &format!("/api/v1/appointments?from={today}&to={today}"),
            Some(("authorization", &bearer)),
        ),
    )
    .await;
    assert_eq!(appt_reply.status, StatusCode::OK);
    assert!(appt_reply.json().is_array());

    let limited_reply = send(
        &app,
        get_with(
            &format!("/api/v1/production?from={today}&to={today}"),
            Some(("authorization", &bearer)),
        ),
    )
    .await;
    assert_eq!(limited_reply.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(limited_reply.json()["error"], json!("rate_limited"));
    assert_eq!(
        limited_reply.headers.get("x-prakari-environment").unwrap(),
        "sandbox"
    );
    let retry_after: i64 = limited_reply
        .headers
        .get(header::RETRY_AFTER)
        .unwrap()
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!((1..=60).contains(&retry_after));

    let clients_list = send(
        &app,
        get_with("/api/api-clients", Some(("cookie", &owner_cookie))),
    )
    .await;
    assert_eq!(clients_list.status, StatusCode::OK);
    let listed_client = clients_list
        .json()
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == client_id)
        .cloned()
        .unwrap();
    assert_eq!(listed_client["total_requests"], json!(4));
    assert_eq!(listed_client["rate_limited_requests"], json!(1));

    let revoke_reply = send(
        &app,
        post_json(
            &format!("/api/api-clients/{client_id}/revoke"),
            Some(("cookie", &owner_cookie)),
            json!({ "idempotency_key": "http-revoke-analytics" }),
        ),
    )
    .await;
    assert_eq!(revoke_reply.status, StatusCode::OK);

    let after_revoke = send(
        &app,
        get_with("/api/v1/sandbox/status", Some(("authorization", &bearer))),
    )
    .await;
    assert_eq!(after_revoke.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn v1_appointment_and_payment_writes_are_idempotent_across_retries() {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);

    let owner_id = store
        .call(|db| prakari::users::owner_user_id(db).unwrap().unwrap())
        .await
        .unwrap();
    let owner_cookie = sign_in_demo(&app, &owner_id).await;

    let created = send(
        &app,
        post_json(
            "/api/api-clients",
            Some(("cookie", &owner_cookie)),
            json!({
                "idempotency_key": "http-create-writer",
                "name": "Online Booking & Payments",
                "scopes": ["schedule.book", "money.receive"],
                "office_id": DEMO_OFFICE_ID,
                "rate_limit_per_minute": 60,
                "sandbox": false
            }),
        ),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED);
    let token = created.json()["token"].as_str().unwrap().to_string();
    let bearer = format!("Bearer {token}");

    let (patient_id, operatory_id, provider_id, future_day) = store
        .call(|db| {
            let patient_id: String = db
                .conn()
                .query_row("SELECT id FROM patient ORDER BY id LIMIT 1", [], |r| r.get(0))
                .unwrap();
            let operatory_id: String = db
                .conn()
                .query_row(
                    "SELECT id FROM operatory WHERE office_id = ?1 AND kind = 'chair' ORDER BY id LIMIT 1",
                    [DEMO_OFFICE_ID],
                    |r| r.get(0),
                )
                .unwrap();
            let provider_id: String = db
                .conn()
                .query_row(
                    "SELECT id FROM provider WHERE provider_role = 'dentist' ORDER BY id LIMIT 1",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            let future = db.now_utc().date() + Duration::days(14);
            (patient_id, operatory_id, provider_id, date_text(future))
        })
        .await
        .unwrap();

    let appt_body = json!({
        "idempotency_key": "v1-book-idemp-1",
        "office_id": DEMO_OFFICE_ID,
        "patient_id": patient_id,
        "operatory_id": operatory_id,
        "provider_id": provider_id,
        "starts_local": format!("{future_day}T10:00:00"),
        "ends_local": format!("{future_day}T10:30:00")
    });
    let first_appt = send(
        &app,
        post_json(
            "/api/v1/appointments",
            Some(("authorization", &bearer)),
            appt_body.clone(),
        ),
    )
    .await;
    assert_eq!(first_appt.status, StatusCode::CREATED);
    let second_appt = send(
        &app,
        post_json(
            "/api/v1/appointments",
            Some(("authorization", &bearer)),
            appt_body,
        ),
    )
    .await;
    assert_eq!(second_appt.status, StatusCode::CREATED);
    assert_eq!(
        first_appt.json()["appointment_id"],
        second_appt.json()["appointment_id"]
    );

    let pay_body = json!({
        "idempotency_key": "v1-pay-idemp-1",
        "patient_id": patient_id,
        "tender": "card",
        "amount_cents": 2500
    });
    let first_pay = send(
        &app,
        post_json(
            "/api/v1/payments",
            Some(("authorization", &bearer)),
            pay_body.clone(),
        ),
    )
    .await;
    assert_eq!(first_pay.status, StatusCode::CREATED);
    let second_pay = send(
        &app,
        post_json(
            "/api/v1/payments",
            Some(("authorization", &bearer)),
            pay_body,
        ),
    )
    .await;
    assert_eq!(second_pay.status, StatusCode::CREATED);
    assert_eq!(
        first_pay.json()["receipt_id"],
        second_pay.json()["receipt_id"]
    );

    let conflict_pay = send(
        &app,
        post_json(
            "/api/v1/payments",
            Some(("authorization", &bearer)),
            json!({
                "idempotency_key": "v1-pay-idemp-1",
                "patient_id": patient_id,
                "tender": "card",
                "amount_cents": 9999
            }),
        ),
    )
    .await;
    assert_eq!(conflict_pay.status, StatusCode::CONFLICT);
    assert_eq!(
        conflict_pay.json()["error"],
        json!("idempotency_key_reused")
    );
}

#[tokio::test]
async fn v1_imaging_bridge_ingests_tooth_14_radiograph_and_cbct_volume_for_claim_attachment_and_file_retrieval()
 {
    let share = unique_temp_dir("api-imaging-bridge");
    fs::create_dir_all(&*share).unwrap();
    let store = startup::demo_store_sharing(Some(&share), &EVERY_WEEKDAY).unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);

    let owner_id = store
        .call(|db| prakari::users::owner_user_id(db).unwrap().unwrap())
        .await
        .unwrap();
    let owner_cookie = sign_in_demo(&app, &owner_id).await;
    let clinician_cookie = sign_in_demo(&app, DEMO_USER_ID).await;
    let billing_cookie = sign_in_demo(&app, DEMO_BILLING_USER_ID).await;

    let created = send(
        &app,
        post_json(
            "/api/api-clients",
            Some(("cookie", &owner_cookie)),
            json!({
                "idempotency_key": "http-create-imaging",
                "name": "Sensor Bridge",
                "scopes": ["chart.record"],
                "rate_limit_per_minute": 60,
                "sandbox": false
            }),
        ),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED);
    let bearer = format!("Bearer {}", created.json()["token"].as_str().unwrap());

    let (patient_id, chart_id) = store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT patient.id, chart.id FROM patient \
                     JOIN chart ON chart.patient_id = patient.id AND chart.role = 'office' \
                     ORDER BY patient.id LIMIT 1",
                    [],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
                )
                .unwrap()
        })
        .await
        .unwrap();

    let png: &[u8] = &[
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D',
        b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xDE,
    ];
    let pa_reply = send(
        &app,
        post_json(
            "/api/v1/imaging/ingest",
            Some(("authorization", &bearer)),
            json!({
                "idempotency_key": "bridge-pa-14",
                "patient_id": patient_id,
                "tooth": "14",
                "kind": "radiograph",
                "acquired_on": "2026-11-25",
                "file_name": "pa-14.png",
                "content_base64": encode_base64(png)
            }),
        ),
    )
    .await;
    assert_eq!(pa_reply.status, StatusCode::CREATED);
    let pa_body = pa_reply.json();
    let pa_doc_id = pa_body["document_id"].as_str().unwrap().to_string();
    assert_eq!(pa_body["kind"], json!("radiograph"));
    assert_eq!(pa_body["teeth"], json!(["14"]));

    let docs_reply = send(
        &app,
        get_with(
            &format!("/api/charts/{chart_id}/documents"),
            Some(("cookie", &clinician_cookie)),
        ),
    )
    .await;
    assert_eq!(docs_reply.status, StatusCode::OK);
    assert!(
        docs_reply
            .json()
            .as_array()
            .unwrap()
            .iter()
            .any(|doc| doc["id"] == pa_doc_id && doc["teeth"] == json!(["14"]))
    );

    let attachable = send(
        &app,
        get_with(
            &format!("/api/patients/{patient_id}/claims/attachable-documents"),
            Some(("cookie", &billing_cookie)),
        ),
    )
    .await;
    assert_eq!(attachable.status, StatusCode::OK);
    assert!(
        attachable
            .json()
            .as_array()
            .unwrap()
            .iter()
            .any(|doc| doc["document_id"] == pa_doc_id && doc["teeth"] == json!(["14"]))
    );

    let mut dicom = vec![0u8; 128];
    dicom.extend_from_slice(b"DICM");
    dicom.extend_from_slice(b"IMPLANT-PLANNING-CBCT-VOLUME");
    let cbct_reply = send(
        &app,
        post_json(
            "/api/v1/imaging/ingest",
            Some(("authorization", &bearer)),
            json!({
                "idempotency_key": "bridge-cbct-14",
                "chart_id": chart_id,
                "teeth": ["14"],
                "kind": "cbct",
                "acquired_on": "2026-11-25",
                "file_name": "implant-14.dcm",
                "content_base64": encode_base64(&dicom)
            }),
        ),
    )
    .await;
    assert_eq!(cbct_reply.status, StatusCode::CREATED);
    let cbct_body = cbct_reply.json();
    let cbct_url = cbct_body["file_url"].as_str().unwrap().to_string();
    assert_eq!(cbct_body["kind"], json!("cbct"));
    assert_eq!(cbct_body["media_type"], json!("application/dicom"));

    let file_reply = send(
        &app,
        get_with(&cbct_url, Some(("cookie", &clinician_cookie))),
    )
    .await;
    assert_eq!(file_reply.status, StatusCode::OK);
    assert_eq!(file_reply.body, dicom);
    assert_eq!(
        file_reply
            .headers
            .get(header::X_CONTENT_TYPE_OPTIONS)
            .unwrap(),
        "nosniff"
    );
    assert_eq!(
        file_reply
            .headers
            .get(header::CONTENT_SECURITY_POLICY)
            .unwrap(),
        "sandbox"
    );
    assert!(
        file_reply
            .headers
            .get(header::CONTENT_DISPOSITION)
            .unwrap()
            .to_str()
            .unwrap()
            .contains("implant-14.dcm")
    );

    let cbct_doc_id = cbct_body["document_id"].as_str().unwrap().to_string();
    let cbct_rel_path = cbct_body["relative_path"].as_str().unwrap().to_string();
    let other_chart_id: String = store
        .call({
            let own = chart_id.clone();
            move |db| {
                db.conn()
                    .query_row(
                        "SELECT id FROM chart WHERE id <> ?1 AND role = 'office' ORDER BY id LIMIT 1",
                        [&own],
                        |row| row.get(0),
                    )
                    .unwrap()
            }
        })
        .await
        .unwrap();
    let wrong_chart_reply = send(
        &app,
        get_with(
            &format!("/api/charts/{other_chart_id}/documents/{cbct_doc_id}/file"),
            Some(("cookie", &clinician_cookie)),
        ),
    )
    .await;
    assert_eq!(wrong_chart_reply.status, StatusCode::NOT_FOUND);
    assert_eq!(wrong_chart_reply.json()["error"], json!("not_found"));
    assert_eq!(
        wrong_chart_reply
            .headers
            .get(header::X_CONTENT_TYPE_OPTIONS)
            .unwrap(),
        "nosniff"
    );
    assert_eq!(
        wrong_chart_reply
            .headers
            .get(header::CONTENT_SECURITY_POLICY)
            .unwrap(),
        "sandbox"
    );

    let disk_cbct = share.join(&cbct_rel_path);
    let mut tampered = dicom;
    tampered[0] ^= 0xAA;
    std::fs::write(&disk_cbct, &tampered).unwrap();
    let tampered_reply = send(
        &app,
        get_with(&cbct_url, Some(("cookie", &clinician_cookie))),
    )
    .await;
    assert_eq!(tampered_reply.status, StatusCode::CONFLICT);
    assert_eq!(tampered_reply.json()["error"], json!("document_changed"));
    assert_eq!(
        tampered_reply
            .headers
            .get(header::X_CONTENT_TYPE_OPTIONS)
            .unwrap(),
        "nosniff"
    );
    assert_eq!(
        tampered_reply
            .headers
            .get(header::CONTENT_SECURITY_POLICY)
            .unwrap(),
        "sandbox"
    );
}

#[tokio::test]
async fn office_scoped_v1_client_is_forbidden_on_other_office_over_http() {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);

    let (owner_id, home_office_id, other_office_id) = store
        .call(|db| {
            let owner = prakari::users::owner_user_id(db).unwrap().unwrap();
            let (home_office, practice_id, building_id): (String, String, String) = db
                .conn()
                .query_row(
                    "SELECT id, practice_id, building_id FROM office ORDER BY id LIMIT 1",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .unwrap();
            let second_office = prakari::ids::new_ulid(db).unwrap();
            db.conn()
                .execute(
                    "INSERT INTO office (id, practice_id, building_id, name) VALUES (?1, ?2, ?3, 'East Branch')",
                    [
                        second_office.as_str(),
                        practice_id.as_str(),
                        building_id.as_str(),
                    ],
                )
                .unwrap();
            (owner, home_office, second_office)
        })
        .await
        .unwrap();

    let owner_cookie = sign_in_demo(&app, &owner_id).await;
    let create_reply = send(
        &app,
        post_json(
            "/api/api-clients",
            Some(("cookie", &owner_cookie)),
            json!({
                "idempotency_key": "create-office-scoped-v1",
                "name": "Home Branch Feed",
                "scopes": ["report.production", "schedule.view"],
                "office_id": home_office_id,
                "rate_limit_per_minute": 30,
                "sandbox": false
            }),
        ),
    )
    .await;
    assert_eq!(create_reply.status, StatusCode::CREATED);
    let token = create_reply.json()["token"].as_str().unwrap().to_string();
    let bearer = format!("Bearer {token}");

    let today = chrono::Utc::now()
        .date_naive()
        .format("%Y-%m-%d")
        .to_string();
    let denied_prod = send(
        &app,
        get_with(
            &format!("/api/v1/production?from={today}&to={today}&office_id={other_office_id}"),
            Some(("authorization", &bearer)),
        ),
    )
    .await;
    assert_eq!(denied_prod.status, StatusCode::FORBIDDEN);

    let denied_appts = send(
        &app,
        get_with(
            &format!("/api/v1/appointments?from={today}&to={today}&office_id={other_office_id}"),
            Some(("authorization", &bearer)),
        ),
    )
    .await;
    assert_eq!(denied_appts.status, StatusCode::FORBIDDEN);

    let ok_appts = send(
        &app,
        get_with(
            &format!("/api/v1/appointments?from={today}&to={today}"),
            Some(("authorization", &bearer)),
        ),
    )
    .await;
    assert_eq!(ok_appts.status, StatusCode::OK);
    let appt_rows = ok_appts.json();
    let appt_list = appt_rows.as_array().unwrap();
    assert!(!appt_list.is_empty());
    for row in appt_list {
        assert_eq!(row["office_id"], json!(home_office_id));
    }
}

#[tokio::test]
async fn integrations_routes_surface_last_success_alerts_unsynced_records_and_rerun_recovery() {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);

    let owner_id = store
        .call(|db| prakari::users::owner_user_id(db).unwrap().unwrap())
        .await
        .unwrap();
    let owner_cookie = sign_in_demo(&app, &owner_id).await;
    let fd_cookie = sign_in_demo(&app, DEMO_STOCK_FRONT_DESK_USER_ID).await;

    let denied = send(
        &app,
        get_with("/api/integrations", Some(("cookie", &fd_cookie))),
    )
    .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);

    let listed = send(
        &app,
        get_with("/api/integrations", Some(("cookie", &owner_cookie))),
    )
    .await;
    assert_eq!(listed.status, StatusCode::OK);
    let rows = listed.json();
    let analytics = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "Analytics nightly feed")
        .unwrap();
    let analytics_id = analytics["id"].as_str().unwrap().to_string();
    assert_eq!(analytics["status"], json!("failing"));
    assert!(analytics["last_success_at"].is_string());
    assert_eq!(analytics["alert_role_name"], json!("Owner"));
    assert_eq!(analytics["unsynced_records"].as_array().unwrap().len(), 2);
    assert!(!analytics["active_alerts"].as_array().unwrap().is_empty());

    let rerun = send(
        &app,
        post_json(
            &format!("/api/integrations/{analytics_id}/rerun"),
            Some(("cookie", &owner_cookie)),
            json!({ "idempotency_key": "http-rerun-analytics" }),
        ),
    )
    .await;
    assert_eq!(rerun.status, StatusCode::OK);
    assert_eq!(rerun.json()["rerun_count"], json!(2));
    assert_eq!(rerun.json()["status"], json!("healthy"));

    let after = send(
        &app,
        get_with("/api/integrations", Some(("cookie", &owner_cookie))),
    )
    .await;
    let recovered = after
        .json()
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == analytics_id)
        .cloned()
        .unwrap();
    assert_eq!(recovered["status"], json!("healthy"));
    assert!(recovered["unsynced_records"].as_array().unwrap().is_empty());
    assert!(recovered["active_alerts"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn outbound_messaging_pause_endpoint_enforces_setup_office_persists_state_and_rejects_unknown_fields()
 {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);

    let owner_id = store
        .call(|db| prakari::users::owner_user_id(db).unwrap().unwrap())
        .await
        .unwrap();
    let owner_cookie = sign_in_demo(&app, &owner_id).await;
    let front_desk_cookie = sign_in_demo(&app, DEMO_STOCK_FRONT_DESK_USER_ID).await;

    let denied_get = send(
        &app,
        get_with(
            "/api/messaging/outbound-pause",
            Some(("cookie", &front_desk_cookie)),
        ),
    )
    .await;
    assert_eq!(denied_get.status, StatusCode::FORBIDDEN);

    let initial = send(
        &app,
        get_with(
            "/api/messaging/outbound-pause",
            Some(("cookie", &owner_cookie)),
        ),
    )
    .await;
    assert_eq!(initial.status, StatusCode::OK);
    assert_eq!(initial.json()["paused"], json!(false));
    assert_eq!(initial.json()["dedup_window_minutes"], json!(60));

    let put_pause = send(
        &app,
        Request::builder()
            .method(Method::PUT)
            .uri("/api/messaging/outbound-pause")
            .header(header::CONTENT_TYPE, "application/json")
            .header("cookie", &owner_cookie)
            .body(Body::from(
                json!({
                    "idempotency_key": "http-pause-outbound-1",
                    "paused": true,
                    "reason": "Testing emergency stop",
                    "dedup_window_minutes": 90
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(put_pause.status, StatusCode::OK);
    assert_eq!(put_pause.json()["paused"], json!(true));
    assert_eq!(put_pause.json()["reason"], json!("Testing emergency stop"));
    assert_eq!(put_pause.json()["dedup_window_minutes"], json!(90));

    let unknown_field = send(
        &app,
        Request::builder()
            .method(Method::PUT)
            .uri("/api/messaging/outbound-pause")
            .header(header::CONTENT_TYPE, "application/json")
            .header("cookie", &owner_cookie)
            .body(Body::from(
                json!({
                    "idempotency_key": "http-pause-unknown",
                    "paused": false,
                    "unexpected": true
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(unknown_field.status, StatusCode::BAD_REQUEST);

    let put_resume = send(
        &app,
        Request::builder()
            .method(Method::PUT)
            .uri("/api/messaging/outbound-pause")
            .header(header::CONTENT_TYPE, "application/json")
            .header("cookie", &owner_cookie)
            .body(Body::from(
                json!({
                    "idempotency_key": "http-resume-outbound-1",
                    "paused": false,
                    "dedup_window_minutes": 60
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(put_resume.status, StatusCode::OK);
    assert_eq!(put_resume.json()["paused"], json!(false));
    assert_eq!(put_resume.json()["dedup_window_minutes"], json!(60));
}

#[tokio::test]
async fn diagnostics_snapshot_http_and_cli_enforce_permissions_and_contain_zero_phi() {
    let dir = unique_temp_dir("diagnostics-cli-http");
    fs::create_dir_all(&dir).unwrap();
    let db_path = dir.join("demo.sqlite");
    {
        let db =
            prakari::db::Db::create_prakari_file(&db_path, prakari::db::Clock::System).unwrap();
        prakari::demo::seed_demo(
            &db,
            chrono::NaiveDate::from_ymd_opt(2026, 12, 2).unwrap(),
            &EVERY_WEEKDAY,
        )
        .unwrap();
    }
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);

    let tech_cookie = sign_in_demo(&app, "01JD0000000000000000000022").await;
    let front_desk_cookie = sign_in_demo(&app, DEMO_STOCK_FRONT_DESK_USER_ID).await;

    let denied = send(
        &app,
        get_with(
            "/api/diagnostics/snapshot",
            Some(("cookie", &front_desk_cookie)),
        ),
    )
    .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);

    let bad_query = send(
        &app,
        get_with(
            "/api/diagnostics/snapshot?unexpected=1",
            Some(("cookie", &tech_cookie)),
        ),
    )
    .await;
    assert_eq!(bad_query.status, StatusCode::BAD_REQUEST);

    let json_reply = send(
        &app,
        get_with("/api/diagnostics/snapshot", Some(("cookie", &tech_cookie))),
    )
    .await;
    assert_eq!(json_reply.status, StatusCode::OK);
    let body_text = String::from_utf8(json_reply.body.clone()).unwrap();
    assert_eq!(
        json_reply.json()["schema_kind"],
        json!("prakari.support_diagnostics/v1")
    );
    assert!(!body_text.contains("Marisol Vega"));
    assert!(!body_text.contains("C-1001"));

    let md_reply = send(
        &app,
        get_with(
            "/api/diagnostics/snapshot?format=markdown",
            Some(("cookie", &tech_cookie)),
        ),
    )
    .await;
    assert_eq!(md_reply.status, StatusCode::OK);
    let md_text = String::from_utf8(md_reply.body.clone()).unwrap();
    assert!(md_text.contains("# Prakari Support Diagnostics Snapshot (Zero-PHI)"));
    assert!(!md_text.contains("Marisol Vega"));

    let cli_cmd = api::admin::parse([
        "diagnostics".to_string(),
        "--db".to_string(),
        db_path.to_string_lossy().to_string(),
        "--format".to_string(),
        "json".to_string(),
    ])
    .unwrap();
    let cli_json = api::admin::run(&cli_cmd, "", prakari::db::Clock::System).unwrap();
    assert!(cli_json.contains("prakari.support_diagnostics/v1"));
    assert!(!cli_json.contains("Marisol Vega"));

    let cli_md_cmd = api::admin::parse([
        "diagnostics".to_string(),
        "--db".to_string(),
        db_path.to_string_lossy().to_string(),
        "--format".to_string(),
        "markdown".to_string(),
    ])
    .unwrap();
    let cli_md = api::admin::run(&cli_md_cmd, "", prakari::db::Clock::System).unwrap();
    assert!(cli_md.contains("# Prakari Support Diagnostics Snapshot (Zero-PHI)"));
    assert!(!cli_md.contains("Marisol Vega"));

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn v1_imaging_ingest_audits_refusals_replays_in_flight_retries_and_cleans_staged_files() {
    let share = unique_temp_dir("api-imaging-refusal-audit");
    fs::create_dir_all(&*share).unwrap();
    let store = startup::demo_store_sharing(Some(&share), &EVERY_WEEKDAY).unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);

    let owner_id = store
        .call(|db| prakari::users::owner_user_id(db).unwrap().unwrap())
        .await
        .unwrap();
    let owner_cookie = sign_in_demo(&app, &owner_id).await;
    let created = send(
        &app,
        post_json(
            "/api/api-clients",
            Some(("cookie", &owner_cookie)),
            json!({
                "idempotency_key": "http-create-imaging-refusals",
                "name": "Refusal Audit Bridge",
                "scopes": ["chart.record"],
                "rate_limit_per_minute": 60,
                "sandbox": false
            }),
        ),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED);
    let bearer = format!("Bearer {}", created.json()["token"].as_str().unwrap());

    let (patient_id, chart_id, folder): (String, String, String) = store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT patient.id, chart.id, chart.document_folder FROM patient \
                     JOIN chart ON chart.patient_id = patient.id AND chart.role = 'office' \
                     ORDER BY patient.id LIMIT 1",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .unwrap()
        })
        .await
        .unwrap();

    let failed_audits = |store: &api::store::Store| {
        let store = store.clone();
        async move {
            store
                .call(|db| {
                    db.conn()
                        .query_row(
                            "SELECT COUNT(*) FROM audit_event \
                             WHERE action = 'ingest_imaging_bridge' AND outcome = 'failed'",
                            [],
                            |row| row.get::<_, i64>(0),
                        )
                        .unwrap()
                })
                .await
                .unwrap()
        }
    };

    let png: &[u8] = &[
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D',
        b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xDE,
    ];
    let png_b64 = encode_base64(png);
    let folder_path = share.join(&folder);

    // 1. Bad file name refusal must write 1 failed audit row.
    let bad_name = send(
        &app,
        post_json(
            "/api/v1/imaging/ingest",
            Some(("authorization", &bearer)),
            json!({
                "idempotency_key": "refuse-bad-name",
                "patient_id": patient_id,
                "kind": "radiograph",
                "file_name": "../escape.png",
                "content_base64": png_b64
            }),
        ),
    )
    .await;
    assert_eq!(bad_name.status, StatusCode::CONFLICT);
    assert_eq!(failed_audits(&store).await, 1);

    // 2. Unknown chart refusal must write 1 failed audit row.
    let bad_chart = send(
        &app,
        post_json(
            "/api/v1/imaging/ingest",
            Some(("authorization", &bearer)),
            json!({
                "idempotency_key": "refuse-unknown-chart",
                "chart_id": "01ZZ0000000000000000000000",
                "kind": "radiograph",
                "file_name": "missing-chart.png",
                "content_base64": png_b64
            }),
        ),
    )
    .await;
    assert_eq!(bad_chart.status, StatusCode::NOT_FOUND);
    assert_eq!(failed_audits(&store).await, 2);

    // 3. Link refusal (blank tooth) after staging must write 1 failed audit row and clean up staged/target files.
    let bad_tooth = send(
        &app,
        post_json(
            "/api/v1/imaging/ingest",
            Some(("authorization", &bearer)),
            json!({
                "idempotency_key": "refuse-blank-tooth",
                "chart_id": chart_id,
                "teeth": ["   "],
                "kind": "radiograph",
                "file_name": "never-committed.png",
                "content_base64": png_b64
            }),
        ),
    )
    .await;
    assert_eq!(bad_tooth.status, StatusCode::CONFLICT);
    assert_eq!(failed_audits(&store).await, 3);
    let leftovers: Vec<String> = fs::read_dir(&folder_path)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        leftovers.is_empty(),
        "refused ingest left files behind: {leftovers:?}"
    );

    // 4. Concurrent in-flight retries with the same idempotency_key all succeed with 201 and leave no temp files.
    let mut concurrent = tokio::task::JoinSet::new();
    for _ in 0..4 {
        let app = app.clone();
        let bearer = bearer.clone();
        let chart_id = chart_id.clone();
        let png_b64 = png_b64.clone();
        concurrent.spawn(async move {
            send(
                &app,
                post_json(
                    "/api/v1/imaging/ingest",
                    Some(("authorization", &bearer)),
                    json!({
                        "idempotency_key": "concurrent-same-key",
                        "chart_id": chart_id,
                        "tooth": "14",
                        "kind": "radiograph",
                        "file_name": "concurrent-14.png",
                        "content_base64": png_b64
                    }),
                ),
            )
            .await
        });
    }
    let mut doc_ids = Vec::new();
    while let Some(joined) = concurrent.join_next().await {
        let reply = joined.unwrap();
        assert_eq!(reply.status, StatusCode::CREATED);
        doc_ids.push(reply.json()["document_id"].as_str().unwrap().to_string());
    }
    assert!(doc_ids.iter().all(|id| id == &doc_ids[0]));
    let files_after_concurrent: Vec<String> = fs::read_dir(&folder_path)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(files_after_concurrent, vec!["concurrent-14.png"]);

    // 5. Reusing key with different payload writes a failed audit row and returns 409.
    let key_reused = send(
        &app,
        post_json(
            "/api/v1/imaging/ingest",
            Some(("authorization", &bearer)),
            json!({
                "idempotency_key": "concurrent-same-key",
                "chart_id": chart_id,
                "tooth": "15",
                "kind": "radiograph",
                "file_name": "different-15.png",
                "content_base64": png_b64
            }),
        ),
    )
    .await;
    assert_eq!(key_reused.status, StatusCode::CONFLICT);
    assert_eq!(failed_audits(&store).await, 4);

    // 6. New key colliding with existing target file writes a failed audit row and cleans up its staged temp file.
    let exists_collision = send(
        &app,
        post_json(
            "/api/v1/imaging/ingest",
            Some(("authorization", &bearer)),
            json!({
                "idempotency_key": "new-key-same-file",
                "chart_id": chart_id,
                "tooth": "14",
                "kind": "radiograph",
                "file_name": "concurrent-14.png",
                "content_base64": png_b64
            }),
        ),
    )
    .await;
    assert_eq!(exists_collision.status, StatusCode::CONFLICT);
    assert_eq!(failed_audits(&store).await, 5);

    // 7. Dropping an uncommitted StagedImagingWrite removes its .ingest-*.tmp file immediately.
    let token = created.json()["token"].as_str().unwrap().to_string();
    let authed_client = store
        .call(move |db| {
            prakari::api_clients::authenticate_api_client(
                db,
                &token,
                "POST",
                "/api/v1/imaging/ingest",
            )
            .unwrap()
        })
        .await
        .unwrap();
    let clinician_cookie = sign_in_demo(&app, DEMO_USER_ID).await;
    let chart_id_for_list = chart_id.clone();
    let meta = prakari::documents::V1ImageIngestMeta {
        chart_id: Some(chart_id),
        patient_id: None,
        teeth: vec!["14".to_string()],
        kind: prakari::documents::DocumentKind::Radiograph,
        acquired_on: None,
        provider_id: None,
        procedure_id: None,
        file_name: "dropped-stage.png".to_string(),
    };
    let plan = store
        .call(move |db| {
            prakari::documents::prepare_v1_image_ingest(
                db,
                &authed_client,
                "drop-guard-key",
                "drop-guard-hash",
                &meta,
                false,
            )
            .unwrap()
        })
        .await
        .unwrap();
    match plan {
        prakari::documents::V1ImageIngestPlan::Write(prepared) => {
            let staged = prepared.write_and_hash(png);
            // Confirm a temp file actually exists on disk, yet is excluded from unfiled listings.
            let on_disk: Vec<String> = fs::read_dir(&folder_path)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            assert!(
                on_disk
                    .iter()
                    .any(|name| name.starts_with(".ingest-") && name.ends_with(".tmp")),
                "expected active .ingest-*.tmp file on disk, found {on_disk:?}"
            );
            let unfiled = send(
                &app,
                get_with(
                    &format!("/api/charts/{chart_id_for_list}/documents/files"),
                    Some(("cookie", &clinician_cookie)),
                ),
            )
            .await;
            assert_eq!(unfiled.status, StatusCode::OK);
            assert_eq!(unfiled.json(), json!([]));
            drop(staged);
        }
        _ => panic!("expected Write plan"),
    }
    let files_after_drop: Vec<String> = fs::read_dir(&folder_path)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(files_after_drop, vec!["concurrent-14.png"]);
}
