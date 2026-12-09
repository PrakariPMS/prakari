use std::io::{ErrorKind, Write};
use std::path::Path;

use crate::common::TempPath;
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use api::admin;
use api::app::{AppState, Mode, router};
use api::payload::{
    CredentialsRequest, EnrollSecondFactorRequest, PasswordChangeRequest, PasswordResetRequest,
    SecondFactorVerifyRequest, SessionRequest, UnlockRequest,
};
use api::session::{CHALLENGE_TIMEOUT, IDLE_TIMEOUT, Sessions};
use api::startup;
use api::store::Store;
use api::test_peer::PeerOverride;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use chrono::DateTime;
use prakari::commands::CommandRequest;
use prakari::credentials::{self, CredentialError, MAX_FAILED_ATTEMPTS};
use prakari::db::{Clock, Db};
use prakari::demo::DEMO_USER_ID;
use prakari::migrations;
use prakari::organization::{self, NewUser};
use prakari::second_factor;
use serde_json::{Value, json};
use tower::ServiceExt;

const PRACTICE: &str = "01JE0000000000000000000001";
const BUILDING: &str = "01JE0000000000000000000002";
const OFFICE: &str = "01JE0000000000000000000003";
const OWNER: &str = "01JE0000000000000000000010";
const LOGIN: &str = "dana";
const PASSWORD: &str = "correct horse battery";
const OTHER_PASSWORD: &str = "a different long phrase";
const WRONG_PASSWORD: &str = "tr0ub4dor-and-3";
const SERVICE_DATE: &str = "2026-11-04";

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

fn post_session(body: Value) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri("/api/session")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn credentials(login: &str, password: &str) -> Request<Body> {
    post_session(json!({ "login": login, "password": password }))
}

fn get(path: &str, cookie: &str) -> Request<Body> {
    Request::builder()
        .method(Method::GET)
        .uri(path)
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap()
}

fn day_book_path() -> String {
    format!("/api/day-book?office_id={OFFICE}&date={SERVICE_DATE}")
}

fn office_file(name: &str) -> TempPath {
    let path = crate::common::unique_temp_dir(name).file(&format!("{name}.sqlite"));
    let db = Db::create_prakari_file(&path, Clock::System).unwrap();
    let conn = db.conn();
    conn.execute(
        "INSERT INTO practice (id, name, timezone) VALUES (?1, 'Synthetic Dental', 'America/Denver')",
        [PRACTICE],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO building (id, street, city, region, postal_code, timezone) \
         VALUES (?1, '1 Main Street', 'Denver', 'CO', '80202', 'America/Denver')",
        [BUILDING],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO office (id, practice_id, building_id, name) VALUES (?1, ?2, ?3, 'Office')",
        [OFFICE, PRACTICE, BUILDING],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO user (id, name, login) VALUES (?1, 'Owner', 'owner')",
        [OWNER],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO user_role (id, user_id, role_id, effective_from) \
         SELECT '01JA' || hex(randomblob(11)), ?1, id, '2020-01-01' FROM role WHERE template_key = 'own'",
        [OWNER],
    )
    .unwrap();
    path
}

fn create_front_desk_user(path: &Path, password: Option<&str>) {
    let db = Db::open_prakari(path, Clock::System).unwrap();
    organization::create_user(
        &db,
        &CommandRequest {
            user_id: OWNER,
            idempotency_key: "create-dana",
            request_hash: "hash",
        },
        &NewUser {
            name: "Dana",
            login: Some(LOGIN),
            template_key: Some("fd"),
            office_id: None,
            password,
        },
    )
    .unwrap();
}

fn database_app(path: &Path) -> (Router, Store) {
    let store = startup::database_store(path, Clock::System, migrations::STEPS, None).unwrap();
    let app = router(AppState::new(store.clone(), Mode::Database), None);
    (app, store)
}

async fn count_audits(store: &Store, action: &'static str, outcome: &'static str) -> i64 {
    store
        .call(move |db| {
            db.conn()
                .query_row(
                    "SELECT COUNT(*) FROM audit_event WHERE action = ?1 AND outcome = ?2",
                    [action, outcome],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap()
}

#[tokio::test]
async fn the_right_login_and_password_open_a_session_that_reads_the_day_book() {
    let path = office_file("sign_in_right");
    create_front_desk_user(&path, Some(PASSWORD));
    let (app, store) = database_app(&path);
    let reply = send(&app, credentials(LOGIN, PASSWORD)).await;
    assert_eq!(reply.status, StatusCode::OK);
    let user_id = reply.json()["user_id"].as_str().unwrap().to_string();
    let book = send(&app, get(&day_book_path(), &reply.session_pair())).await;
    assert_eq!(book.status, StatusCode::OK);
    assert_eq!(book.json()["office_id"], OFFICE);
    let signed_in_as: String = store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT user_id FROM audit_event WHERE action = 'sign_in' AND outcome = 'success'",
                    [],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(signed_in_as, user_id);
}

#[tokio::test]
async fn a_wrong_password_is_unauthorized_with_no_cookie_and_one_failure_audit() {
    let path = office_file("sign_in_wrong");
    create_front_desk_user(&path, Some(PASSWORD));
    let (app, store) = database_app(&path);
    let reply = send(&app, credentials(LOGIN, WRONG_PASSWORD)).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert_eq!(reply.json()["error"], "invalid_credentials");
    assert!(reply.set_cookie.is_none());
    assert_eq!(count_audits(&store, "sign_in", "failed").await, 1);
}

#[tokio::test]
async fn an_unknown_login_gets_exactly_the_reply_a_wrong_password_gets() {
    let path = office_file("sign_in_unknown");
    create_front_desk_user(&path, Some(PASSWORD));
    let (app, _store) = database_app(&path);
    let wrong = send(&app, credentials(LOGIN, WRONG_PASSWORD)).await;
    let unknown = send(&app, credentials("nobody", WRONG_PASSWORD)).await;
    assert_eq!(unknown.status, wrong.status);
    assert_eq!(unknown.body, wrong.body);
    assert!(unknown.set_cookie.is_none());
}

#[tokio::test]
async fn a_user_with_no_credential_cannot_sign_in() {
    let path = office_file("sign_in_no_credential");
    create_front_desk_user(&path, None);
    let (app, _store) = database_app(&path);
    let reply = send(&app, credentials(LOGIN, PASSWORD)).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert_eq!(reply.json()["error"], "invalid_credentials");
}

#[tokio::test]
async fn the_account_locks_after_repeated_failures_and_refuses_the_right_password() {
    let path = office_file("sign_in_locked");
    create_front_desk_user(&path, Some(PASSWORD));
    let (app, _store) = database_app(&path);
    for _ in 0..MAX_FAILED_ATTEMPTS {
        let reply = send(&app, credentials(LOGIN, WRONG_PASSWORD)).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    }
    let reply = send(&app, credentials(LOGIN, PASSWORD)).await;
    assert_eq!(reply.status, StatusCode::LOCKED);
    assert_eq!(reply.json()["error"], "account_locked");
    assert!(reply.set_cookie.is_none());
}

#[tokio::test]
async fn database_mode_refuses_the_demo_user_id_request_and_demo_mode_refuses_credentials() {
    let path = office_file("sign_in_modes");
    create_front_desk_user(&path, Some(PASSWORD));
    let (database, _store) = database_app(&path);
    let by_id = send(&database, post_session(json!({ "user_id": OWNER }))).await;
    assert_eq!(by_id.status, StatusCode::FORBIDDEN);
    assert_eq!(by_id.json()["error"], "sign_in_disabled");
    let demo_store = startup::every_day_demo_store().unwrap();
    let demo = router(AppState::new(demo_store, Mode::Demo), None);
    let by_credentials = send(&demo, credentials(LOGIN, PASSWORD)).await;
    assert_eq!(by_credentials.status, StatusCode::FORBIDDEN);
    assert_eq!(by_credentials.json()["error"], "sign_in_disabled");
}

#[tokio::test]
async fn a_sign_in_body_with_a_stray_field_is_refused_and_opens_no_session() {
    let path = office_file("sign_in_stray");
    create_front_desk_user(&path, Some(PASSWORD));
    let (database, store) = database_app(&path);
    let stray = send(
        &database,
        post_session(json!({ "login": LOGIN, "password": PASSWORD, "user_id": OWNER })),
    )
    .await;
    assert_eq!(stray.status, StatusCode::BAD_REQUEST);
    assert_eq!(stray.json()["error"], "malformed_body");
    assert!(stray.set_cookie.is_none());
    assert_eq!(count_audits(&store, "sign_in", "success").await, 0);
    let demo_store = startup::every_day_demo_store().unwrap();
    let demo = router(AppState::new(demo_store, Mode::Demo), None);
    let demo_stray = send(
        &demo,
        post_session(json!({ "user_id": DEMO_USER_ID, "login": LOGIN })),
    )
    .await;
    assert_eq!(demo_stray.status, StatusCode::BAD_REQUEST);
    assert_eq!(demo_stray.json()["error"], "malformed_body");
    assert!(demo_stray.set_cookie.is_none());
    let valid = send(&demo, post_session(json!({ "user_id": DEMO_USER_ID }))).await;
    assert_eq!(valid.status, StatusCode::OK);
}

#[tokio::test]
async fn a_password_reset_or_change_body_with_a_stray_field_is_refused_and_changes_nothing() {
    let path = office_file("password_stray");
    give_owner_a_password(&path);
    create_front_desk_user(&path, Some(PASSWORD));
    let (app, _store) = database_app(&path);
    let owner = sign_in_cookie(&app, "owner", PASSWORD).await;
    let dana = sign_in_cookie(&app, LOGIN, PASSWORD).await;
    let reset = send(
        &app,
        post_json(
            "/api/users/password",
            &owner,
            json!({ "login": LOGIN, "password": OTHER_PASSWORD, "keep_sessions": true }),
        ),
    )
    .await;
    assert_eq!(reset.status, StatusCode::BAD_REQUEST);
    assert_eq!(reset.json()["error"], "malformed_body");
    let change = send(
        &app,
        post_json(
            "/api/password",
            &dana,
            json!({
                "old_password": PASSWORD,
                "new_password": OTHER_PASSWORD,
                "keep_sessions": true,
            }),
        ),
    )
    .await;
    assert_eq!(change.status, StatusCode::BAD_REQUEST);
    assert_eq!(change.json()["error"], "malformed_body");
    assert_eq!(offices_status(&app, &dana).await, StatusCode::OK);
    assert_eq!(
        send(&app, credentials(LOGIN, PASSWORD)).await.status,
        StatusCode::OK
    );
    assert_eq!(
        send(&app, credentials(LOGIN, OTHER_PASSWORD)).await.status,
        StatusCode::UNAUTHORIZED
    );
}

#[derive(Clone)]
struct Stopwatch {
    start: Instant,
    elapsed: Arc<Mutex<Duration>>,
}

impl Stopwatch {
    fn new() -> Self {
        Stopwatch {
            start: Instant::now(),
            elapsed: Arc::default(),
        }
    }

    fn advance(&self, by: Duration) {
        *self.elapsed.lock().unwrap() += by;
    }

    fn sessions(&self) -> Sessions {
        let watch = self.clone();
        Sessions::with_clock(Arc::new(move || {
            watch.start + *watch.elapsed.lock().unwrap()
        }))
    }
}

async fn demo_app_with(sessions: Sessions) -> Router {
    let store = startup::every_day_demo_store().unwrap();
    router(AppState::with_sessions(store, Mode::Demo, sessions), None)
}

async fn offices_status(app: &Router, cookie: &str) -> StatusCode {
    send(app, get("/api/offices", cookie)).await.status
}

#[tokio::test]
async fn a_session_idle_for_the_timeout_is_unauthorized() {
    let watch = Stopwatch::new();
    let app = demo_app_with(watch.sessions()).await;
    let cookie = send(&app, post_session(json!({ "user_id": DEMO_USER_ID })))
        .await
        .session_pair();
    watch.advance(IDLE_TIMEOUT - Duration::from_secs(1));
    assert_eq!(offices_status(&app, &cookie).await, StatusCode::OK);
    watch.advance(IDLE_TIMEOUT);
    assert_eq!(
        offices_status(&app, &cookie).await,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn activity_keeps_a_session_alive_past_the_timeout_since_sign_in() {
    let watch = Stopwatch::new();
    let app = demo_app_with(watch.sessions()).await;
    let cookie = send(&app, post_session(json!({ "user_id": DEMO_USER_ID })))
        .await
        .session_pair();
    for _ in 0..3 {
        watch.advance(IDLE_TIMEOUT - Duration::from_secs(1));
        assert_eq!(offices_status(&app, &cookie).await, StatusCode::OK);
    }
}

#[tokio::test]
async fn an_expired_session_is_removed_and_stays_unauthorized() {
    let watch = Stopwatch::new();
    let app = demo_app_with(watch.sessions()).await;
    let cookie = send(&app, post_session(json!({ "user_id": DEMO_USER_ID })))
        .await
        .session_pair();
    watch.advance(IDLE_TIMEOUT);
    assert_eq!(
        offices_status(&app, &cookie).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        offices_status(&app, &cookie).await,
        StatusCode::UNAUTHORIZED
    );
}

fn run_admin(arguments: &[&str], input: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_prakari-admin"))
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let fed = child.stdin.take().unwrap().write_all(input.as_bytes());
    if let Err(failure) = fed {
        assert_eq!(failure.kind(), ErrorKind::BrokenPipe, "{failure}");
    }
    child.wait_with_output().unwrap()
}

fn create_user_arguments(path: &str) -> Vec<&str> {
    vec![
        "create-user",
        "--db",
        path,
        "--login",
        LOGIN,
        "--name",
        "Dana",
        "--template",
        "fd",
    ]
}

#[tokio::test]
async fn the_admin_cli_creates_a_front_desk_user_who_signs_in_and_reads_the_day_book() {
    let path = office_file("admin_create");
    let text = path.to_str().unwrap();
    let output = run_admin(&create_user_arguments(text), &format!("{PASSWORD}\n"));
    assert!(output.status.success(), "{output:?}");
    assert!(!String::from_utf8_lossy(&output.stdout).contains(PASSWORD));
    let (app, store) = database_app(&path);
    let reply = send(&app, credentials(LOGIN, PASSWORD)).await;
    assert_eq!(reply.status, StatusCode::OK);
    let book = send(&app, get(&day_book_path(), &reply.session_pair())).await;
    assert_eq!(book.status, StatusCode::OK);
    assert_eq!(count_audits(&store, "create_user", "success").await, 1);
}

#[tokio::test]
async fn the_admin_cli_assigns_the_template_role_at_the_given_office() {
    let path = office_file("admin_office");
    let text = path.to_str().unwrap();
    let mut arguments = create_user_arguments(text);
    arguments.extend(["--office", OFFICE]);
    let output = run_admin(&arguments, &format!("{PASSWORD}\n"));
    assert!(output.status.success(), "{output:?}");
    let (_app, store) = database_app(&path);
    let assigned: (String, String) = store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT role.template_key, user_role.office_id FROM user_role \
                     JOIN role ON role.id = user_role.role_id \
                     JOIN user ON user.id = user_role.user_id WHERE user.login = 'dana'",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(assigned, ("fd".to_string(), OFFICE.to_string()));
}

#[tokio::test]
async fn the_admin_cli_sets_a_new_password_that_replaces_the_old_one_and_is_audited() {
    let path = office_file("admin_set_password");
    let text = path.to_str().unwrap();
    run_admin(&create_user_arguments(text), &format!("{PASSWORD}\n"));
    let output = run_admin(
        &["set-password", "--db", text, "--login", LOGIN],
        &format!("{OTHER_PASSWORD}\r\n"),
    );
    assert!(output.status.success(), "{output:?}");
    let (app, store) = database_app(&path);
    assert_eq!(
        send(&app, credentials(LOGIN, PASSWORD)).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        send(&app, credentials(LOGIN, OTHER_PASSWORD)).await.status,
        StatusCode::OK
    );
    assert_eq!(count_audits(&store, "set_password", "success").await, 1);
}

#[tokio::test]
async fn the_admin_cli_never_takes_the_password_as_an_argument() {
    let path = office_file("admin_argument");
    let text = path.to_str().unwrap();
    let mut arguments = create_user_arguments(text);
    arguments.extend(["--password", PASSWORD]);
    let output = run_admin(&arguments, &format!("{PASSWORD}\n"));
    assert_eq!(output.status.code(), Some(2));
    let (app, _store) = database_app(&path);
    assert_eq!(
        send(&app, credentials(LOGIN, PASSWORD)).await.status,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn the_admin_cli_refuses_an_empty_password_and_an_unknown_login_and_creates_nothing() {
    let path = office_file("admin_refusals");
    let text = path.to_str().unwrap();
    let empty = run_admin(&create_user_arguments(text), "\n");
    assert!(!empty.status.success());
    let unknown = run_admin(
        &["set-password", "--db", text, "--login", "nobody"],
        &format!("{PASSWORD}\n"),
    );
    assert!(!unknown.status.success());
    let (_app, store) = database_app(&path);
    let users: i64 = store
        .call(|db| {
            db.conn()
                .query_row("SELECT COUNT(*) FROM user", [], |row| row.get(0))
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(users, 2);
}

fn give_owner_a_password(path: &Path) {
    let db = Db::open_prakari(path, Clock::System).unwrap();
    credentials::set_password(
        &db,
        &CommandRequest {
            user_id: OWNER,
            idempotency_key: "owner-password",
            request_hash: "hash",
        },
        OWNER,
        PASSWORD,
    )
    .unwrap();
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

async fn sign_in_cookie(app: &Router, login: &str, password: &str) -> String {
    let reply = send(app, credentials(login, password)).await;
    assert_eq!(reply.status, StatusCode::OK);
    reply.session_pair()
}

#[tokio::test]
async fn an_api_password_reset_ends_the_targets_live_sessions_and_leaves_the_resetters_alone() {
    let path = office_file("api_reset");
    give_owner_a_password(&path);
    create_front_desk_user(&path, Some(PASSWORD));
    let (app, _store) = database_app(&path);
    let owner = sign_in_cookie(&app, "owner", PASSWORD).await;
    let first = sign_in_cookie(&app, LOGIN, PASSWORD).await;
    let second = sign_in_cookie(&app, LOGIN, PASSWORD).await;
    assert_eq!(offices_status(&app, &first).await, StatusCode::OK);
    let reset = send(
        &app,
        post_json(
            "/api/users/password",
            &owner,
            json!({ "login": LOGIN, "password": OTHER_PASSWORD }),
        ),
    )
    .await;
    assert_eq!(reset.status, StatusCode::NO_CONTENT);
    assert_eq!(offices_status(&app, &first).await, StatusCode::UNAUTHORIZED);
    assert_eq!(
        offices_status(&app, &second).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(offices_status(&app, &owner).await, StatusCode::OK);
    assert_eq!(
        send(&app, credentials(LOGIN, OTHER_PASSWORD)).await.status,
        StatusCode::OK
    );
}

#[tokio::test]
async fn a_refused_api_password_reset_leaves_the_targets_sessions_alive() {
    let path = office_file("api_reset_refused");
    give_owner_a_password(&path);
    create_front_desk_user(&path, Some(PASSWORD));
    let (app, _store) = database_app(&path);
    let owner = sign_in_cookie(&app, "owner", PASSWORD).await;
    let dana = sign_in_cookie(&app, LOGIN, PASSWORD).await;
    let reset = send(
        &app,
        post_json(
            "/api/users/password",
            &dana,
            json!({ "login": "owner", "password": OTHER_PASSWORD }),
        ),
    )
    .await;
    assert_eq!(reset.status, StatusCode::FORBIDDEN);
    assert_eq!(offices_status(&app, &owner).await, StatusCode::OK);
    assert_eq!(
        send(&app, credentials("owner", PASSWORD)).await.status,
        StatusCode::OK
    );
}

#[tokio::test]
async fn changing_your_own_password_through_the_api_ends_all_your_sessions() {
    let path = office_file("api_change");
    create_front_desk_user(&path, Some(PASSWORD));
    let (app, _store) = database_app(&path);
    let first = sign_in_cookie(&app, LOGIN, PASSWORD).await;
    let second = sign_in_cookie(&app, LOGIN, PASSWORD).await;
    let change = send(
        &app,
        post_json(
            "/api/password",
            &first,
            json!({ "old_password": PASSWORD, "new_password": OTHER_PASSWORD }),
        ),
    )
    .await;
    assert_eq!(change.status, StatusCode::NO_CONTENT);
    assert_eq!(offices_status(&app, &first).await, StatusCode::UNAUTHORIZED);
    assert_eq!(
        offices_status(&app, &second).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        send(&app, credentials(LOGIN, OTHER_PASSWORD)).await.status,
        StatusCode::OK
    );
}

#[tokio::test]
async fn changing_your_password_with_the_wrong_old_one_is_refused_and_keeps_your_sessions() {
    let path = office_file("api_change_wrong");
    create_front_desk_user(&path, Some(PASSWORD));
    let (app, _store) = database_app(&path);
    let cookie = sign_in_cookie(&app, LOGIN, PASSWORD).await;
    let change = send(
        &app,
        post_json(
            "/api/password",
            &cookie,
            json!({ "old_password": WRONG_PASSWORD, "new_password": OTHER_PASSWORD }),
        ),
    )
    .await;
    assert_eq!(change.status, StatusCode::BAD_REQUEST);
    assert_eq!(change.json()["error"], "wrong_old_password");
    assert_eq!(offices_status(&app, &cookie).await, StatusCode::OK);
}

#[tokio::test]
async fn a_wrong_old_password_does_not_look_like_a_missing_or_expired_session() {
    let path = office_file("api_change_wrong_vs_expired");
    create_front_desk_user(&path, Some(PASSWORD));
    let (app, _store) = database_app(&path);
    let cookie = sign_in_cookie(&app, LOGIN, PASSWORD).await;
    let body = json!({ "old_password": WRONG_PASSWORD, "new_password": OTHER_PASSWORD });
    let wrong = send(&app, post_json("/api/password", &cookie, body.clone())).await;
    let expired = send(&app, post_json("/api/password", "session=none", body)).await;
    assert_eq!(expired.status, StatusCode::UNAUTHORIZED);
    assert_eq!(expired.json()["error"], "unauthenticated");
    assert_ne!(wrong.status, expired.status);
    assert_ne!(wrong.json()["error"], expired.json()["error"]);
}

#[tokio::test]
async fn changing_your_own_password_clears_the_session_cookie() {
    let path = office_file("api_change_cookie");
    create_front_desk_user(&path, Some(PASSWORD));
    let (app, _store) = database_app(&path);
    let cookie = sign_in_cookie(&app, LOGIN, PASSWORD).await;
    let change = send(
        &app,
        post_json(
            "/api/password",
            &cookie,
            json!({ "old_password": PASSWORD, "new_password": OTHER_PASSWORD }),
        ),
    )
    .await;
    let cleared = change.set_cookie.unwrap();
    assert!(cleared.starts_with("session=;"));
    assert!(cleared.contains("Max-Age=0"));
}

#[tokio::test]
async fn a_too_short_new_password_is_a_bad_request_on_both_password_routes() {
    let path = office_file("api_password_too_short");
    give_owner_a_password(&path);
    create_front_desk_user(&path, Some(PASSWORD));
    let (app, _store) = database_app(&path);
    let owner = sign_in_cookie(&app, "owner", PASSWORD).await;
    let dana = sign_in_cookie(&app, LOGIN, PASSWORD).await;
    let reset = send(
        &app,
        post_json(
            "/api/users/password",
            &owner,
            json!({ "login": LOGIN, "password": "short" }),
        ),
    )
    .await;
    assert_eq!(reset.status, StatusCode::BAD_REQUEST);
    assert_eq!(reset.json()["error"], "password_too_short");
    let change = send(
        &app,
        post_json(
            "/api/password",
            &dana,
            json!({ "old_password": PASSWORD, "new_password": "short" }),
        ),
    )
    .await;
    assert_eq!(change.status, StatusCode::BAD_REQUEST);
    assert_eq!(change.json()["error"], "password_too_short");
    assert_eq!(offices_status(&app, &dana).await, StatusCode::OK);
}

#[tokio::test]
async fn resetting_the_password_of_an_unknown_login_is_not_found_for_a_manager() {
    let path = office_file("api_reset_unknown");
    give_owner_a_password(&path);
    let (app, _store) = database_app(&path);
    let owner = sign_in_cookie(&app, "owner", PASSWORD).await;
    let reset = send(
        &app,
        post_json(
            "/api/users/password",
            &owner,
            json!({ "login": "nobody", "password": OTHER_PASSWORD }),
        ),
    )
    .await;
    assert_eq!(reset.status, StatusCode::NOT_FOUND);
    assert_eq!(reset.json()["error"], "not_found");
}

#[tokio::test]
async fn a_caller_without_users_manage_gets_the_same_reply_for_known_and_unknown_logins() {
    let path = office_file("api_reset_enumeration");
    create_front_desk_user(&path, Some(PASSWORD));
    let (app, _store) = database_app(&path);
    let dana = sign_in_cookie(&app, LOGIN, PASSWORD).await;
    let mut replies = Vec::new();
    for login in ["owner", "nobody"] {
        let reply = send(
            &app,
            post_json(
                "/api/users/password",
                &dana,
                json!({ "login": login, "password": OTHER_PASSWORD }),
            ),
        )
        .await;
        replies.push((reply.status, reply.json()));
    }
    assert_eq!(replies[0].0, StatusCode::FORBIDDEN);
    assert_eq!(replies[0], replies[1]);
}

#[tokio::test]
async fn a_refused_reset_by_a_caller_without_users_manage_is_still_audited_as_denied() {
    let path = office_file("api_reset_denied_audit");
    create_front_desk_user(&path, Some(PASSWORD));
    let (app, store) = database_app(&path);
    let dana = sign_in_cookie(&app, LOGIN, PASSWORD).await;
    send(
        &app,
        post_json(
            "/api/users/password",
            &dana,
            json!({ "login": "owner", "password": OTHER_PASSWORD }),
        ),
    )
    .await;
    assert_eq!(count_audits(&store, "set_password", "denied").await, 1);
}

#[tokio::test]
async fn a_refusal_for_a_caller_without_users_manage_leaves_the_same_audit_row_for_known_and_unknown_logins()
 {
    let path = office_file("api_reset_same_audit");
    create_front_desk_user(&path, Some(PASSWORD));
    let (app, store) = database_app(&path);
    let dana = sign_in_cookie(&app, LOGIN, PASSWORD).await;
    let mut shapes = Vec::new();
    for login in ["owner", "nobody"] {
        let reply = send(
            &app,
            post_json(
                "/api/users/password",
                &dana,
                json!({ "login": login, "password": OTHER_PASSWORD }),
            ),
        )
        .await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN);
        let rows: Vec<(String, String, String, String, Option<String>)> = store
            .call(|db| {
                let mut statement = db
                    .conn()
                    .prepare(
                        "SELECT user_id, action, outcome, target_table, permission \
                         FROM audit_event WHERE action = 'set_password' ORDER BY position",
                    )
                    .unwrap();
                statement
                    .query_map([], |row| {
                        Ok((
                            row.get(0)?,
                            row.get(1)?,
                            row.get(2)?,
                            row.get(3)?,
                            row.get(4)?,
                        ))
                    })
                    .unwrap()
                    .map(Result::unwrap)
                    .collect()
            })
            .await
            .unwrap();
        shapes.push((reply.json(), rows));
    }
    assert_eq!(shapes[0].1.len(), 1);
    assert_eq!(shapes[1].1.len(), 2);
    assert_eq!(shapes[0].0, shapes[1].0);
    assert_eq!(shapes[1].1[0], shapes[1].1[1]);
    assert_eq!(shapes[1].1[0].2, "denied");
    assert_eq!(shapes[1].1[0].4.as_deref(), Some("users.manage"));
}

fn create_office_manager(path: &Path) {
    let db = Db::open_prakari(path, Clock::System).unwrap();
    organization::create_user(
        &db,
        &CommandRequest {
            user_id: OWNER,
            idempotency_key: "create-mia",
            request_hash: "hash",
        },
        &NewUser {
            name: "Mia",
            login: Some("mia"),
            template_key: Some("om"),
            office_id: None,
            password: Some(PASSWORD),
        },
    )
    .unwrap();
}

#[tokio::test]
async fn an_office_manager_cannot_reset_an_owners_password_through_the_api() {
    let path = office_file("api_reset_owner_by_manager");
    give_owner_a_password(&path);
    create_office_manager(&path);
    let (app, _store) = database_app(&path);
    let manager = sign_in_cookie(&app, "mia", PASSWORD).await;
    let reset = send(
        &app,
        post_json(
            "/api/users/password",
            &manager,
            json!({ "login": "owner", "password": OTHER_PASSWORD }),
        ),
    )
    .await;
    assert_eq!(reset.status, StatusCode::FORBIDDEN);
    assert_eq!(reset.json()["error"], "forbidden");
    assert_eq!(
        send(&app, credentials("owner", PASSWORD)).await.status,
        StatusCode::OK
    );
}

#[tokio::test]
async fn changing_your_password_needs_a_session() {
    let path = office_file("api_change_anonymous");
    create_front_desk_user(&path, Some(PASSWORD));
    let (app, _store) = database_app(&path);
    let body = json!({ "old_password": PASSWORD, "new_password": OTHER_PASSWORD });
    let stale = send(
        &app,
        post_json("/api/password", "session=none", body.clone()),
    )
    .await;
    assert_eq!(stale.status, StatusCode::UNAUTHORIZED);
    assert_eq!(stale.json()["error"], "unauthenticated");
    let request = Request::builder()
        .method(Method::POST)
        .uri("/api/password")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    assert_eq!(send(&app, request).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        send(&app, credentials(LOGIN, PASSWORD)).await.status,
        StatusCode::OK
    );
}

#[test]
fn request_payloads_never_print_their_passwords() {
    let credentials = CredentialsRequest {
        login: LOGIN.to_string(),
        password: PASSWORD.to_string(),
    };
    let reset = PasswordResetRequest {
        login: LOGIN.to_string(),
        password: PASSWORD.to_string(),
    };
    let change = PasswordChangeRequest {
        old_password: PASSWORD.to_string(),
        new_password: OTHER_PASSWORD.to_string(),
    };
    let unlock = UnlockRequest {
        password: PASSWORD.to_string(),
    };
    let verify = SecondFactorVerifyRequest {
        challenge_id: "c1".to_string(),
        code: "123456".to_string(),
    };
    let enroll = EnrollSecondFactorRequest {
        idempotency_key: "k1".to_string(),
        code: "654321".to_string(),
    };
    let printed = [
        format!("{credentials:?}"),
        format!("{reset:?}"),
        format!("{change:?}"),
        format!("{unlock:?}"),
        format!("{:?}", SessionRequest::Credentials(credentials.clone())),
    ];
    for text in &printed {
        assert!(!text.contains(PASSWORD), "{text}");
        assert!(!text.contains(OTHER_PASSWORD), "{text}");
    }
    assert!(!format!("{verify:?}").contains("123456"));
    assert!(!format!("{enroll:?}").contains("654321"));
    assert!(printed[0].contains(LOGIN));
    assert!(printed[1].contains(LOGIN));
}

#[tokio::test]
async fn password_endpoints_need_a_session() {
    let path = office_file("api_password_anonymous");
    let (app, _store) = database_app(&path);
    let reset = send(
        &app,
        post_json(
            "/api/users/password",
            "session=none",
            json!({ "login": LOGIN, "password": OTHER_PASSWORD }),
        ),
    )
    .await;
    assert_eq!(reset.status, StatusCode::UNAUTHORIZED);
}

fn deactivation_arguments<'a>(command: &'a str, path: &'a str, login: &'a str) -> Vec<&'a str> {
    vec![command, "--db", path, "--login", login]
}

fn fixed_clock(text: &str) -> Clock {
    Clock::Fixed(DateTime::parse_from_rfc3339(text).unwrap())
}

fn admin_command(words: &[&str]) -> admin::Command {
    admin::parse(words.iter().copied().map(str::to_string)).unwrap()
}

#[test]
fn the_admin_cli_reactivates_a_user_on_a_later_day_and_reads_no_password() {
    let path = office_file("admin_reactivate_later_day");
    let text = path.to_str().unwrap();
    create_front_desk_user(&path, Some(PASSWORD));
    let deactivate = admin_command(&deactivation_arguments("deactivate-user", text, LOGIN));
    admin::run(&deactivate, "", fixed_clock("2026-11-03T20:00:00-07:00")).unwrap();
    let still_out = Db::open_prakari(&path, fixed_clock("2026-11-10T20:00:00-07:00")).unwrap();
    assert!(matches!(
        credentials::verify_sign_in(&still_out, LOGIN, PASSWORD),
        Err(CredentialError::Refused)
    ));
    let reactivate = admin_command(&deactivation_arguments("reactivate-user", text, LOGIN));
    assert!(!reactivate.needs_password());
    let message = admin::run(&reactivate, "", fixed_clock("2026-11-10T20:00:00-07:00")).unwrap();
    assert_eq!(message, format!("reactivated {LOGIN}"));
    let back = Db::open_prakari(&path, fixed_clock("2026-11-10T20:00:00-07:00")).unwrap();
    assert!(credentials::verify_sign_in(&back, LOGIN, PASSWORD).is_ok());
    let action: String = back
        .conn()
        .query_row(
            "SELECT action FROM audit_event WHERE outcome = 'success' \
             AND action IN ('reactivate_user', 'undo_deactivation')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(action, "reactivate_user");
}

#[tokio::test]
async fn a_deactivated_users_open_session_is_refused_on_its_next_request_and_stays_ended_after_reactivation()
 {
    let path = office_file("api_deactivated_session");
    let text = path.to_str().unwrap();
    create_front_desk_user(&path, Some(PASSWORD));
    let (app, store) = database_app(&path);
    let cookie = sign_in_cookie(&app, LOGIN, PASSWORD).await;
    assert_eq!(offices_status(&app, &cookie).await, StatusCode::OK);
    let deactivate = admin_command(&deactivation_arguments("deactivate-user", text, LOGIN));
    store
        .call(move |db| admin::execute(db, &deactivate, ""))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        send(&app, get(&day_book_path(), &cookie)).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        offices_status(&app, &cookie).await,
        StatusCode::UNAUTHORIZED
    );
    let reactivate = admin_command(&deactivation_arguments("reactivate-user", text, LOGIN));
    store
        .call(move |db| admin::execute(db, &reactivate, ""))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        offices_status(&app, &cookie).await,
        StatusCode::UNAUTHORIZED
    );
    let fresh = sign_in_cookie(&app, LOGIN, PASSWORD).await;
    assert_eq!(offices_status(&app, &fresh).await, StatusCode::OK);
}

#[tokio::test]
async fn a_deactivated_user_cannot_open_a_session_with_the_right_password() {
    let path = office_file("api_deactivated_sign_in");
    let text = path.to_str().unwrap();
    create_front_desk_user(&path, Some(PASSWORD));
    let deactivated = run_admin(&deactivation_arguments("deactivate-user", text, LOGIN), "");
    assert!(deactivated.status.success(), "{deactivated:?}");
    let (app, _store) = database_app(&path);
    let reply = send(&app, credentials(LOGIN, PASSWORD)).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert!(reply.set_cookie.is_none());
}

#[tokio::test]
async fn a_deactivated_user_gets_the_wrong_password_reply_even_with_the_right_password() {
    let path = office_file("api_deactivated_same_reply");
    let text = path.to_str().unwrap();
    create_front_desk_user(&path, Some(PASSWORD));
    let deactivated = run_admin(&deactivation_arguments("deactivate-user", text, LOGIN), "");
    assert!(deactivated.status.success(), "{deactivated:?}");
    let (app, store) = database_app(&path);
    let right = send(&app, credentials(LOGIN, PASSWORD)).await;
    let wrong = send(&app, credentials(LOGIN, WRONG_PASSWORD)).await;
    assert_eq!(right.status, wrong.status);
    assert_eq!(right.body, wrong.body);
    assert_eq!(wrong.json()["error"], "invalid_credentials");
    assert!(right.set_cookie.is_none());
    assert!(wrong.set_cookie.is_none());
    assert_eq!(count_audits(&store, "sign_in", "success").await, 0);
}

#[tokio::test]
async fn the_admin_cli_refuses_to_deactivate_the_only_security_admin_and_an_unknown_login() {
    let path = office_file("admin_deactivate_refusals");
    let text = path.to_str().unwrap();
    give_owner_a_password(&path);
    let owner = run_admin(
        &deactivation_arguments("deactivate-user", text, "owner"),
        "",
    );
    assert!(!owner.status.success());
    let unknown = run_admin(
        &deactivation_arguments("deactivate-user", text, "nobody"),
        "",
    );
    assert!(!unknown.status.success());
    let undo = run_admin(
        &deactivation_arguments("reactivate-user", text, "owner"),
        "",
    );
    assert!(!undo.status.success());
    let (app, _store) = database_app(&path);
    assert_eq!(
        send(&app, credentials("owner", PASSWORD)).await.status,
        StatusCode::OK
    );
}

#[tokio::test]
async fn the_admin_cli_never_reads_a_password_for_deactivation() {
    let path = office_file("admin_deactivate_no_password");
    let text = path.to_str().unwrap();
    create_front_desk_user(&path, Some(PASSWORD));
    let mut arguments = deactivation_arguments("deactivate-user", text, LOGIN);
    arguments.extend(["--password", PASSWORD]);
    let output = run_admin(&arguments, "");
    assert_eq!(output.status.code(), Some(2));
}

fn put_json(path: &str, cookie: &str, body: Value) -> Request<Body> {
    Request::builder()
        .method(Method::PUT)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::COOKIE, cookie)
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn post_empty(path: &str, cookie: &str) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri(path)
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap()
}

fn delete_req(path: &str, cookie: &str) -> Request<Body> {
    Request::builder()
        .method(Method::DELETE)
        .uri(path)
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap()
}

#[tokio::test]
async fn locking_a_session_refuses_authenticated_routes_until_password_unlocks_and_wrong_passwords_count_toward_lockout()
 {
    let path = office_file("api_session_lock");
    create_front_desk_user(&path, Some(PASSWORD));
    let (app, store) = database_app(&path);
    let cookie = sign_in_cookie(&app, LOGIN, PASSWORD).await;

    let locked = send(&app, post_empty("/api/session/lock", &cookie)).await;
    assert_eq!(locked.status, StatusCode::NO_CONTENT);

    for path in ["/api/session", "/api/offices", &day_book_path()] {
        let reply = send(&app, get(path, &cookie)).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{path}");
        assert_eq!(reply.json()["error"], "session_locked", "{path}");
        assert_eq!(
            reply.json()["message"],
            "This session is locked. Enter your password to unlock.",
            "{path}"
        );
    }

    let wrong = send(
        &app,
        post_json(
            "/api/session/unlock",
            &cookie,
            json!({ "password": WRONG_PASSWORD }),
        ),
    )
    .await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
    assert_eq!(wrong.json()["error"], "invalid_credentials");
    assert_eq!(count_audits(&store, "sign_in", "failed").await, 1);
    assert_eq!(
        send(&app, get("/api/offices", &cookie)).await.json()["error"],
        "session_locked"
    );

    let unlocked = send(
        &app,
        post_json(
            "/api/session/unlock",
            &cookie,
            json!({ "password": PASSWORD }),
        ),
    )
    .await;
    assert_eq!(unlocked.status, StatusCode::OK);
    assert_eq!(unlocked.json()["idle_lock_minutes"], 10);
    assert_eq!(offices_status(&app, &cookie).await, StatusCode::OK);
    assert_eq!(count_audits(&store, "sign_in", "success").await, 2);

    assert_eq!(
        send(&app, post_empty("/api/session/lock", &cookie))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    for _ in 0..MAX_FAILED_ATTEMPTS {
        let attempt = send(
            &app,
            post_json(
                "/api/session/unlock",
                &cookie,
                json!({ "password": WRONG_PASSWORD }),
            ),
        )
        .await;
        assert_eq!(attempt.status, StatusCode::UNAUTHORIZED);
    }
    let locked_out = send(
        &app,
        post_json(
            "/api/session/unlock",
            &cookie,
            json!({ "password": PASSWORD }),
        ),
    )
    .await;
    assert_eq!(locked_out.status, StatusCode::LOCKED);
    assert_eq!(locked_out.json()["error"], "account_locked");

    let signed_out = send(&app, delete_req("/api/session", &cookie)).await;
    assert_eq!(signed_out.status, StatusCode::NO_CONTENT);
    let after = send(&app, get("/api/offices", &cookie)).await;
    assert_eq!(after.status, StatusCode::UNAUTHORIZED);
    assert_eq!(after.json()["error"], "unauthenticated");
}

#[tokio::test]
async fn put_idle_lock_requires_security_admin_enforces_range_records_audit_change_and_replays_idempotently()
 {
    let path = office_file("api_idle_lock_setting");
    give_owner_a_password(&path);
    create_front_desk_user(&path, Some(PASSWORD));
    let (app, store) = database_app(&path);
    let owner = sign_in_cookie(&app, "owner", PASSWORD).await;
    let dana = sign_in_cookie(&app, LOGIN, PASSWORD).await;

    let denied = send(
        &app,
        put_json(
            "/api/practice/idle-lock",
            &dana,
            json!({ "idempotency_key": "fd-try", "minutes": 0 }),
        ),
    )
    .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    assert_eq!(
        count_audits(&store, "set_idle_lock_minutes", "denied").await,
        1
    );

    for bad in [0, 31] {
        let refused = send(
            &app,
            put_json(
                "/api/practice/idle-lock",
                &owner,
                json!({ "idempotency_key": format!("bad-{bad}"), "minutes": bad }),
            ),
        )
        .await;
        assert_eq!(refused.status, StatusCode::CONFLICT);
        assert_eq!(refused.json()["error"], "idle_lock_out_of_range");
        assert_eq!(
            refused.json()["message"],
            "The idle lock must be between 1 and 30 minutes."
        );
    }

    let stray = send(
        &app,
        put_json(
            "/api/practice/idle-lock",
            &owner,
            json!({ "idempotency_key": "stray", "minutes": 15, "extra": true }),
        ),
    )
    .await;
    assert_eq!(stray.status, StatusCode::BAD_REQUEST);
    assert_eq!(stray.json()["error"], "malformed_body");

    let updated = send(
        &app,
        put_json(
            "/api/practice/idle-lock",
            &owner,
            json!({ "idempotency_key": "set-15", "minutes": 15 }),
        ),
    )
    .await;
    assert_eq!(updated.status, StatusCode::OK);
    assert_eq!(updated.json(), json!({ "idle_lock_minutes": 15 }));

    let session = send(&app, get("/api/session", &dana)).await;
    assert_eq!(session.status, StatusCode::OK);
    assert_eq!(session.json()["idle_lock_minutes"], 15);

    let replayed = send(
        &app,
        put_json(
            "/api/practice/idle-lock",
            &owner,
            json!({ "idempotency_key": "set-15", "minutes": 15 }),
        ),
    )
    .await;
    assert_eq!(replayed.status, StatusCode::OK);

    let conflict = send(
        &app,
        put_json(
            "/api/practice/idle-lock",
            &owner,
            json!({ "idempotency_key": "set-15", "minutes": 20 }),
        ),
    )
    .await;
    assert_eq!(conflict.status, StatusCode::CONFLICT);
    assert_eq!(conflict.json()["error"], "idempotency_key_reused");

    assert_eq!(
        count_audits(&store, "set_idle_lock_minutes", "success").await,
        1
    );
    let change: (String, Option<String>, Option<String>) = store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT field, prior_value, new_value FROM audit_change \
                     WHERE field = 'idle_lock_minutes'",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(
        change,
        (
            "idle_lock_minutes".to_string(),
            Some("10".to_string()),
            Some("15".to_string())
        )
    );
}

#[tokio::test]
async fn sign_out_idle_timeout_password_changes_and_server_restart_record_session_end_reasons() {
    let path = office_file("session_end_reasons");
    create_front_desk_user(&path, Some(PASSWORD));
    let db = Db::open_prakari(&path, Clock::System).unwrap();
    credentials::set_password(
        &db,
        &CommandRequest {
            user_id: OWNER,
            idempotency_key: "owner-pw-reasons",
            request_hash: "owner-pw-reasons",
        },
        OWNER,
        PASSWORD,
    )
    .unwrap();
    drop(db);

    let now = Arc::new(Mutex::new(Instant::now()));
    let clock = Arc::clone(&now);
    let sessions = Sessions::with_clock(Arc::new(move || *clock.lock().unwrap()));
    let store = startup::database_store(&path, Clock::System, migrations::STEPS, None).unwrap();
    let app = router(
        AppState::with_sessions(store.clone(), Mode::Database, sessions),
        None,
    );

    let first = send(&app, credentials(LOGIN, PASSWORD)).await;
    assert_eq!(first.status, StatusCode::OK);
    let sign_out = Request::builder()
        .method(Method::DELETE)
        .uri("/api/session")
        .header(header::COOKIE, first.session_pair())
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&app, sign_out).await.status, StatusCode::NO_CONTENT);

    let second = send(&app, credentials(LOGIN, PASSWORD)).await;
    assert_eq!(second.status, StatusCode::OK);
    *now.lock().unwrap() += IDLE_TIMEOUT + Duration::from_secs(1);
    let expired = send(&app, get(&day_book_path(), &second.session_pair())).await;
    assert_eq!(expired.status, StatusCode::UNAUTHORIZED);

    let third = send(&app, credentials(LOGIN, PASSWORD)).await;
    assert_eq!(third.status, StatusCode::OK);
    let changed = send(
        &app,
        Request::builder()
            .method(Method::POST)
            .uri("/api/password")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::COOKIE, third.session_pair())
            .body(Body::from(
                json!({
                    "old_password": PASSWORD,
                    "new_password": OTHER_PASSWORD,
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(changed.status, StatusCode::NO_CONTENT);

    let fourth = send(&app, credentials(LOGIN, OTHER_PASSWORD)).await;
    assert_eq!(fourth.status, StatusCode::OK);
    let owner = send(&app, credentials("owner", PASSWORD)).await;
    assert_eq!(owner.status, StatusCode::OK);
    let reset = send(
        &app,
        Request::builder()
            .method(Method::POST)
            .uri("/api/users/password")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::COOKIE, owner.session_pair())
            .body(Body::from(
                json!({
                    "login": LOGIN,
                    "password": PASSWORD,
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(reset.status, StatusCode::NO_CONTENT);

    let fifth = send(&app, credentials(LOGIN, PASSWORD)).await;
    assert_eq!(fifth.status, StatusCode::OK);

    let stopped = store.workers_stopped();
    drop(app);
    drop(store);
    stopped.await;

    let restarted = startup::database_store(&path, Clock::System, migrations::STEPS, None).unwrap();
    let reasons: Vec<Option<String>> = restarted
        .call(|db| {
            let mut statement = db
                .conn()
                .prepare(
                    "SELECT end_reason FROM user_session \
                     WHERE user_id = (SELECT id FROM user WHERE login = ?1) \
                     ORDER BY position",
                )
                .unwrap();
            statement
                .query_map([LOGIN], |row| row.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        })
        .await
        .unwrap();
    assert_eq!(
        reasons,
        vec![
            Some("signed_out".to_string()),
            Some("idle".to_string()),
            Some("password_changed".to_string()),
            Some("password_changed".to_string()),
            Some("server_restart".to_string()),
        ]
    );
}

#[tokio::test]
async fn outside_office_sign_in_requires_enrolment_accepts_totp_refuses_wrong_replayed_and_expired_and_locks_after_five_failures()
 {
    let path = office_file("api_second_factor_flow");
    create_front_desk_user(&path, Some(PASSWORD));
    give_owner_a_password(&path);
    let clock = Arc::new(Mutex::new(Instant::now()));
    let clock_reader = Arc::clone(&clock);
    let sessions = Sessions::with_clock(Arc::new(move || *clock_reader.lock().unwrap()));
    let peer = PeerOverride::default();
    let store = startup::database_store(
        &path,
        fixed_clock("2031-04-15T12:00:00Z"),
        migrations::STEPS,
        None,
    )
    .unwrap();
    let app = router(
        AppState::with_sessions(store.clone(), Mode::Database, sessions)
            .with_peer_override(peer.clone()),
        None,
    );

    peer.set(Some("203.0.113.9".parse().unwrap()));
    let refused_outside = send(&app, credentials(LOGIN, PASSWORD)).await;
    assert_eq!(refused_outside.status, StatusCode::CONFLICT);
    assert_eq!(
        refused_outside.json(),
        json!({
            "error": "second_factor_required",
            "message": "Signing in from outside the office needs a second factor. Set one up on an office computer: Setup, Second factor."
        })
    );

    peer.set(None);
    let office_cookie = sign_in_cookie(&app, LOGIN, PASSWORD).await;

    peer.set(Some("203.0.113.9".parse().unwrap()));
    let outside_start = send(
        &app,
        post_empty("/api/me/second-factor/start", &office_cookie),
    )
    .await;
    assert_eq!(outside_start.status, StatusCode::CONFLICT);
    assert_eq!(
        outside_start.json(),
        json!({
            "error": "second_factor_office_only",
            "message": "Set up a second factor from a computer in the office."
        })
    );

    peer.set(None);
    let started = send(
        &app,
        post_empty("/api/me/second-factor/start", &office_cookie),
    )
    .await;
    assert_eq!(started.status, StatusCode::OK);
    let started_body = started.json();
    let secret = started_body["secret"].as_str().unwrap().to_string();
    assert_eq!(secret.len(), 32);
    assert!(
        started_body["otpauth_uri"]
            .as_str()
            .unwrap()
            .starts_with("otpauth://totp/Prakari:dana?secret=")
    );

    let bad_enroll = send(
        &app,
        post_json(
            "/api/me/second-factor",
            &office_cookie,
            json!({ "idempotency_key": "enroll-bad", "code": "000000" }),
        ),
    )
    .await;
    assert_eq!(bad_enroll.status, StatusCode::CONFLICT);
    assert_eq!(
        bad_enroll.json(),
        json!({
            "error": "second_factor_code_mismatch",
            "message": "That code did not match. Enter the 6-digit code your authenticator app shows now."
        })
    );

    let step0 = DateTime::parse_from_rfc3339("2031-04-15T12:00:00Z")
        .unwrap()
        .timestamp()
        / 30;
    let code0 = second_factor::totp_code(&secret, step0).unwrap();
    let enrolled = send(
        &app,
        post_json(
            "/api/me/second-factor",
            &office_cookie,
            json!({ "idempotency_key": "enroll-ok", "code": code0 }),
        ),
    )
    .await;
    assert_eq!(enrolled.status, StatusCode::OK);
    let replayed_enroll = send(
        &app,
        post_json(
            "/api/me/second-factor",
            &office_cookie,
            json!({ "idempotency_key": "enroll-ok", "code": code0 }),
        ),
    )
    .await;
    assert_eq!(replayed_enroll.status, StatusCode::OK);
    assert_eq!(replayed_enroll.json(), enrolled.json());

    peer.set(Some("203.0.113.9".parse().unwrap()));
    let challenged = send(&app, credentials(LOGIN, PASSWORD)).await;
    assert_eq!(challenged.status, StatusCode::ACCEPTED);
    assert!(challenged.set_cookie.is_none());
    let challenge_id = challenged.json()["challenge_id"]
        .as_str()
        .unwrap()
        .to_string();

    let replayed_code = send(
        &app,
        Request::builder()
            .method(Method::POST)
            .uri("/api/session/second-factor")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({ "challenge_id": challenge_id, "code": code0 }).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(replayed_code.status, StatusCode::CONFLICT);
    assert_eq!(
        replayed_code.json(),
        json!({
            "error": "second_factor_code_mismatch",
            "message": "That code did not match. Enter the 6-digit code your authenticator app shows now."
        })
    );

    store
        .set_clock(fixed_clock("2031-04-15T12:00:30Z"))
        .await
        .unwrap();
    let code1 = second_factor::totp_code(&secret, step0 + 1).unwrap();
    let signed_in = send(
        &app,
        Request::builder()
            .method(Method::POST)
            .uri("/api/session/second-factor")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({ "challenge_id": challenge_id, "code": code1 }).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(signed_in.status, StatusCode::OK);
    assert!(signed_in.set_cookie.is_some());

    peer.set(None);
    let owner_cookie = sign_in_cookie(&app, "owner", PASSWORD).await;
    let listed = send(&app, get("/api/sessions", &owner_cookie)).await;
    assert_eq!(listed.status, StatusCode::OK);
    let rows = listed.json();
    let remote = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["outside_office"] == true)
        .unwrap();
    assert_eq!(remote["address"], "203.0.113.9");
    assert_eq!(remote["second_factor"], true);

    peer.set(Some("203.0.113.9".parse().unwrap()));
    let expiring = send(&app, credentials(LOGIN, PASSWORD)).await;
    assert_eq!(expiring.status, StatusCode::ACCEPTED);
    let expiring_id = expiring.json()["challenge_id"]
        .as_str()
        .unwrap()
        .to_string();
    *clock.lock().unwrap() += CHALLENGE_TIMEOUT;
    let expired = send(
        &app,
        Request::builder()
            .method(Method::POST)
            .uri("/api/session/second-factor")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({ "challenge_id": expiring_id, "code": code1 }).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(expired.status, StatusCode::CONFLICT);
    assert_eq!(
        expired.json(),
        json!({
            "error": "second_factor_expired",
            "message": "That sign-in took too long. Enter your password again."
        })
    );

    let lock_challenge = send(&app, credentials(LOGIN, PASSWORD)).await;
    assert_eq!(lock_challenge.status, StatusCode::ACCEPTED);
    let lock_id = lock_challenge.json()["challenge_id"]
        .as_str()
        .unwrap()
        .to_string();
    for _ in 0..MAX_FAILED_ATTEMPTS {
        let wrong = send(
            &app,
            Request::builder()
                .method(Method::POST)
                .uri("/api/session/second-factor")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({ "challenge_id": lock_id, "code": "000000" }).to_string(),
                ))
                .unwrap(),
        )
        .await;
        assert_eq!(wrong.status, StatusCode::CONFLICT);
    }
    let locked = send(
        &app,
        Request::builder()
            .method(Method::POST)
            .uri("/api/session/second-factor")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({ "challenge_id": lock_id, "code": "000000" }).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(locked.status, StatusCode::LOCKED);
    assert_eq!(locked.json()["error"], "account_locked");
}

#[tokio::test]
async fn concurrent_wrong_passwords_cannot_bypass_lockout() {
    let path = office_file("sign_in_concurrent_lockout");
    create_front_desk_user(&path, Some(PASSWORD));
    let (app, store) = database_app(&path);

    let total = (MAX_FAILED_ATTEMPTS as usize) + 3;
    let mut set = tokio::task::JoinSet::new();
    for _ in 0..total {
        let app = app.clone();
        set.spawn(async move { send(&app, credentials(LOGIN, WRONG_PASSWORD)).await });
    }

    let mut unauthorized = 0usize;
    let mut locked = 0usize;
    while let Some(joined) = set.join_next().await {
        let reply = joined.unwrap();
        match reply.status {
            StatusCode::UNAUTHORIZED => unauthorized += 1,
            StatusCode::LOCKED => {
                assert_eq!(reply.json()["error"], "account_locked");
                locked += 1;
            }
            other => panic!("unexpected status from concurrent wrong password: {other}"),
        }
    }
    assert_eq!(unauthorized, MAX_FAILED_ATTEMPTS as usize);
    assert_eq!(locked, 3);

    let (failed_attempts, is_locked): (i64, bool) = store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT c.failed_attempts, c.locked_until IS NOT NULL \
                     FROM user_credential c JOIN user u ON u.id = c.user_id \
                     WHERE u.login = ?1",
                    [LOGIN],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(failed_attempts, MAX_FAILED_ATTEMPTS);
    assert!(is_locked);

    let right_while_locked = send(&app, credentials(LOGIN, PASSWORD)).await;
    assert_eq!(right_while_locked.status, StatusCode::LOCKED);
    assert_eq!(right_while_locked.json()["error"], "account_locked");
    assert_eq!(
        count_audits(&store, "sign_in", "failed").await,
        total as i64 + 1
    );
}
