use api::app::{AppState, Mode, router};
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use chrono::{FixedOffset, NaiveDate, TimeZone};
use prakari::commands::CommandRequest;
use prakari::db::{Clock, Db};
use prakari::demo::{self, DEMO_MANAGER_USER_ID, DEMO_STOCK_FRONT_DESK_USER_ID};
use prakari::labs;
use serde_json::{Value, json};
use tower::ServiceExt;

const DENTIST_USER_ID: &str = "01JD0000000000000000000012";
const OWNER_USER_ID: &str = "01JD0000000000000000000013";

struct Reply {
    status: StatusCode,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }
}

async fn send(app: &Router, request: Request<Body>) -> (Reply, Option<String>) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let set_cookie = response.headers().get(header::SET_COOKIE).map(|value| {
        value
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string()
    });
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec();
    (Reply { status, body }, set_cookie)
}

fn get(path: &str, cookie: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder().method(Method::GET).uri(path);
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    builder.body(Body::empty()).unwrap()
}

fn post(path: &str, cookie: Option<&str>, body: Value) -> Request<Body> {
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
    let request = Request::builder()
        .method(Method::POST)
        .uri("/api/session")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({ "user_id": user_id }).to_string()))
        .unwrap();
    let (reply, cookie) = send(app, request).await;
    assert_eq!(reply.status, StatusCode::OK);
    cookie.unwrap()
}

fn friday_before_thanksgiving_store() -> (Router, Store, String, String, String) {
    let instant = FixedOffset::west_opt(6 * 3600)
        .unwrap()
        .with_ymd_and_hms(2026, 11, 20, 10, 0, 0)
        .unwrap();
    let db = Db::create_prakari_in_memory(Clock::Fixed(instant)).unwrap();
    demo::seed_demo(
        &db,
        NaiveDate::from_ymd_opt(2026, 11, 20).unwrap(),
        &demo::EVERY_WEEKDAY,
    )
    .unwrap();
    let dental_arts_id: String = db
        .conn()
        .query_row("SELECT id FROM lab WHERE name = 'Dental Arts'", [], |row| {
            row.get(0)
        })
        .unwrap();
    let owner_req = |key: &'static str| CommandRequest {
        user_id: OWNER_USER_ID,
        idempotency_key: key,
        request_hash: key,
    };
    let zenith_id = labs::set_lab(
        &db,
        &owner_req("lab-z"),
        "Zenith Crown",
        Some("555-0299"),
        5,
    )
    .unwrap();
    let acme_id = labs::set_lab(&db, &owner_req("lab-a"), "Acme Dental", None, 3).unwrap();
    labs::set_holiday(
        &db,
        &owner_req("hol-tg"),
        NaiveDate::from_ymd_opt(2026, 11, 26).unwrap(),
        "Thanksgiving",
    )
    .unwrap();
    let store = Store::spawn(db);
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    (app, store, acme_id, dental_arts_id, zenith_id)
}

#[tokio::test]
async fn the_labs_read_returns_each_lab_with_the_due_date_for_a_case_sent_today() {
    let (app, store, acme_id, dental_arts_id, zenith_id) = friday_before_thanksgiving_store();
    let cookie = sign_in(&app, DENTIST_USER_ID).await;
    let (reply, _) = send(&app, get("/api/labs", Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        reply.json(),
        json!([
            {
                "id": acme_id,
                "name": "Acme Dental",
                "phone": Value::Null,
                "turnaround_business_days": 3,
                "due_on": "2026-11-25",
            },
            {
                "id": dental_arts_id,
                "name": "Dental Arts",
                "phone": "312-555-0142",
                "turnaround_business_days": 10,
                "due_on": "2026-12-07",
            },
            {
                "id": zenith_id,
                "name": "Zenith Crown",
                "phone": "555-0299",
                "turnaround_business_days": 5,
                "due_on": "2026-11-30",
            },
        ])
    );
    let named_patient: i64 = store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT COUNT(*) FROM audit_event \
                     WHERE action IN ('lab_directory', 'set_lab', 'set_holiday') \
                       AND patient_id IS NOT NULL",
                    [],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(named_patient, 0);
}

#[tokio::test]
async fn a_user_without_chart_record_gets_403_and_one_denied_row() {
    let (app, store, _, _, _) = friday_before_thanksgiving_store();
    let cookie = sign_in(&app, DEMO_STOCK_FRONT_DESK_USER_ID).await;
    let (reply, _) = send(&app, get("/api/labs", Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.json(), json!({ "error": "forbidden" }));
    let denied: Vec<(String, String, Option<String>, Option<String>)> = store
        .call(|db| {
            db.conn()
                .prepare(
                    "SELECT action, outcome, permission, patient_id FROM audit_event \
                     WHERE action = 'lab_directory' ORDER BY position",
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
        .unwrap();
    assert_eq!(
        denied,
        vec![(
            "lab_directory".to_string(),
            "denied".to_string(),
            Some("chart.record".to_string()),
            None,
        )]
    );
}

#[tokio::test]
async fn an_unknown_query_key_is_refused() {
    let (app, _, _, _, _) = friday_before_thanksgiving_store();
    let cookie = sign_in(&app, DENTIST_USER_ID).await;
    let (reply, _) = send(&app, get("/api/labs?extra=1", Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert_eq!(reply.json(), json!({ "error": "malformed_body" }));
}

#[tokio::test]
async fn the_office_manager_reads_adds_and_updates_labs_and_replays_idempotently() {
    let (app, store, acme_id, dental_arts_id, zenith_id) = friday_before_thanksgiving_store();
    let manager = sign_in(&app, DEMO_MANAGER_USER_ID).await;

    let (initial, _) = send(&app, get("/api/labs", Some(&manager))).await;
    assert_eq!(initial.status, StatusCode::OK);
    assert_eq!(initial.json().as_array().unwrap().len(), 3);

    let add_body = json!({
        "idempotency_key": "set-lab-pacific-1",
        "name": " Pacific Crown ",
        "phone": " 303-555-0188 ",
        "turnaround_business_days": 7,
    });
    let (added, _) = send(&app, post("/api/labs", Some(&manager), add_body.clone())).await;
    assert_eq!(added.status, StatusCode::OK);
    let pacific_id = added.json()["id"].as_str().unwrap().to_string();
    assert!(!pacific_id.is_empty());

    let (replayed, _) = send(&app, post("/api/labs", Some(&manager), add_body)).await;
    assert_eq!(replayed.status, StatusCode::OK);
    assert_eq!(replayed.json(), json!({ "id": pacific_id }));

    let (reused, _) = send(
        &app,
        post(
            "/api/labs",
            Some(&manager),
            json!({
                "idempotency_key": "set-lab-pacific-1",
                "name": "Pacific Crown",
                "phone": "303-555-0199",
                "turnaround_business_days": 4,
            }),
        ),
    )
    .await;
    assert_eq!(reused.status, StatusCode::CONFLICT);
    assert_eq!(reused.json(), json!({ "error": "idempotency_key_reused" }));

    let (updated, _) = send(
        &app,
        post(
            "/api/labs",
            Some(&manager),
            json!({
                "idempotency_key": "set-lab-pacific-2",
                "name": "Pacific Crown",
                "phone": "   ",
                "turnaround_business_days": 2,
            }),
        ),
    )
    .await;
    assert_eq!(updated.status, StatusCode::OK);
    assert_eq!(updated.json(), json!({ "id": pacific_id }));

    let (after, _) = send(&app, get("/api/labs", Some(&manager))).await;
    assert_eq!(after.status, StatusCode::OK);
    assert_eq!(
        after.json(),
        json!([
            {
                "id": acme_id,
                "name": "Acme Dental",
                "phone": Value::Null,
                "turnaround_business_days": 3,
                "due_on": "2026-11-25",
            },
            {
                "id": dental_arts_id,
                "name": "Dental Arts",
                "phone": "312-555-0142",
                "turnaround_business_days": 10,
                "due_on": "2026-12-07",
            },
            {
                "id": pacific_id,
                "name": "Pacific Crown",
                "phone": Value::Null,
                "turnaround_business_days": 2,
                "due_on": "2026-11-24",
            },
            {
                "id": zenith_id,
                "name": "Zenith Crown",
                "phone": "555-0299",
                "turnaround_business_days": 5,
                "due_on": "2026-11-30",
            },
        ])
    );

    let manager_audits: Vec<(String, String, Option<String>)> = store
        .call(move |db| {
            db.conn()
                .prepare(
                    "SELECT outcome, target_table, target_id, patient_id FROM audit_event \
                     WHERE action = 'set_lab' AND user_id = ?1 ORDER BY position",
                )
                .unwrap()
                .query_map([DEMO_MANAGER_USER_ID], |row| {
                    let outcome: String = row.get(0)?;
                    let table: String = row.get(1)?;
                    let target_id: String = row.get(2)?;
                    let patient_id: Option<String> = row.get(3)?;
                    assert!(!target_id.is_empty());
                    if outcome == "success" {
                        assert_eq!(target_id, pacific_id);
                    }
                    Ok((outcome, table, patient_id))
                })
                .unwrap()
                .map(Result::unwrap)
                .collect()
        })
        .await
        .unwrap();
    assert_eq!(
        manager_audits,
        vec![
            ("success".to_string(), "lab".to_string(), None),
            ("failed".to_string(), "command".to_string(), None),
            ("success".to_string(), "lab".to_string(), None),
        ]
    );
}

#[tokio::test]
async fn posting_a_lab_without_setup_catalog_is_forbidden_before_validation_and_audited() {
    let (app, store, _, _, _) = friday_before_thanksgiving_store();
    let (unauth, _) = send(
        &app,
        post(
            "/api/labs",
            None,
            json!({
                "idempotency_key": "unauth-lab",
                "name": "Pacific Crown",
                "phone": "303-555-0188",
                "turnaround_business_days": 5,
            }),
        ),
    )
    .await;
    assert_eq!(unauth.status, StatusCode::UNAUTHORIZED);
    assert_eq!(unauth.json(), json!({ "error": "unauthenticated" }));

    for (user_id, key) in [
        (DENTIST_USER_ID, "dentist-lab"),
        (DEMO_STOCK_FRONT_DESK_USER_ID, "fd-lab"),
    ] {
        let cookie = sign_in(&app, user_id).await;
        let (reply, _) = send(
            &app,
            post(
                "/api/labs",
                Some(&cookie),
                json!({
                    "idempotency_key": key,
                    "name": "   ",
                    "phone": Value::Null,
                    "turnaround_business_days": 0,
                }),
            ),
        )
        .await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN);
        assert_eq!(reply.json(), json!({ "error": "forbidden" }));
    }

    let denied: Vec<(String, String, Option<String>, Option<String>)> = store
        .call(|db| {
            db.conn()
                .prepare(
                    "SELECT user_id, outcome, permission, patient_id FROM audit_event \
                     WHERE action = 'set_lab' AND outcome = 'denied' ORDER BY position",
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
        .unwrap();
    assert_eq!(
        denied,
        vec![
            (
                DENTIST_USER_ID.to_string(),
                "denied".to_string(),
                Some("setup.catalog".to_string()),
                None,
            ),
            (
                DEMO_STOCK_FRONT_DESK_USER_ID.to_string(),
                "denied".to_string(),
                Some("setup.catalog".to_string()),
                None,
            ),
        ]
    );
}

#[tokio::test]
async fn posting_a_lab_refuses_blank_names_bad_turnarounds_empty_keys_and_unknown_fields() {
    let (app, _, _, _, _) = friday_before_thanksgiving_store();
    let manager = sign_in(&app, DEMO_MANAGER_USER_ID).await;

    let (blank, _) = send(
        &app,
        post(
            "/api/labs",
            Some(&manager),
            json!({
                "idempotency_key": "lab-blank",
                "name": "   ",
                "phone": "303-555-0188",
                "turnaround_business_days": 5,
            }),
        ),
    )
    .await;
    assert_eq!(blank.status, StatusCode::CONFLICT);
    assert_eq!(
        blank.json(),
        json!({ "error": "lab_needs_name", "message": "Enter the name of the lab." })
    );

    for (key, days) in [("lab-zero", 0), ("lab-high", 61)] {
        let (reply, _) = send(
            &app,
            post(
                "/api/labs",
                Some(&manager),
                json!({
                    "idempotency_key": key,
                    "name": "Pacific Crown",
                    "phone": Value::Null,
                    "turnaround_business_days": days,
                }),
            ),
        )
        .await;
        assert_eq!(reply.status, StatusCode::CONFLICT);
        assert_eq!(
            reply.json(),
            json!({
                "error": "lab_turnaround_out_of_range",
                "message": "Turnaround must be 1 to 60 business days.",
            })
        );
    }

    let (empty_key, _) = send(
        &app,
        post(
            "/api/labs",
            Some(&manager),
            json!({
                "idempotency_key": "",
                "name": "Pacific Crown",
                "turnaround_business_days": 5,
            }),
        ),
    )
    .await;
    assert_eq!(empty_key.status, StatusCode::BAD_REQUEST);
    assert_eq!(
        empty_key.json(),
        json!({ "error": "empty_idempotency_key" })
    );

    let (extra_field, _) = send(
        &app,
        post(
            "/api/labs",
            Some(&manager),
            json!({
                "idempotency_key": "lab-extra",
                "name": "Pacific Crown",
                "turnaround_business_days": 5,
                "extra": true,
            }),
        ),
    )
    .await;
    assert_eq!(extra_field.status, StatusCode::BAD_REQUEST);
    assert_eq!(extra_field.json(), json!({ "error": "malformed_body" }));
}
