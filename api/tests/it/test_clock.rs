use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use serde_json::{Value, json};
use tower::ServiceExt;

use api::app::{AppState, Mode, router};
use api::startup;
use api::test_clock::{self, TestClock};

async fn send(app: &Router, request: Request<Body>) -> (StatusCode, String, Value) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let cookie = response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .find_map(|value| value.to_str().ok())
        .and_then(|text| text.split(';').next())
        .unwrap_or("")
        .to_string();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, cookie, body)
}

fn post_json(uri: &str, cookie: Option<&str>, payload: Value) -> Request<Body> {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    builder.body(Body::from(payload.to_string())).unwrap()
}

fn get_req(uri: &str, cookie: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder().method(Method::GET).uri(uri);
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    builder.body(Body::empty()).unwrap()
}

#[tokio::test]
async fn default_router_does_not_mount_test_clock() {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store, Mode::Demo), None);

    let (read_status, _, _) = send(&app, get_req("/api/test/clock", None)).await;
    assert_eq!(read_status, StatusCode::NOT_FOUND);

    let (write_status, _, _) = send(
        &app,
        post_json("/api/test/clock", None, json!({ "mode": "reset" })),
    )
    .await;
    assert_eq!(write_status, StatusCode::NOT_FOUND);

    let (peer_read, _, _) = send(&app, get_req("/api/test/peer", None)).await;
    assert_eq!(peer_read, StatusCode::NOT_FOUND);
    let (peer_write, _, _) = send(
        &app,
        post_json("/api/test/peer", None, json!({ "address": "203.0.113.9" })),
    )
    .await;
    assert_eq!(peer_write, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn test_clock_freeze_advance_travel_reset_and_session_expiry() {
    let store = startup::every_day_demo_store().unwrap();
    let clock = TestClock::new(store.clone());
    let app = test_clock::mount(
        router(
            AppState::with_sessions(store, Mode::Demo, clock.sessions()),
            None,
        ),
        clock,
    );

    let (mode_status, _, mode_body) = send(&app, get_req("/api/mode", None)).await;
    assert_eq!(mode_status, StatusCode::OK);
    let user_id = mode_body["demo_users"][0]["user_id"]
        .as_str()
        .unwrap()
        .to_string();

    let (sign_status, cookie, _) = send(
        &app,
        post_json("/api/session", None, json!({ "user_id": user_id })),
    )
    .await;
    assert_eq!(sign_status, StatusCode::OK);
    assert!(!cookie.is_empty());

    let (frozen_status, _, frozen_body) = send(
        &app,
        post_json(
            "/api/test/clock",
            None,
            json!({ "mode": "freeze", "at": "2031-04-15T14:30:00Z" }),
        ),
    )
    .await;
    assert_eq!(frozen_status, StatusCode::OK);
    assert_eq!(frozen_body["mode"], "freeze");
    assert_eq!(frozen_body["server_now"], "2031-04-15T14:30:00.000Z");

    let (expired_after_jump, _, _) = send(&app, get_req("/api/session", Some(&cookie))).await;
    assert_eq!(expired_after_jump, StatusCode::UNAUTHORIZED);

    let (sign_at_freeze, frozen_cookie, _) = send(
        &app,
        post_json("/api/session", None, json!({ "user_id": user_id })),
    )
    .await;
    assert_eq!(sign_at_freeze, StatusCode::OK);

    let (session_status, _, session_body) =
        send(&app, get_req("/api/session", Some(&frozen_cookie))).await;
    assert_eq!(session_status, StatusCode::OK);
    assert_eq!(session_body["server_now"], "2031-04-15T14:30:00.000Z");

    let (adv_status, _, adv_body) = send(
        &app,
        post_json(
            "/api/test/clock",
            None,
            json!({ "mode": "advance", "ms": 31 * 60 * 1000 }),
        ),
    )
    .await;
    assert_eq!(adv_status, StatusCode::OK);
    assert_eq!(adv_body["mode"], "freeze");
    assert_eq!(adv_body["server_now"], "2031-04-15T15:01:00.000Z");

    let (expired_status, _, _) = send(&app, get_req("/api/session", Some(&frozen_cookie))).await;
    assert_eq!(expired_status, StatusCode::UNAUTHORIZED);

    let (travel_status, _, travel_body) = send(
        &app,
        post_json(
            "/api/test/clock",
            None,
            json!({ "mode": "travel", "at": "2032-08-20T10:00:00Z" }),
        ),
    )
    .await;
    assert_eq!(travel_status, StatusCode::OK);
    assert_eq!(travel_body["mode"], "travel");
    assert!(
        travel_body["server_now"]
            .as_str()
            .unwrap()
            .starts_with("2032-08-20T10:00:")
    );

    let (reset_status, _, reset_body) = send(
        &app,
        post_json("/api/test/clock", None, json!({ "mode": "reset" })),
    )
    .await;
    assert_eq!(reset_status, StatusCode::OK);
    assert_eq!(reset_body["mode"], "system");
    assert!(reset_body["offset_ms"].as_i64().unwrap().abs() < 2_000);

    let (re_status, fresh_cookie, _) = send(
        &app,
        post_json("/api/session", None, json!({ "user_id": user_id })),
    )
    .await;
    assert_eq!(re_status, StatusCode::OK);

    let (still_status, _, _) = send(&app, get_req("/api/session", Some(&fresh_cookie))).await;
    assert_eq!(still_status, StatusCode::OK);
}

#[tokio::test]
async fn test_clock_rejects_invalid_timestamp() {
    let store = startup::every_day_demo_store().unwrap();
    let clock = TestClock::new(store.clone());
    let app = test_clock::mount(
        router(
            AppState::with_sessions(store, Mode::Demo, clock.sessions()),
            None,
        ),
        clock,
    );

    let (status, _, body) = send(
        &app,
        post_json(
            "/api/test/clock",
            None,
            json!({ "mode": "freeze", "at": "not-a-date" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "invalid_clock");
}
