use api::app::{AppState, Mode, router};
use api::session::{self, Sessions};
use api::startup;
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use prakari::access::{self, NewOverride, RoleAssignment};
use prakari::commands::CommandRequest;
use prakari::dates::SqlInstant;
use prakari::db::SYSTEM_USER_ID;
use prakari::demo::{DEMO_MANAGER_USER_ID, DEMO_STOCK_FRONT_DESK_USER_ID, DEMO_USER_ID};
use prakari::permissions::{OverrideEffect, Permission};
use serde_json::{Value, json};
use tower::ServiceExt;

const OWNER: &str = "01JD0000000000000000000013";
const BILLING: &str = "01JD0000000000000000000014";
const UNKNOWN: &str = "01JD00000000000000000099ZZ";
const SELF_DEACTIVATION: &str = "You cannot deactivate yourself.";
const LAST_SECURITY_ADMIN: &str =
    "This is the only user who can administer security, so they cannot be deactivated.";
const ALREADY_DEACTIVATED: &str = "That user is already deactivated.";
const NOT_DEACTIVATED: &str = "That user is not deactivated.";
const NOT_THE_DEACTIVATOR: &str =
    "Only the person who deactivated them can undo it. Reactivate instead.";
const DEACTIVATION_NOT_TODAY: &str =
    "A deactivation can be undone only on the day it was made. Reactivate instead.";
const UNACKNOWLEDGED_CONFLICTS: &str =
    "They would come back holding roles that conflict. Acknowledge the conflict first.";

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

async fn demo() -> (Router, Sessions) {
    let sessions = Sessions::default();
    let store = startup::every_day_demo_store().unwrap();
    let app = router(
        AppState::with_sessions(store, Mode::Demo, sessions.clone()),
        None,
    );
    (app, sessions)
}

async fn cookie_for(app: &Router, user_id: &str) -> String {
    let sent = send(app, sign_in(user_id)).await;
    assert_eq!(sent.status, StatusCode::OK);
    sent.cookie.unwrap().split(';').next().unwrap().to_string()
}

fn sign_in(user_id: &str) -> Request<Body> {
    sign_in_with_agent(user_id, None)
}

fn sign_in_with_agent(user_id: &str, user_agent: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri("/api/session")
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(agent) = user_agent {
        builder = builder.header(header::USER_AGENT, agent);
    }
    builder
        .body(Body::from(format!(r#"{{"user_id":"{user_id}"}}"#)))
        .unwrap()
}

async fn cookie_for_agent(app: &Router, user_id: &str, user_agent: &str) -> String {
    let sent = send(app, sign_in_with_agent(user_id, Some(user_agent))).await;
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

fn action(user_id: &str, verb: &str) -> String {
    format!("/api/users/{user_id}/{verb}")
}

async fn offices(app: &Router, cookie: &str) -> StatusCode {
    send(app, get("/api/offices", cookie)).await.status
}

fn token(cookie: &str) -> &str {
    session::token_in(cookie).unwrap()
}

fn command<'a>(user_id: &'a str, key: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id,
        idempotency_key: key,
        request_hash: key,
    }
}

#[tokio::test]
async fn deactivating_over_http_ends_the_users_sessions_and_their_cookie_is_refused() {
    let (app, sessions) = demo().await;
    let manager = cookie_for(&app, DEMO_MANAGER_USER_ID).await;
    let first = cookie_for(&app, DEMO_USER_ID).await;
    let second = cookie_for(&app, DEMO_USER_ID).await;
    assert_eq!(offices(&app, &first).await, StatusCode::OK);
    assert_eq!(
        sessions.user_for(token(&first)).as_deref(),
        Some(DEMO_USER_ID)
    );
    assert_eq!(
        sessions.user_for(token(&second)).as_deref(),
        Some(DEMO_USER_ID)
    );
    let reply = send(
        &app,
        post_json(
            &action(DEMO_USER_ID, "deactivate"),
            &manager,
            json!({ "idempotency_key": "end-front-desk" }),
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<Value>(&reply.body).unwrap(),
        json!({
            "id": DEMO_USER_ID,
            "name": "Front Desk",
            "login": "frontdesk",
            "state": "deactivated",
            "allowed_actions": ["undo", "reactivate"]
        })
    );
    assert_eq!(sessions.user_for(token(&first)), None);
    assert_eq!(sessions.user_for(token(&second)), None);
    assert_eq!(
        sessions.user_for(token(&manager)).as_deref(),
        Some(DEMO_MANAGER_USER_ID)
    );
    assert_eq!(offices(&app, &first).await, StatusCode::UNAUTHORIZED);
    assert_eq!(offices(&app, &second).await, StatusCode::UNAUTHORIZED);
    assert_eq!(offices(&app, &manager).await, StatusCode::OK);
}

#[tokio::test]
async fn a_refused_deactivation_leaves_the_targets_session_open() {
    let (app, sessions) = demo().await;
    let manager = cookie_for(&app, DEMO_MANAGER_USER_ID).await;
    let reply = send(
        &app,
        post_json(
            &action(DEMO_MANAGER_USER_ID, "deactivate"),
            &manager,
            json!({ "idempotency_key": "self" }),
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(
        serde_json::from_slice::<Value>(&reply.body).unwrap(),
        json!({ "error": "self_deactivation", "message": SELF_DEACTIVATION })
    );
    assert_eq!(
        sessions.user_for(token(&manager)).as_deref(),
        Some(DEMO_MANAGER_USER_ID)
    );
    assert_eq!(offices(&app, &manager).await, StatusCode::OK);
}

#[tokio::test]
async fn each_deactivation_refusal_answers_with_its_code_and_sentence() {
    let (app, store) = app_with_store().await;
    let manager = cookie_for(&app, DEMO_MANAGER_USER_ID).await;
    let owner = cookie_for(&app, OWNER).await;
    let desk = cookie_for(&app, DEMO_USER_ID).await;
    expect(
        &app,
        get("/api/users", &desk),
        StatusCode::FORBIDDEN,
        json!({ "error": "forbidden" }),
    )
    .await;
    expect(
        &app,
        post_by(&desk, UNKNOWN, "deactivate", "desk-unknown"),
        StatusCode::FORBIDDEN,
        json!({ "error": "forbidden" }),
    )
    .await;
    expect(
        &app,
        post_by(&manager, DEMO_MANAGER_USER_ID, "deactivate", "self"),
        StatusCode::CONFLICT,
        json!({ "error": "self_deactivation", "message": SELF_DEACTIVATION }),
    )
    .await;
    expect(
        &app,
        post_by(&manager, DEMO_USER_ID, "deactivate", "again-after"),
        StatusCode::OK,
        json!({
            "id": DEMO_USER_ID,
            "name": "Front Desk",
            "login": "frontdesk",
            "state": "deactivated",
            "allowed_actions": ["undo", "reactivate"]
        }),
    )
    .await;
    expect(
        &app,
        post_by(&manager, DEMO_USER_ID, "deactivate", "again"),
        StatusCode::CONFLICT,
        json!({ "error": "already_deactivated", "message": ALREADY_DEACTIVATED }),
    )
    .await;
    expect(
        &app,
        post_by(&owner, DEMO_USER_ID, "undo-deactivation", "owner-undo"),
        StatusCode::CONFLICT,
        json!({ "error": "not_the_deactivator", "message": NOT_THE_DEACTIVATOR }),
    )
    .await;
    expect(
        &app,
        post_by(&manager, UNKNOWN, "deactivate", "missing-user"),
        StatusCode::NOT_FOUND,
        json!({ "error": "not_found" }),
    )
    .await;
    expect(
        &app,
        post_by(&manager, SYSTEM_USER_ID, "deactivate", "system-user"),
        StatusCode::NOT_FOUND,
        json!({ "error": "not_found" }),
    )
    .await;
    expect(
        &app,
        post_by(&owner, OWNER, "deactivate", "sole-admin"),
        StatusCode::CONFLICT,
        json!({ "error": "last_security_admin", "message": LAST_SECURITY_ADMIN }),
    )
    .await;
    expect(
        &app,
        post_by(&manager, BILLING, "undo-deactivation", "billing-undo"),
        StatusCode::CONFLICT,
        json!({ "error": "not_deactivated", "message": NOT_DEACTIVATED }),
    )
    .await;
    expect(
        &app,
        post_by(&manager, BILLING, "reactivate", "billing-reactivate"),
        StatusCode::CONFLICT,
        json!({ "error": "not_deactivated", "message": NOT_DEACTIVATED }),
    )
    .await;
    expect(
        &app,
        post_by(&manager, BILLING, "deactivate", "billing-leave"),
        StatusCode::OK,
        json!({
            "id": BILLING,
            "name": "Billing",
            "login": null,
            "state": "deactivated",
            "allowed_actions": ["undo", "reactivate"]
        }),
    )
    .await;
    backdate(&store, BILLING).await;
    expect(
        &app,
        post_by(&manager, BILLING, "undo-deactivation", "billing-next-day"),
        StatusCode::CONFLICT,
        json!({ "error": "deactivation_not_today", "message": DEACTIVATION_NOT_TODAY }),
    )
    .await;
    prepare_conflict(&store, DEMO_STOCK_FRONT_DESK_USER_ID).await;
    expect(
        &app,
        post_by(
            &manager,
            DEMO_STOCK_FRONT_DESK_USER_ID,
            "reactivate",
            "stock-return",
        ),
        StatusCode::CONFLICT,
        json!({ "error": "unacknowledged_conflicts", "message": UNACKNOWLEDGED_CONFLICTS }),
    )
    .await;
}

#[tokio::test]
async fn a_caller_without_users_manage_gets_403_for_a_known_and_an_unknown_user() {
    let (app, _sessions) = demo().await;
    let desk = cookie_for(&app, DEMO_USER_ID).await;
    let list = send(&app, get("/api/users", &desk)).await;
    assert_eq!(list.status, StatusCode::FORBIDDEN);
    assert_eq!(
        serde_json::from_slice::<Value>(&list.body).unwrap(),
        json!({ "error": "forbidden" })
    );
    for verb in ["deactivate", "undo-deactivation", "reactivate"] {
        let known = send(
            &app,
            post_json(
                &action(DEMO_STOCK_FRONT_DESK_USER_ID, verb),
                &desk,
                json!({ "idempotency_key": format!("known-{verb}") }),
            ),
        )
        .await;
        let unknown = send(
            &app,
            post_json(
                &action(UNKNOWN, verb),
                &desk,
                json!({ "idempotency_key": format!("unknown-{verb}") }),
            ),
        )
        .await;
        assert_eq!(known.status, StatusCode::FORBIDDEN, "{verb}");
        assert_eq!(unknown.status, StatusCode::FORBIDDEN, "{verb}");
        assert_eq!(known.body, unknown.body, "{verb}");
        assert_eq!(
            serde_json::from_slice::<Value>(&known.body).unwrap(),
            json!({ "error": "forbidden" })
        );
    }
}

async fn app_with_store() -> (Router, Store) {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    (app, store)
}

fn post_by(cookie: &str, user_id: &str, verb: &str, key: &str) -> Request<Body> {
    post_json(
        &action(user_id, verb),
        cookie,
        json!({ "idempotency_key": key }),
    )
}

async fn expect(app: &Router, request: Request<Body>, status: StatusCode, body: Value) {
    let reply = send(app, request).await;
    assert_eq!(
        reply.status,
        status,
        "{}",
        String::from_utf8_lossy(&reply.body)
    );
    assert_eq!(serde_json::from_slice::<Value>(&reply.body).unwrap(), body);
}

async fn backdate(store: &Store, user_id: &str) {
    let user_id = user_id.to_string();
    store
        .call(move |db| {
            let past = db.now_utc() - chrono::Duration::days(2);
            db.conn()
                .execute(
                    "UPDATE user_deactivation SET deactivated_at = ?1 WHERE user_id = ?2",
                    (SqlInstant(past), user_id),
                )
                .unwrap();
        })
        .await
        .unwrap();
}

async fn prepare_conflict(store: &Store, user_id: &str) {
    let user_id = user_id.to_string();
    store
        .call(move |db| {
            access::add_override(
                db,
                &command(OWNER, "deny-receive"),
                &NewOverride {
                    user_id: &user_id,
                    permission: Permission::MoneyReceive,
                    effect: OverrideEffect::Deny,
                    reason: "covering the owner this month",
                    permanent_reason: None,
                },
            )
            .unwrap();
            let role_id: String = db
                .conn()
                .query_row(
                    "SELECT id FROM role WHERE template_key = 'om'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            access::assign_role(
                db,
                &command(DEMO_MANAGER_USER_ID, "assign-om"),
                &RoleAssignment {
                    user_id: &user_id,
                    role_id: &role_id,
                    office_id: None,
                },
            )
            .unwrap();
            access::deactivate_user(db, &command(DEMO_MANAGER_USER_ID, "stock-leave"), &user_id)
                .unwrap();
            let past = db.now_utc() - chrono::Duration::days(1);
            db.conn()
                .execute(
                    "UPDATE user_override SET expires_at = ?1 WHERE user_id = ?2 AND effect = 'deny'",
                    (SqlInstant(past), user_id),
                )
                .unwrap();
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn manager_lists_active_sessions_ends_another_users_session_and_cannot_end_own_or_owners_session()
 {
    let (app, store) = app_with_store().await;
    let owner = cookie_for_agent(
        &app,
        OWNER,
        "Mozilla/5.0 (Macintosh; Intel Mac OS X 14.0; rv:131.0) Gecko/20100101 Firefox/131.0",
    )
    .await;
    let manager = cookie_for_agent(
        &app,
        DEMO_MANAGER_USER_ID,
        "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 Chrome/130.0.0.0 Safari/537.36",
    )
    .await;
    let desk = cookie_for_agent(
        &app,
        DEMO_USER_ID,
        "Mozilla/5.0 (Macintosh; Intel Mac OS X 14_5) AppleWebKit/605.1.15 Version/17.5 Safari/605.1.15",
    )
    .await;

    let denied = send(&app, get("/api/sessions", &desk)).await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    assert_eq!(
        serde_json::from_slice::<Value>(&denied.body).unwrap(),
        json!({ "error": "forbidden" })
    );

    let listed = send(&app, get("/api/sessions", &manager)).await;
    assert_eq!(listed.status, StatusCode::OK);
    let rows: Vec<Value> = serde_json::from_slice(&listed.body).unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["user_id"], DEMO_USER_ID);
    assert_eq!(rows[0]["user_name"], "Front Desk");
    assert_eq!(rows[0]["device"], "Safari");
    assert_eq!(rows[0]["address"], "127.0.0.1");
    assert_eq!(rows[0]["outside_office"], false);
    assert_eq!(rows[0]["second_factor"], false);
    assert_eq!(rows[0]["is_current"], false);
    assert_eq!(rows[0]["allowed_actions"], json!(["end"]));

    assert_eq!(rows[1]["user_id"], DEMO_MANAGER_USER_ID);
    assert_eq!(rows[1]["device"], "Chrome");
    assert_eq!(rows[1]["is_current"], true);
    assert_eq!(rows[1]["allowed_actions"], json!([]));

    assert_eq!(rows[2]["user_id"], OWNER);
    assert_eq!(rows[2]["device"], "Firefox");
    assert_eq!(rows[2]["is_current"], false);
    assert_eq!(rows[2]["allowed_actions"], json!([]));

    let desk_session_id = rows[0]["id"].as_str().unwrap().to_string();
    let manager_session_id = rows[1]["id"].as_str().unwrap().to_string();
    let owner_session_id = rows[2]["id"].as_str().unwrap().to_string();

    let own = send(
        &app,
        post_json(
            &format!("/api/sessions/{manager_session_id}/end"),
            &manager,
            json!({ "idempotency_key": "end-own" }),
        ),
    )
    .await;
    assert_eq!(own.status, StatusCode::CONFLICT);
    assert_eq!(
        serde_json::from_slice::<Value>(&own.body).unwrap(),
        json!({
            "error": "own_session",
            "message": "You cannot end your current session. Sign out instead."
        })
    );
    assert_eq!(offices(&app, &manager).await, StatusCode::OK);

    let forbidden_owner = send(
        &app,
        post_json(
            &format!("/api/sessions/{owner_session_id}/end"),
            &manager,
            json!({ "idempotency_key": "end-owner" }),
        ),
    )
    .await;
    assert_eq!(forbidden_owner.status, StatusCode::FORBIDDEN);
    assert_eq!(offices(&app, &owner).await, StatusCode::OK);

    let unknown = send(
        &app,
        post_json(
            &format!("/api/sessions/{UNKNOWN}/end"),
            &manager,
            json!({ "idempotency_key": "end-unknown" }),
        ),
    )
    .await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);

    let revoked = send(
        &app,
        post_json(
            &format!("/api/sessions/{desk_session_id}/end"),
            &manager,
            json!({ "idempotency_key": "end-desk" }),
        ),
    )
    .await;
    assert_eq!(revoked.status, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<Value>(&revoked.body).unwrap(),
        json!({ "id": desk_session_id })
    );
    assert_eq!(offices(&app, &desk).await, StatusCode::UNAUTHORIZED);
    assert_eq!(offices(&app, &manager).await, StatusCode::OK);

    let replayed = send(
        &app,
        post_json(
            &format!("/api/sessions/{desk_session_id}/end"),
            &manager,
            json!({ "idempotency_key": "end-desk" }),
        ),
    )
    .await;
    assert_eq!(replayed.status, StatusCode::OK);

    let already = send(
        &app,
        post_json(
            &format!("/api/sessions/{desk_session_id}/end"),
            &manager,
            json!({ "idempotency_key": "end-desk-again" }),
        ),
    )
    .await;
    assert_eq!(already.status, StatusCode::CONFLICT);
    assert_eq!(
        serde_json::from_slice::<Value>(&already.body).unwrap(),
        json!({
            "error": "session_already_ended",
            "message": "That session has already ended."
        })
    );

    let stored_end: (Option<String>, Option<String>, Option<String>) = store
        .call(move |db| {
            db.conn()
                .query_row(
                    "SELECT ended_at, ended_by, end_reason FROM user_session WHERE id = ?1",
                    [desk_session_id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .unwrap()
        })
        .await
        .unwrap();
    assert!(stored_end.0.is_some());
    assert_eq!(stored_end.1.as_deref(), Some(DEMO_MANAGER_USER_ID));
    assert_eq!(stored_end.2.as_deref(), Some("revoked"));

    let audit_count: i64 = store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT COUNT(*) FROM audit_event \
                     WHERE action = 'end_session' AND target_table = 'user_session' \
                       AND outcome = 'success'",
                    [],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(audit_count, 1);

    let owner_list = send(&app, get("/api/sessions", &owner)).await;
    assert_eq!(owner_list.status, StatusCode::OK);
    let remaining: Vec<Value> = serde_json::from_slice(&owner_list.body).unwrap();
    assert_eq!(remaining.len(), 2);
    assert_eq!(remaining[0]["id"], manager_session_id);
    assert_eq!(remaining[0]["allowed_actions"], json!(["end"]));
    assert_eq!(remaining[1]["id"], owner_session_id);
    assert_eq!(remaining[1]["is_current"], true);
    assert_eq!(remaining[1]["allowed_actions"], json!([]));

    let owner_ends_manager = send(
        &app,
        post_json(
            &format!("/api/sessions/{manager_session_id}/end"),
            &owner,
            json!({ "idempotency_key": "owner-end-manager" }),
        ),
    )
    .await;
    assert_eq!(owner_ends_manager.status, StatusCode::OK);
    assert_eq!(offices(&app, &manager).await, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn deactivating_a_user_records_deactivated_end_reason_on_open_user_sessions() {
    let (app, store) = app_with_store().await;
    let manager = cookie_for(&app, DEMO_MANAGER_USER_ID).await;
    let desk = cookie_for(&app, DEMO_STOCK_FRONT_DESK_USER_ID).await;
    assert_eq!(offices(&app, &desk).await, StatusCode::OK);

    let reply = send(
        &app,
        post_json(
            &action(DEMO_STOCK_FRONT_DESK_USER_ID, "deactivate"),
            &manager,
            json!({ "idempotency_key": "deactivate-records-session-end" }),
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(offices(&app, &desk).await, StatusCode::UNAUTHORIZED);

    let reason: Option<String> = store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT end_reason FROM user_session WHERE user_id = ?1",
                    [DEMO_STOCK_FRONT_DESK_USER_ID],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(reason.as_deref(), Some("deactivated"));
}

#[tokio::test]
async fn clearing_a_users_second_factor_is_offered_and_enforced_by_the_protected_access_rule() {
    let (app, store) = app_with_store().await;
    let manager = cookie_for(&app, DEMO_MANAGER_USER_ID).await;
    let owner = cookie_for(&app, OWNER).await;
    let desk = cookie_for(&app, DEMO_STOCK_FRONT_DESK_USER_ID).await;

    for (cookie, key) in [(&desk, "enroll-desk"), (&owner, "enroll-owner")] {
        let started = send(
            &app,
            Request::builder()
                .method(Method::POST)
                .uri("/api/me/second-factor/start")
                .header(header::COOKIE, cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(started.status, StatusCode::OK);
        let secret = serde_json::from_slice::<Value>(&started.body).unwrap()["secret"]
            .as_str()
            .unwrap()
            .to_string();
        let step = store
            .call(|db| db.now_utc().and_utc().timestamp() / 30)
            .await
            .unwrap();
        let code = prakari::second_factor::totp_code(&secret, step).unwrap();
        let enrolled = send(
            &app,
            post_json(
                "/api/me/second-factor",
                cookie,
                json!({ "idempotency_key": key, "code": code }),
            ),
        )
        .await;
        assert_eq!(enrolled.status, StatusCode::OK);
    }

    let manager_users: Vec<Value> =
        serde_json::from_slice(&send(&app, get("/api/users", &manager)).await.body).unwrap();
    let desk_row = manager_users
        .iter()
        .find(|row| row["id"] == DEMO_STOCK_FRONT_DESK_USER_ID)
        .unwrap();
    let owner_row = manager_users.iter().find(|row| row["id"] == OWNER).unwrap();
    assert!(
        desk_row["allowed_actions"]
            .as_array()
            .unwrap()
            .contains(&json!("clear_second_factor"))
    );
    assert!(
        !owner_row["allowed_actions"]
            .as_array()
            .unwrap()
            .contains(&json!("clear_second_factor"))
    );

    let manager_clears_owner = send(
        &app,
        post_json(
            &action(OWNER, "clear-second-factor"),
            &manager,
            json!({ "idempotency_key": "mgr-clear-owner" }),
        ),
    )
    .await;
    assert_eq!(manager_clears_owner.status, StatusCode::FORBIDDEN);

    let manager_clears_desk = send(
        &app,
        post_json(
            &action(DEMO_STOCK_FRONT_DESK_USER_ID, "clear-second-factor"),
            &manager,
            json!({ "idempotency_key": "mgr-clear-desk" }),
        ),
    )
    .await;
    assert_eq!(manager_clears_desk.status, StatusCode::OK);
    let updated_desk: Value = serde_json::from_slice(&manager_clears_desk.body).unwrap();
    assert!(
        !updated_desk["allowed_actions"]
            .as_array()
            .unwrap()
            .contains(&json!("clear_second_factor"))
    );

    let clear_again = send(
        &app,
        post_json(
            &action(DEMO_STOCK_FRONT_DESK_USER_ID, "clear-second-factor"),
            &manager,
            json!({ "idempotency_key": "mgr-clear-desk-again" }),
        ),
    )
    .await;
    assert_eq!(clear_again.status, StatusCode::CONFLICT);
    assert_eq!(
        serde_json::from_slice::<Value>(&clear_again.body).unwrap(),
        json!({
            "error": "second_factor_not_enrolled",
            "message": "That user does not have a second factor set up."
        })
    );

    let owner_clears_owner = send(
        &app,
        post_json(
            &action(OWNER, "clear-second-factor"),
            &owner,
            json!({ "idempotency_key": "own-clear-owner" }),
        ),
    )
    .await;
    assert_eq!(owner_clears_owner.status, StatusCode::OK);
}
