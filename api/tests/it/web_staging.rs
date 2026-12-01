use api::app::{AppState, Mode, router};
use api::startup;
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use prakari::dates::date_text;
use prakari::db::OfflineMode;
use prakari::demo::{DEMO_OFFICE_ID, DEMO_USER_ID};
use prakari::local_time;
use prakari::offline_clock::OFFLINE_SKEW_LIMIT_MS;
use prakari::web_staging::MAX_RAW_JSON_BYTES;
use serde_json::{Value, json};
use tower::ServiceExt;

const MISSING_ID: &str = "01JD00000000000000000099ZZ";
const EDIT_ONLY_USER: &str = "01JD0000000000000000009911";
const EDIT_ONLY_ROLE: &str = "01JD0000000000000000009912";

struct Reply {
    status: StatusCode,
    set_cookie: Option<String>,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }

    fn session_pair(&self) -> String {
        self.set_cookie
            .as_deref()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string()
    }
}

async fn send(app: &Router, request: Request<Body>) -> Reply {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let set_cookie = response
        .headers()
        .get(header::SET_COOKIE)
        .map(|value| value.to_str().unwrap().to_string());
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec();
    Reply {
        status,
        set_cookie,
        body,
    }
}

fn get(path: &str, cookie: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder().method(Method::GET).uri(path);
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    builder.body(Body::empty()).unwrap()
}

fn post_json(path: &str, cookie: Option<&str>, body: Value) -> Request<Body> {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    builder.body(Body::from(body.to_string())).unwrap()
}

async fn sign_in(app: &Router, user_id: &str) -> String {
    let reply = send(
        app,
        post_json("/api/session", None, json!({ "user_id": user_id })),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    reply.session_pair()
}

async fn row_counts(store: &Store) -> (i64, i64, i64, i64) {
    store
        .call(|db| {
            let count =
                |sql: &str| -> i64 { db.conn().query_row(sql, [], |row| row.get(0)).unwrap() };
            (
                count("SELECT COUNT(*) FROM person"),
                count("SELECT COUNT(*) FROM patient"),
                count("SELECT COUNT(*) FROM appointment"),
                count("SELECT COUNT(*) FROM resource_reservation"),
            )
        })
        .await
        .unwrap()
}

#[tokio::test]
async fn stage_web_submission_is_unauthenticated_deduplicates_and_creates_zero_patient_or_schedule_rows()
 {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);

    let before = row_counts(&store).await;
    let raw = r#"{"first_name":"Zara","last_name":"Lin","requested_slot":"2026-12-01T09:00:00"}"#;

    let first = send(
        &app,
        post_json(
            "/api/web-staging/submissions",
            None,
            json!({
                "office_id": DEMO_OFFICE_ID,
                "source": "website",
                "external_id": "http-sub-1",
                "kind": "online_booking",
                "raw_json": raw,
            }),
        ),
    )
    .await;
    assert_eq!(first.status, StatusCode::CREATED);
    let first_body = first.json();
    let submission_id = first_body["id"].as_str().unwrap().to_string();
    assert_eq!(first_body["deduplicated"], false);
    assert_eq!(row_counts(&store).await, before);

    let second = send(
        &app,
        post_json(
            "/api/web-staging/submissions",
            None,
            json!({
                "office_id": DEMO_OFFICE_ID,
                "source": "website",
                "external_id": "http-sub-1",
                "kind": "online_booking",
                "raw_json": r#"{"first_name":"Zara","retry":true}"#,
            }),
        ),
    )
    .await;
    assert_eq!(second.status, StatusCode::OK);
    assert_eq!(
        second.json(),
        json!({ "id": submission_id, "deduplicated": true })
    );
    assert_eq!(row_counts(&store).await, before);

    let unknown_field = send(
        &app,
        post_json(
            "/api/web-staging/submissions",
            None,
            json!({
                "office_id": DEMO_OFFICE_ID,
                "source": "website",
                "external_id": "http-sub-bad-field",
                "kind": "intake_form",
                "raw_json": "{}",
                "extra": 1,
            }),
        ),
    )
    .await;
    assert_eq!(unknown_field.status, StatusCode::BAD_REQUEST);
    assert_eq!(unknown_field.json()["error"], "malformed_body");

    let invalid_json = send(
        &app,
        post_json(
            "/api/web-staging/submissions",
            None,
            json!({
                "office_id": DEMO_OFFICE_ID,
                "source": "website",
                "external_id": "http-sub-bad-json",
                "kind": "intake_form",
                "raw_json": "[1,2,3]",
            }),
        ),
    )
    .await;
    assert_eq!(invalid_json.status, StatusCode::CONFLICT);
    assert_eq!(invalid_json.json()["error"], "invalid_raw_json");

    let oversized = send(
        &app,
        post_json(
            "/api/web-staging/submissions",
            None,
            json!({
                "office_id": DEMO_OFFICE_ID,
                "source": "website",
                "external_id": "http-sub-huge",
                "kind": "intake_form",
                "raw_json": format!(r#"{{"pad":"{}"}}"#, "a".repeat(MAX_RAW_JSON_BYTES)),
            }),
        ),
    )
    .await;
    assert_eq!(oversized.status, StatusCode::CONFLICT);
    assert_eq!(oversized.json()["error"], "payload_too_large");

    let bad_office = send(
        &app,
        post_json(
            "/api/web-staging/submissions",
            None,
            json!({
                "office_id": MISSING_ID,
                "source": "website",
                "external_id": "http-sub-office",
                "kind": "intake_form",
                "raw_json": "{}",
            }),
        ),
    )
    .await;
    assert_eq!(bad_office.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn web_staging_list_get_process_decline_permissions_and_offline_skew_round_trip() {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    let cookie = sign_in(&app, DEMO_USER_ID).await;

    let (provider_id, operatory_id, appointment_type_id, existing_person_id, future_day) = store
        .call(|db| {
            let today = local_time::local_today(db, DEMO_OFFICE_ID).unwrap();
            let future = today + chrono::Duration::days(21);
            let provider_id: String = db
                .conn()
                .query_row(
                    "SELECT id FROM provider WHERE provider_role = 'dentist' AND terminated_on IS NULL ORDER BY id LIMIT 1",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            let operatory_id: String = db
                .conn()
                .query_row(
                    "SELECT id FROM operatory WHERE office_id = ?1 AND kind = 'chair' ORDER BY id LIMIT 1",
                    [DEMO_OFFICE_ID],
                    |row| row.get(0),
                )
                .unwrap();
            let type_id: String = db
                .conn()
                .query_row(
                    "SELECT id FROM appointment_type \
                     WHERE is_hidden = 0 AND (provider_role IS NULL OR provider_role = 'dentist') \
                     ORDER BY id LIMIT 1",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            let person_id: String = db
                .conn()
                .query_row(
                    "SELECT person_id FROM patient WHERE record_state = 'active' ORDER BY id LIMIT 1",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            (provider_id, operatory_id, type_id, person_id, date_text(future))
        })
        .await
        .unwrap();

    let stage = |external_id: &str, kind: &str| {
        post_json(
            "/api/web-staging/submissions",
            None,
            json!({
                "office_id": DEMO_OFFICE_ID,
                "source": "website",
                "external_id": external_id,
                "kind": kind,
                "raw_json": r#"{"first_name":"Tessa","last_name":"Moon"}"#,
            }),
        )
    };
    let sub1 = send(&app, stage("flow-1", "online_booking")).await.json()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let sub2 = send(&app, stage("flow-2", "online_booking")).await.json()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let sub3 = send(&app, stage("flow-3", "intake_form")).await.json()["id"]
        .as_str()
        .unwrap()
        .to_string();

    let bad_query = send(
        &app,
        get(
            &format!("/api/web-staging/submissions?office_id={DEMO_OFFICE_ID}&extra=1"),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(bad_query.status, StatusCode::BAD_REQUEST);

    let listed = send(
        &app,
        get(
            &format!("/api/web-staging/submissions?office_id={DEMO_OFFICE_ID}&outcome=pending"),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(listed.status, StatusCode::OK);
    assert_eq!(listed.json().as_array().unwrap().len(), 3);

    let fetched = send(
        &app,
        get(
            &format!("/api/web-staging/submissions/{sub1}"),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(fetched.status, StatusCode::OK);
    assert_eq!(fetched.json()["outcome"], "pending");
    assert_eq!(
        fetched.json()["allowed_actions"],
        json!(["match_existing", "create_patient", "decline"])
    );

    let starts_local = format!("{future_day}T09:00:00");
    let created = send(
        &app,
        post_json(
            &format!("/api/web-staging/submissions/{sub1}/process"),
            Some(&cookie),
            json!({
                "idempotency_key": "web-sub-create-book",
                "resolution": {
                    "action": "create_patient",
                    "person": {
                        "first_name": "Tessa",
                        "last_name": "Moon",
                        "birth_date": "1994-07-19",
                        "mobile_phone": "303-555-0188",
                        "email": "tessa@example.com",
                    },
                },
                "booking": {
                    "appointment_type_id": appointment_type_id,
                    "starts_local": starts_local,
                    "minutes": 60,
                    "operatory_id": operatory_id,
                    "provider_id": provider_id,
                },
            }),
        ),
    )
    .await;
    assert_eq!(created.status, StatusCode::OK);
    let created_body = created.json();
    assert_eq!(created_body["submission"]["outcome"], "booked");
    assert_eq!(
        created_body["submission"]["processed_command_id"],
        created_body["command_id"]
    );
    assert!(created_body["booked_appointment_id"].as_str().is_some());

    let reprocess = send(
        &app,
        post_json(
            &format!("/api/web-staging/submissions/{sub1}/process"),
            Some(&cookie),
            json!({
                "idempotency_key": "web-sub-reprocess",
                "resolution": {
                    "action": "match_person",
                    "person_id": existing_person_id,
                },
            }),
        ),
    )
    .await;
    assert_eq!(reprocess.status, StatusCode::CONFLICT);
    assert_eq!(reprocess.json()["error"], "submission_already_processed");

    let overlap = send(
        &app,
        post_json(
            &format!("/api/web-staging/submissions/{sub2}/process"),
            Some(&cookie),
            json!({
                "idempotency_key": "web-sub-overlap",
                "resolution": {
                    "action": "match_person",
                    "person_id": existing_person_id,
                },
                "booking": {
                    "appointment_type_id": appointment_type_id,
                    "starts_local": starts_local,
                    "minutes": 60,
                    "operatory_id": operatory_id,
                    "provider_id": provider_id,
                },
            }),
        ),
    )
    .await;
    assert_eq!(overlap.status, StatusCode::CONFLICT);
    assert_eq!(overlap.json()["error"], "resource_already_reserved");

    let matched = send(
        &app,
        post_json(
            &format!("/api/web-staging/submissions/{sub2}/process"),
            Some(&cookie),
            json!({
                "idempotency_key": "web-sub-match-only",
                "resolution": {
                    "action": "match_person",
                    "person_id": existing_person_id,
                },
            }),
        ),
    )
    .await;
    assert_eq!(matched.status, StatusCode::OK);
    assert_eq!(matched.json()["submission"]["outcome"], "matched_existing");

    let blank_decline = send(
        &app,
        post_json(
            &format!("/api/web-staging/submissions/{sub3}/decline"),
            Some(&cookie),
            json!({
                "idempotency_key": "web-sub-decline-blank",
                "reason": "   ",
            }),
        ),
    )
    .await;
    assert_eq!(blank_decline.status, StatusCode::CONFLICT);
    assert_eq!(blank_decline.json()["error"], "reason_required");

    let declined = send(
        &app,
        post_json(
            &format!("/api/web-staging/submissions/{sub3}/decline"),
            Some(&cookie),
            json!({
                "idempotency_key": "web-sub-decline-ok",
                "reason": "Duplicate spam inquiry",
            }),
        ),
    )
    .await;
    assert_eq!(declined.status, StatusCode::OK);
    assert_eq!(declined.json()["outcome"], "declined");
    assert_eq!(declined.json()["allowed_actions"], json!([]));

    store
        .call(|db| {
            db.conn()
                .execute(
                    "INSERT INTO user (id, name) VALUES (?1, 'Edit Only')",
                    [EDIT_ONLY_USER],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO role (id, name) VALUES (?1, 'Edit Only Role')",
                    [EDIT_ONLY_ROLE],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO role_permission (role_id, permission) VALUES (?1, 'patient.edit')",
                    [EDIT_ONLY_ROLE],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO user_role (id, user_id, role_id, effective_from) \
                     VALUES ('01JD000000000000000000UR91', ?1, ?2, '2020-01-01')",
                    [EDIT_ONLY_USER, EDIT_ONLY_ROLE],
                )
                .unwrap();
        })
        .await
        .unwrap();
    let edit_only_cookie = sign_in(&app, EDIT_ONLY_USER).await;
    let sub4 = send(&app, stage("flow-4", "online_booking")).await.json()["id"]
        .as_str()
        .unwrap()
        .to_string();

    for target_id in [&sub4[..], MISSING_ID, "not-an-id"] {
        let denied = send(
            &app,
            post_json(
                &format!("/api/web-staging/submissions/{target_id}/process"),
                Some(&edit_only_cookie),
                json!({
                    "idempotency_key": format!("no-book-{target_id}"),
                    "resolution": {
                        "action": "match_person",
                        "person_id": existing_person_id,
                    },
                    "booking": {
                        "appointment_type_id": appointment_type_id,
                        "starts_local": starts_local,
                        "minutes": 60,
                        "operatory_id": operatory_id,
                        "provider_id": provider_id,
                    },
                }),
            ),
        )
        .await;
        assert_eq!(denied.status, StatusCode::FORBIDDEN);
        assert_eq!(
            denied.json(),
            json!({ "error": "forbidden", "message": "schedule.book" })
        );
    }

    store
        .call(|db| {
            db.set_offline_mode(Some(OfflineMode {
                office_pc_id: "front-desk-pc".to_string(),
                skew_ms: OFFLINE_SKEW_LIMIT_MS + 5_000,
                limit_ms: OFFLINE_SKEW_LIMIT_MS,
            }));
        })
        .await
        .unwrap();
    let skew_decline = send(
        &app,
        post_json(
            &format!("/api/web-staging/submissions/{sub4}/decline"),
            Some(&cookie),
            json!({
                "idempotency_key": "web-sub-skew-decline",
                "reason": "Blocked by skew",
            }),
        ),
    )
    .await;
    assert_eq!(skew_decline.status, StatusCode::CONFLICT);
    assert_eq!(skew_decline.json()["error"], "offline_clock_skew_exceeded");

    let skew_process = send(
        &app,
        post_json(
            &format!("/api/web-staging/submissions/{sub4}/process"),
            Some(&cookie),
            json!({
                "idempotency_key": "web-sub-skew-process",
                "resolution": {
                    "action": "match_person",
                    "person_id": existing_person_id,
                },
            }),
        ),
    )
    .await;
    assert_eq!(skew_process.status, StatusCode::CONFLICT);
    assert_eq!(skew_process.json()["error"], "offline_clock_skew_exceeded");
}
