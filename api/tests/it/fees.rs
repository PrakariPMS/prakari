use api::app::{AppState, Mode, router};
use api::startup;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use chrono::NaiveDate;
use prakari::demo::{DEMO_MANAGER_USER_ID, DEMO_STOCK_FRONT_DESK_USER_ID};
use prakari::fee_catalog::find_fee_cents;
use serde_json::{Value, json};
use tower::ServiceExt;

const UNKNOWN: &str = "01JD00000000000000000099ZZ";
const STANDARD_SCHEDULE: &str = "01JD0000000000000000000081";
const ALLOWED_SCHEDULE: &str = "01JD0000000000000000000082";
const COMPOSITE_SCHEDULE: &str = "01JD0000000000000000000083";
const SMILE_CLUB_SCHEDULE: &str = "01JD0000000000000000000084";
const DHMO_SCHEDULE: &str = "01JD0000000000000000000087";
const CROWN_CODE: &str = "01JD0000000000000000000069";
const DEMO_OFFICE: &str = "01JD0000000000000000000003";
const DENTIST: &str = "01JD0000000000000000000030";
const NEGATIVE_FEE_MESSAGE: &str = "The fee cannot be less than zero.";

struct Reply {
    status: StatusCode,
    cookie: Option<String>,
    body: Vec<u8>,
}

async fn send(app: &Router, request: Request<Body>) -> Reply {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let cookie = response
        .headers()
        .get(header::SET_COOKIE)
        .map(|value| value.to_str().unwrap().to_string());
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec();
    Reply {
        status,
        cookie,
        body,
    }
}

fn demo() -> (Router, api::store::Store) {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    (app, store)
}

async fn cookie_for(app: &Router, user_id: &str) -> String {
    let sent = send(
        app,
        Request::builder()
            .method(Method::POST)
            .uri("/api/session")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(format!(r#"{{"user_id":"{user_id}"}}"#)))
            .unwrap(),
    )
    .await;
    assert_eq!(sent.status, StatusCode::OK);
    sent.cookie.unwrap().split(';').next().unwrap().to_string()
}

fn get(path: &str, cookie: &str) -> Request<Body> {
    Request::builder()
        .method(Method::GET)
        .uri(path)
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap()
}

fn post_json(path: &str, cookie: &str, body: Value) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::COOKIE, cookie)
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn parse_json(bytes: &[u8]) -> Value {
    serde_json::from_slice(bytes).unwrap()
}

#[tokio::test]
async fn fee_schedules_and_procedure_codes_require_setup_catalog_and_return_ordered_lists() {
    let (app, _store) = demo();
    let front_desk = cookie_for(&app, DEMO_STOCK_FRONT_DESK_USER_ID).await;
    let manager = cookie_for(&app, DEMO_MANAGER_USER_ID).await;

    for path in ["/api/fee-schedules", "/api/procedure-codes"] {
        let denied = send(&app, get(path, &front_desk)).await;
        assert_eq!(denied.status, StatusCode::FORBIDDEN);
        assert_eq!(parse_json(&denied.body), json!({ "error": "forbidden" }));
    }

    let schedules_reply = send(&app, get("/api/fee-schedules", &manager)).await;
    assert_eq!(schedules_reply.status, StatusCode::OK);
    assert_eq!(
        parse_json(&schedules_reply.body),
        json!([
            { "id": COMPOSITE_SCHEDULE, "name": "Composite plan fee" },
            { "id": ALLOWED_SCHEDULE, "name": "Delta PPO allowed" },
            { "id": DHMO_SCHEDULE, "name": "DeltaCare USA DHMO" },
            { "id": SMILE_CLUB_SCHEDULE, "name": "Smile Club" },
            { "id": STANDARD_SCHEDULE, "name": "Standard" },
        ])
    );

    let codes_reply = send(&app, get("/api/procedure-codes", &manager)).await;
    assert_eq!(codes_reply.status, StatusCode::OK);
    let codes = parse_json(&codes_reply.body);
    let rows = codes.as_array().unwrap();
    assert!(rows.len() >= 15);
    assert!(rows.contains(&json!({
        "id": CROWN_CODE,
        "code": "DEMO-CRN",
        "label": "Crown",
    })));
    let code_texts: Vec<&str> = rows
        .iter()
        .map(|row| row["code"].as_str().unwrap())
        .collect();
    let mut sorted = code_texts.clone();
    sorted.sort();
    assert_eq!(code_texts, sorted);
}

#[tokio::test]
async fn post_fee_sets_effective_dated_amount_without_mutating_earlier_dates_and_replays_idempotently()
 {
    let (app, store) = demo();
    let manager = cookie_for(&app, DEMO_MANAGER_USER_ID).await;
    let path = format!("/api/fee-schedules/{ALLOWED_SCHEDULE}/fees");
    let body = json!({
        "idempotency_key": "mid-year-crown",
        "procedure_code_id": CROWN_CODE,
        "effective_from": "2026-07-01",
        "amount_cents": 116000,
    });

    let first = send(&app, post_json(&path, &manager, body.clone())).await;
    assert_eq!(first.status, StatusCode::OK);
    assert_eq!(
        parse_json(&first.body),
        json!({
            "fee_schedule_id": ALLOWED_SCHEDULE,
            "procedure_code_id": CROWN_CODE,
            "effective_from": "2026-07-01",
            "amount_cents": 116000,
        })
    );

    let replay = send(&app, post_json(&path, &manager, body)).await;
    assert_eq!(replay.status, StatusCode::OK);
    assert_eq!(parse_json(&replay.body), parse_json(&first.body));

    let conflict = send(
        &app,
        post_json(
            &path,
            &manager,
            json!({
                "idempotency_key": "mid-year-crown",
                "procedure_code_id": CROWN_CODE,
                "effective_from": "2026-07-01",
                "amount_cents": 115000,
            }),
        ),
    )
    .await;
    assert_eq!(conflict.status, StatusCode::CONFLICT);
    assert_eq!(
        parse_json(&conflict.body),
        json!({ "error": "idempotency_key_reused" })
    );

    let (before, on_date) = store
        .call(|db| {
            let before = find_fee_cents(
                db,
                ALLOWED_SCHEDULE,
                CROWN_CODE,
                DEMO_OFFICE,
                DENTIST,
                NaiveDate::from_ymd_opt(2026, 6, 28).unwrap(),
            )
            .unwrap();
            let on_date = find_fee_cents(
                db,
                ALLOWED_SCHEDULE,
                CROWN_CODE,
                DEMO_OFFICE,
                DENTIST,
                NaiveDate::from_ymd_opt(2026, 7, 1).unwrap(),
            )
            .unwrap();
            (before, on_date)
        })
        .await
        .unwrap();
    assert_eq!(before, Some(118_000));
    assert_eq!(on_date, Some(116_000));
}

#[tokio::test]
async fn post_fee_maps_every_refusal_and_validation_failure_to_exact_status_code_and_message() {
    let (app, _store) = demo();
    let front_desk = cookie_for(&app, DEMO_STOCK_FRONT_DESK_USER_ID).await;
    let manager = cookie_for(&app, DEMO_MANAGER_USER_ID).await;
    let valid_path = format!("/api/fee-schedules/{ALLOWED_SCHEDULE}/fees");

    let forbidden = send(
        &app,
        post_json(
            &valid_path,
            &front_desk,
            json!({
                "idempotency_key": "fd-denied",
                "procedure_code_id": CROWN_CODE,
                "effective_from": "2026-07-01",
                "amount_cents": 116000,
            }),
        ),
    )
    .await;
    assert_eq!(forbidden.status, StatusCode::FORBIDDEN);
    assert_eq!(parse_json(&forbidden.body), json!({ "error": "forbidden" }));

    let unknown_field = send(
        &app,
        post_json(
            &valid_path,
            &manager,
            json!({
                "idempotency_key": "stray",
                "procedure_code_id": CROWN_CODE,
                "effective_from": "2026-07-01",
                "amount_cents": 116000,
                "extra": true,
            }),
        ),
    )
    .await;
    assert_eq!(unknown_field.status, StatusCode::BAD_REQUEST);
    assert_eq!(
        parse_json(&unknown_field.body),
        json!({ "error": "malformed_body" })
    );

    let empty_key = send(
        &app,
        post_json(
            &valid_path,
            &manager,
            json!({
                "idempotency_key": "",
                "procedure_code_id": CROWN_CODE,
                "effective_from": "2026-07-01",
                "amount_cents": 116000,
            }),
        ),
    )
    .await;
    assert_eq!(empty_key.status, StatusCode::BAD_REQUEST);
    assert_eq!(
        parse_json(&empty_key.body),
        json!({ "error": "empty_idempotency_key" })
    );

    let bad_date = send(
        &app,
        post_json(
            &valid_path,
            &manager,
            json!({
                "idempotency_key": "bad-date",
                "procedure_code_id": CROWN_CODE,
                "effective_from": "2026-02-30",
                "amount_cents": 116000,
            }),
        ),
    )
    .await;
    assert_eq!(bad_date.status, StatusCode::BAD_REQUEST);
    assert_eq!(
        parse_json(&bad_date.body),
        json!({ "error": "invalid_date" })
    );

    let negative = send(
        &app,
        post_json(
            &valid_path,
            &manager,
            json!({
                "idempotency_key": "negative",
                "procedure_code_id": CROWN_CODE,
                "effective_from": "2026-07-01",
                "amount_cents": -1,
            }),
        ),
    )
    .await;
    assert_eq!(negative.status, StatusCode::CONFLICT);
    assert_eq!(
        parse_json(&negative.body),
        json!({ "error": "negative_fee", "message": NEGATIVE_FEE_MESSAGE })
    );

    let unknown_schedule = send(
        &app,
        post_json(
            &format!("/api/fee-schedules/{UNKNOWN}/fees"),
            &manager,
            json!({
                "idempotency_key": "unknown-schedule",
                "procedure_code_id": CROWN_CODE,
                "effective_from": "2026-07-01",
                "amount_cents": 116000,
            }),
        ),
    )
    .await;
    assert_eq!(unknown_schedule.status, StatusCode::NOT_FOUND);
    assert_eq!(
        parse_json(&unknown_schedule.body),
        json!({ "error": "not_found" })
    );

    let unknown_code = send(
        &app,
        post_json(
            &valid_path,
            &manager,
            json!({
                "idempotency_key": "unknown-code",
                "procedure_code_id": UNKNOWN,
                "effective_from": "2026-07-01",
                "amount_cents": 116000,
            }),
        ),
    )
    .await;
    assert_eq!(unknown_code.status, StatusCode::NOT_FOUND);
    assert_eq!(
        parse_json(&unknown_code.body),
        json!({ "error": "unknown_procedure_code" })
    );

    let unknown_office = send(
        &app,
        post_json(
            &valid_path,
            &manager,
            json!({
                "idempotency_key": "unknown-office",
                "procedure_code_id": CROWN_CODE,
                "effective_from": "2026-07-01",
                "amount_cents": 116000,
                "office_id": UNKNOWN,
            }),
        ),
    )
    .await;
    assert_eq!(unknown_office.status, StatusCode::NOT_FOUND);
    assert_eq!(
        parse_json(&unknown_office.body),
        json!({ "error": "unknown_office" })
    );

    let unknown_provider = send(
        &app,
        post_json(
            &valid_path,
            &manager,
            json!({
                "idempotency_key": "unknown-provider",
                "procedure_code_id": CROWN_CODE,
                "effective_from": "2026-07-01",
                "amount_cents": 116000,
                "office_id": DEMO_OFFICE,
                "provider_id": UNKNOWN,
            }),
        ),
    )
    .await;
    assert_eq!(unknown_provider.status, StatusCode::NOT_FOUND);
    assert_eq!(
        parse_json(&unknown_provider.body),
        json!({ "error": "unknown_provider" })
    );
}
