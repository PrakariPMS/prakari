use api::app::{AppState, Mode, router};
use api::startup;
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use chrono::DateTime;
use prakari::db::{Clock, OfflineMode};
use prakari::demo::{DEMO_MANAGER_USER_ID, DEMO_OFFICE_ID, DEMO_STOCK_FRONT_DESK_USER_ID};
use prakari::offline_clock::OFFLINE_SKEW_LIMIT_MS;
use serde_json::{Value, json};
use tower::ServiceExt;

const UNKNOWN_OFFICE: &str = "01JD0000000000000000009998";
const MALFORMED_OFFICE: &str = "not-an-office-id";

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
        let cookie = self.set_cookie.as_deref().unwrap();
        cookie.split(';').next().unwrap().to_string()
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

async fn demo_with_fixed_clock(rfc3339: &str) -> (Router, Store, String) {
    let store = startup::every_day_demo_store().unwrap();
    let clock = Clock::Fixed(DateTime::parse_from_rfc3339(rfc3339).unwrap());
    store.set_clock(clock).await.unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    let owner_id = store
        .call(|db| prakari::users::owner_user_id(db).unwrap().unwrap())
        .await
        .unwrap();
    let owner_cookie = sign_in(&app, &owner_id).await;
    (app, store, owner_cookie)
}

#[tokio::test]
async fn post_heartbeat_and_get_clock_status_surface_skew_blocking_and_tray_warning() {
    let (app, _store, owner_cookie) = demo_with_fixed_clock("2026-11-25T16:00:00Z").await;

    let initial = send(
        &app,
        get(
            &format!("/api/offline/clock-status?office_id={DEMO_OFFICE_ID}&office_pc_id=desk-pc-1"),
            Some(&owner_cookie),
        ),
    )
    .await;
    assert_eq!(initial.status, StatusCode::OK);
    assert_eq!(
        initial.json(),
        json!({
            "office_id": DEMO_OFFICE_ID,
            "office_pc_id": "desk-pc-1",
            "skew_ms": null,
            "limit_ms": OFFLINE_SKEW_LIMIT_MS,
            "offline_writes_blocked": false,
            "tray_warning": null,
            "last_heartbeat_at": null,
            "office_clock_utc": null,
            "server_clock_utc": null,
        })
    );

    let ok_hb = send(
        &app,
        post_json(
            "/api/offline/heartbeat",
            Some(&owner_cookie),
            json!({
                "idempotency_key": "hb-http-ok",
                "office_pc_id": "desk-pc-1",
                "office_id": DEMO_OFFICE_ID,
                "office_clock_utc": "2026-11-25T16:00:30Z",
            }),
        ),
    )
    .await;
    assert_eq!(ok_hb.status, StatusCode::CREATED);
    let ok_body = ok_hb.json();
    assert_eq!(ok_body["office_pc_id"], json!("desk-pc-1"));
    assert_eq!(ok_body["office_id"], json!(DEMO_OFFICE_ID));
    assert_eq!(
        ok_body["office_clock_utc"],
        json!("2026-11-25T16:00:30.000Z")
    );
    assert_eq!(
        ok_body["server_clock_utc"],
        json!("2026-11-25T16:00:00.000Z")
    );
    assert_eq!(ok_body["skew_ms"], json!(30_000));
    assert_eq!(ok_body["limit_ms"], json!(120_000));
    assert_eq!(ok_body["exceeds_limit"], json!(false));
    assert_eq!(ok_body["offline_writes_blocked"], json!(false));
    assert_eq!(ok_body["tray_warning"], Value::Null);
    assert_eq!(ok_body["recorded_at"], json!("2026-11-25T16:00:00.000Z"));

    let blocked_hb = send(
        &app,
        post_json(
            "/api/offline/heartbeat",
            Some(&owner_cookie),
            json!({
                "idempotency_key": "hb-http-blocked",
                "office_pc_id": "desk-pc-1",
                "office_id": DEMO_OFFICE_ID,
                "office_clock_utc": "2026-11-25T15:56:45Z",
            }),
        ),
    )
    .await;
    assert_eq!(blocked_hb.status, StatusCode::CREATED);
    let blocked_body = blocked_hb.json();
    assert_eq!(blocked_body["skew_ms"], json!(-195_000));
    assert_eq!(blocked_body["exceeds_limit"], json!(true));
    assert_eq!(blocked_body["offline_writes_blocked"], json!(true));
    assert_eq!(
        blocked_body["tray_warning"],
        json!(
            "Offline writes are blocked on desk-pc-1: this computer's clock is 3 minutes 15 seconds behind the hosted server, exceeding the 2-minute limit. Sync this computer's clock before working offline."
        )
    );

    let status_after = send(
        &app,
        get(
            &format!("/api/offline/clock-status?office_id={DEMO_OFFICE_ID}&office_pc_id=desk-pc-1"),
            Some(&owner_cookie),
        ),
    )
    .await;
    assert_eq!(status_after.status, StatusCode::OK);
    assert_eq!(
        status_after.json(),
        json!({
            "office_id": DEMO_OFFICE_ID,
            "office_pc_id": "desk-pc-1",
            "skew_ms": -195_000,
            "limit_ms": 120_000,
            "offline_writes_blocked": true,
            "tray_warning": "Offline writes are blocked on desk-pc-1: this computer's clock is 3 minutes 15 seconds behind the hosted server, exceeding the 2-minute limit. Sync this computer's clock before working offline.",
            "last_heartbeat_at": "2026-11-25T16:00:00.000Z",
            "office_clock_utc": "2026-11-25T15:56:45.000Z",
            "server_clock_utc": "2026-11-25T16:00:00.000Z",
        })
    );

    let unknown_field = send(
        &app,
        post_json(
            "/api/offline/heartbeat",
            Some(&owner_cookie),
            json!({
                "idempotency_key": "hb-stray",
                "office_pc_id": "desk-pc-1",
                "office_id": DEMO_OFFICE_ID,
                "office_clock_utc": "2026-11-25T16:00:00Z",
                "unexpected": true,
            }),
        ),
    )
    .await;
    assert_eq!(unknown_field.status, StatusCode::BAD_REQUEST);
    assert_eq!(unknown_field.json(), json!({ "error": "malformed_body" }));

    let unknown_query = send(
        &app,
        get(
            &format!("/api/offline/clock-status?office_id={DEMO_OFFICE_ID}&office_pc_id=desk-pc-1&extra=1"),
            Some(&owner_cookie),
        ),
    )
    .await;
    assert_eq!(unknown_query.status, StatusCode::BAD_REQUEST);
    assert_eq!(unknown_query.json(), json!({ "error": "malformed_body" }));

    let bad_clock = send(
        &app,
        post_json(
            "/api/offline/heartbeat",
            Some(&owner_cookie),
            json!({
                "idempotency_key": "hb-non-utc",
                "office_pc_id": "desk-pc-1",
                "office_id": DEMO_OFFICE_ID,
                "office_clock_utc": "2026-11-25T10:00:00-06:00",
            }),
        ),
    )
    .await;
    assert_eq!(bad_clock.status, StatusCode::BAD_REQUEST);
    assert_eq!(bad_clock.json(), json!({ "error": "invalid_date" }));

    let unknown_office = send(
        &app,
        post_json(
            "/api/offline/heartbeat",
            Some(&owner_cookie),
            json!({
                "idempotency_key": "hb-unknown-office",
                "office_pc_id": "desk-pc-1",
                "office_id": UNKNOWN_OFFICE,
                "office_clock_utc": "2026-11-25T16:00:00Z",
            }),
        ),
    )
    .await;
    assert_eq!(unknown_office.status, StatusCode::NOT_FOUND);
    assert_eq!(unknown_office.json(), json!({ "error": "unknown_office" }));

    let blank_pc = send(
        &app,
        post_json(
            "/api/offline/heartbeat",
            Some(&owner_cookie),
            json!({
                "idempotency_key": "hb-blank-pc",
                "office_pc_id": "   ",
                "office_id": DEMO_OFFICE_ID,
                "office_clock_utc": "2026-11-25T16:00:00Z",
            }),
        ),
    )
    .await;
    assert_eq!(blank_pc.status, StatusCode::CONFLICT);
    assert_eq!(blank_pc.json()["error"], json!("office_pc_id_blank"));
}

#[tokio::test]
async fn offline_writes_above_limit_return_409_and_within_limit_appear_in_replay_endpoint() {
    let (app, store, owner_cookie) = demo_with_fixed_clock("2026-11-25T16:00:00Z").await;
    let fd_cookie = sign_in(&app, DEMO_STOCK_FRONT_DESK_USER_ID).await;

    let online_reply = send(
        &app,
        post_json(
            "/api/people",
            Some(&fd_cookie),
            json!({
                "idempotency_key": "person-online-1",
                "first_name": "Online",
                "last_name": "Patient",
            }),
        ),
    )
    .await;
    assert_eq!(online_reply.status, StatusCode::OK);

    store
        .call(|db| {
            db.set_offline_mode(Some(OfflineMode {
                office_pc_id: "front-desk-pc-2".to_string(),
                skew_ms: 185_000,
                limit_ms: OFFLINE_SKEW_LIMIT_MS,
            }));
        })
        .await
        .unwrap();

    let blocked_ahead = send(
        &app,
        post_json(
            "/api/people",
            Some(&fd_cookie),
            json!({
                "idempotency_key": "person-blocked-ahead",
                "first_name": "Blocked",
                "last_name": "Ahead",
            }),
        ),
    )
    .await;
    assert_eq!(blocked_ahead.status, StatusCode::CONFLICT);
    assert_eq!(
        blocked_ahead.json(),
        json!({
            "error": "offline_clock_skew_exceeded",
            "message": "Offline writes are refused on front-desk-pc-2: this computer's clock is 3 minutes 5 seconds ahead of the hosted server, exceeding the 2-minute limit. Sync this computer's clock before writing offline.",
            "office_pc_id": "front-desk-pc-2",
            "skew_ms": 185_000,
            "limit_ms": 120_000,
        })
    );

    store
        .call(|db| {
            db.set_offline_mode(Some(OfflineMode {
                office_pc_id: "front-desk-pc-2".to_string(),
                skew_ms: -180_000,
                limit_ms: OFFLINE_SKEW_LIMIT_MS,
            }));
        })
        .await
        .unwrap();

    let blocked_behind = send(
        &app,
        post_json(
            "/api/people",
            Some(&fd_cookie),
            json!({
                "idempotency_key": "person-blocked-behind",
                "first_name": "Blocked",
                "last_name": "Behind",
            }),
        ),
    )
    .await;
    assert_eq!(blocked_behind.status, StatusCode::CONFLICT);
    assert_eq!(
        blocked_behind.json(),
        json!({
            "error": "offline_clock_skew_exceeded",
            "message": "Offline writes are refused on front-desk-pc-2: this computer's clock is 3 minutes behind the hosted server, exceeding the 2-minute limit. Sync this computer's clock before writing offline.",
            "office_pc_id": "front-desk-pc-2",
            "skew_ms": -180_000,
            "limit_ms": 120_000,
        })
    );

    store
        .set_clock(Clock::Fixed(
            DateTime::parse_from_rfc3339("2026-11-25T16:05:30Z").unwrap(),
        ))
        .await
        .unwrap();
    store
        .call(|db| {
            db.set_offline_mode(Some(OfflineMode {
                office_pc_id: "front-desk-pc-2".to_string(),
                skew_ms: 30_000,
                limit_ms: OFFLINE_SKEW_LIMIT_MS,
            }));
        })
        .await
        .unwrap();

    let accepted_offline = send(
        &app,
        post_json(
            "/api/people",
            Some(&fd_cookie),
            json!({
                "idempotency_key": "person-offline-ok",
                "first_name": "Offline",
                "last_name": "Accepted",
            }),
        ),
    )
    .await;
    assert_eq!(accepted_offline.status, StatusCode::OK);

    store.call(|db| db.set_offline_mode(None)).await.unwrap();

    let replay_default = send(&app, get("/api/offline/commands", Some(&owner_cookie))).await;
    assert_eq!(replay_default.status, StatusCode::OK);
    let rows = replay_default.json();
    let list = rows.as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["operation"], json!("create_person"));
    assert_eq!(
        list[0]["raw_received_at"],
        json!("2026-11-25T16:05:30.000Z")
    );
    assert_eq!(list[0]["skew_ms"], json!(30_000));
    assert_eq!(
        list[0]["corrected_received_at"],
        json!("2026-11-25T16:05:00.000Z")
    );
    assert_eq!(list[0]["flagged"], json!(true));

    let replay_higher_threshold = send(
        &app,
        get(
            "/api/offline/commands?flag_threshold_ms=60000",
            Some(&owner_cookie),
        ),
    )
    .await;
    assert_eq!(replay_higher_threshold.status, StatusCode::OK);
    assert_eq!(replay_higher_threshold.json()[0]["flagged"], json!(false));

    let replay_bad_threshold = send(
        &app,
        get(
            "/api/offline/commands?flag_threshold_ms=-1",
            Some(&owner_cookie),
        ),
    )
    .await;
    assert_eq!(replay_bad_threshold.status, StatusCode::BAD_REQUEST);
    assert_eq!(replay_bad_threshold.json()["error"], json!("invalid_query"));

    let replay_unknown_query = send(
        &app,
        get("/api/offline/commands?bogus=1", Some(&owner_cookie)),
    )
    .await;
    assert_eq!(replay_unknown_query.status, StatusCode::BAD_REQUEST);
    assert_eq!(
        replay_unknown_query.json(),
        json!({ "error": "malformed_body" })
    );
}

#[tokio::test]
async fn offline_clock_routes_require_security_admin_without_existence_leaks() {
    let (app, store, _owner_cookie) = demo_with_fixed_clock("2026-11-25T16:00:00Z").await;

    let unauth_hb = send(
        &app,
        post_json(
            "/api/offline/heartbeat",
            None,
            json!({
                "idempotency_key": "unauth",
                "office_pc_id": "pc-1",
                "office_id": DEMO_OFFICE_ID,
                "office_clock_utc": "2026-11-25T16:00:00Z",
            }),
        ),
    )
    .await;
    assert_eq!(unauth_hb.status, StatusCode::UNAUTHORIZED);

    let unauth_status = send(
        &app,
        get(
            &format!("/api/offline/clock-status?office_id={DEMO_OFFICE_ID}&office_pc_id=pc-1"),
            None,
        ),
    )
    .await;
    assert_eq!(unauth_status.status, StatusCode::UNAUTHORIZED);

    let unauth_commands = send(&app, get("/api/offline/commands", None)).await;
    assert_eq!(unauth_commands.status, StatusCode::UNAUTHORIZED);

    for user_id in [DEMO_MANAGER_USER_ID, DEMO_STOCK_FRONT_DESK_USER_ID] {
        let cookie = sign_in(&app, user_id).await;
        for office_id in [DEMO_OFFICE_ID, UNKNOWN_OFFICE, MALFORMED_OFFICE] {
            let before = store
                .call(|db| {
                    db.conn()
                        .query_row("SELECT COUNT(*) FROM audit_event", [], |row| {
                            row.get::<_, i64>(0)
                        })
                        .unwrap()
                })
                .await
                .unwrap();

            let hb = send(
                &app,
                post_json(
                    "/api/offline/heartbeat",
                    Some(&cookie),
                    json!({
                        "idempotency_key": format!("deny-{user_id}-{office_id}"),
                        "office_pc_id": "pc-1",
                        "office_id": office_id,
                        "office_clock_utc": "2026-11-25T16:00:00Z",
                    }),
                ),
            )
            .await;
            assert_eq!(hb.status, StatusCode::FORBIDDEN);
            assert_eq!(hb.json(), json!({ "error": "forbidden" }));

            let status = send(
                &app,
                get(
                    &format!("/api/offline/clock-status?office_id={office_id}&office_pc_id=pc-1"),
                    Some(&cookie),
                ),
            )
            .await;
            assert_eq!(status.status, StatusCode::FORBIDDEN);
            assert_eq!(status.json(), json!({ "error": "forbidden" }));

            let after = store
                .call(|db| {
                    db.conn()
                        .query_row("SELECT COUNT(*) FROM audit_event", [], |row| {
                            row.get::<_, i64>(0)
                        })
                        .unwrap()
                })
                .await
                .unwrap();
            assert_eq!(after, before + 2);
        }

        let cmds = send(&app, get("/api/offline/commands", Some(&cookie))).await;
        assert_eq!(cmds.status, StatusCode::FORBIDDEN);
        assert_eq!(cmds.json(), json!({ "error": "forbidden" }));
    }
}

#[tokio::test]
async fn password_reset_under_exceeded_offline_skew_returns_409_offline_clock_skew_exceeded() {
    let (app, store, owner_cookie) = demo_with_fixed_clock("2026-11-25T16:00:00Z").await;
    let target_login = store
        .call(|db| {
            let login = prakari::users::login_for_user_id(db, DEMO_STOCK_FRONT_DESK_USER_ID)
                .unwrap()
                .unwrap_or_else(|| {
                    db.conn()
                        .execute(
                            "UPDATE user SET login = 'offline-skew-target' WHERE id = ?1",
                            [DEMO_STOCK_FRONT_DESK_USER_ID],
                        )
                        .unwrap();
                    "offline-skew-target".to_string()
                });
            db.set_offline_mode(Some(OfflineMode {
                office_pc_id: "front-desk-pc-3".to_string(),
                skew_ms: 150_000,
                limit_ms: OFFLINE_SKEW_LIMIT_MS,
            }));
            login
        })
        .await
        .unwrap();

    let reply = send(
        &app,
        post_json(
            "/api/users/password",
            Some(&owner_cookie),
            json!({
                "login": target_login,
                "password": "correct-horse-battery-staple",
            }),
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(
        reply.json(),
        json!({
            "error": "offline_clock_skew_exceeded",
            "message": "Offline writes are refused on front-desk-pc-3: this computer's clock is 2 minutes 30 seconds ahead of the hosted server, exceeding the 2-minute limit. Sync this computer's clock before writing offline.",
            "office_pc_id": "front-desk-pc-3",
            "skew_ms": 150_000,
            "limit_ms": 120_000,
        })
    );
}
