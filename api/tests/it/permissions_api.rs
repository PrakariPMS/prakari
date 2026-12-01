use std::collections::{BTreeMap, BTreeSet};

use api::app::{AppState, Mode, router};
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use chrono::{Duration, FixedOffset, TimeZone};
use prakari::breakglass::{ReasonCode, WINDOW_HOURS, WINDOW_PERMISSIONS};
use prakari::dates::instant_text;
use prakari::db::{Clock, Db};
use prakari::permissions::{Permission, ROLE_TEMPLATES};
use serde_json::{Value, json};
use tower::ServiceExt;

const PRACTICE: &str = "01JA0000000000000000000001";
const BUILDING: &str = "01JA0000000000000000000002";
const NORTH: &str = "01JA0000000000000000000003";
const SOUTH: &str = "01JA0000000000000000000004";
const DESK: &str = "01JA0000000000000000000010";
const CHART_ROLE: &str = "01JA0000000000000000000080";
const STILL_VALID: &str = "9999-01-01T00:00:00.000Z";
const OVERRIDE_REASON: &str = "covering a gap this week";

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

struct Office {
    app: Router,
    store: Store,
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

fn post_json(path: &str, cookie: &str, body: Value) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::COOKIE, cookie)
        .body(Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap()
}

fn get(path: &str, cookie: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder().method(Method::GET).uri(path);
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    builder.body(Body::empty()).unwrap()
}

fn sign_in(user_id: &str) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri("/api/session")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(format!(r#"{{"user_id":"{user_id}"}}"#)))
        .unwrap()
}

fn permissions_path(office_id: &str) -> String {
    format!("/api/permissions?office_id={office_id}")
}

fn search_clock() -> Clock {
    Clock::Fixed(
        FixedOffset::west_opt(6 * 3600)
            .unwrap()
            .with_ymd_and_hms(2026, 11, 3, 20, 0, 0)
            .unwrap(),
    )
}

fn install(db: &Db) {
    db.conn()
        .execute(
            "INSERT INTO practice (id, name, timezone) VALUES (?1, 'Main Street Dental', 'America/Denver')",
            [PRACTICE],
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO building (id, street, city, region, postal_code, timezone) \
             VALUES (?1, '1 Main Street', 'Denver', 'CO', '80202', 'America/Denver')",
            [BUILDING],
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO office (id, practice_id, building_id, name) VALUES (?1, ?2, ?3, 'North')",
            (NORTH, PRACTICE, BUILDING),
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO office (id, practice_id, building_id, name) VALUES (?1, ?2, ?3, 'South')",
            (SOUTH, PRACTICE, BUILDING),
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO user (id, name) VALUES (?1, 'Front Desk')",
            [DESK],
        )
        .unwrap();
}

async fn practice() -> Office {
    let store = Store::spawn(Db::create_prakari_in_memory(search_clock()).unwrap());
    store.call(install).await.unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    Office { app, store }
}

async fn cookie(app: &Router) -> String {
    let reply = send(app, sign_in(DESK)).await;
    assert_eq!(reply.status, StatusCode::OK);
    reply.session_pair()
}

async fn assign_template(
    store: &Store,
    template_key: &'static str,
    office_id: Option<&'static str>,
) {
    store
        .call(move |db| {
            db.conn()
                .execute(
                    "INSERT INTO user_role (id, user_id, role_id, office_id, effective_from) \
                     SELECT '01JA' || hex(randomblob(11)), ?1, id, ?2, '2020-01-01' FROM role WHERE template_key = ?3",
                    (DESK, office_id, template_key),
                )
                .unwrap();
        })
        .await
        .unwrap();
}

async fn grant_chart_view_role(store: &Store, office_id: &'static str) {
    store
        .call(move |db| {
            db.conn()
                .execute(
                    "INSERT INTO role (id, name) VALUES (?1, 'Chart viewer')",
                    [CHART_ROLE],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO role_permission (role_id, permission) VALUES (?1, 'chart.view')",
                    [CHART_ROLE],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO user_role (id, user_id, role_id, office_id, effective_from) \
                     VALUES ('01JA' || hex(randomblob(11)), ?1, ?2, ?3, '2020-01-01')",
                    (DESK, CHART_ROLE, office_id),
                )
                .unwrap();
        })
        .await
        .unwrap();
}

async fn add_override(store: &Store, permission: &'static str, effect: &'static str) {
    store
        .call(move |db| {
            db.conn()
                .execute(
                    "INSERT INTO user_override \
                     (id, position, user_id, permission, effect, reason, expires_at, granted_by) \
                     VALUES ('01JA' || hex(randomblob(11)), \
                             (SELECT COALESCE(MAX(position), 0) + 1 FROM user_override), \
                             ?1, ?2, ?3, ?4, ?5, ?1)",
                    (DESK, permission, effect, OVERRIDE_REASON, STILL_VALID),
                )
                .unwrap();
        })
        .await
        .unwrap();
}

fn held(reply: &Reply) -> BTreeSet<String> {
    reply.json()["held"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap().to_string())
        .collect()
}

fn holders(reply: &Reply) -> BTreeMap<String, Vec<String>> {
    reply.json()["holders"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(permission, names)| {
            (
                permission.clone(),
                names
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|name| name.as_str().unwrap().to_string())
                    .collect(),
            )
        })
        .collect()
}

const PERSON: &str = "01JA0000000000000000000020";
const PATIENT: &str = "01JA0000000000000000000021";
const NOTE: &str = "Called about a tooth";

fn window_end_text() -> String {
    match search_clock() {
        Clock::Fixed(instant) => instant_text(instant.naive_utc() + Duration::hours(WINDOW_HOURS)),
        Clock::System | Clock::Offset(_) => panic!("the permissions clock is fixed"),
    }
}

fn grant_names() -> Vec<String> {
    WINDOW_PERMISSIONS
        .iter()
        .map(|permission| permission.as_str().to_string())
        .collect()
}

fn reason_names() -> Vec<String> {
    ReasonCode::ALL
        .iter()
        .map(|code| code.as_str().to_string())
        .collect()
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item.as_str().unwrap().to_string())
        .collect()
}

async fn insert_patient(store: &Store) {
    store
        .call(|db| {
            db.conn()
                .execute(
                    "INSERT INTO person (id, first_name, last_name) VALUES (?1, 'Ada', 'Patient')",
                    [PERSON],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO patient (id, person_id, practice_id, home_office_id) \
                     VALUES (?1, ?2, ?3, ?4)",
                    [PATIENT, PERSON, PRACTICE, NORTH],
                )
                .unwrap();
        })
        .await
        .unwrap();
}

fn break_glass_body(reason_code: &str, reason_text: Option<&str>) -> Value {
    let mut body = json!({
        "idempotency_key": "open-window-1",
        "reason_code": reason_code,
    });
    if let Some(reason_text) = reason_text {
        body["reason_text"] = json!(reason_text);
    }
    body
}

fn template_permissions(key: &str) -> BTreeSet<String> {
    ROLE_TEMPLATES
        .iter()
        .find(|template| template.key == key)
        .unwrap()
        .permissions
        .iter()
        .map(|permission| permission.as_str().to_string())
        .collect()
}

fn visible_holders() -> BTreeMap<String, Vec<String>> {
    let mut holders: BTreeMap<String, Vec<String>> = Permission::ALL
        .into_iter()
        .map(|permission| (permission.as_str().to_string(), Vec::new()))
        .collect();
    for template in ROLE_TEMPLATES {
        if template.hidden {
            continue;
        }
        for permission in template.permissions {
            holders
                .get_mut(permission.as_str())
                .unwrap()
                .push(template.name.to_string());
        }
    }
    for names in holders.values_mut() {
        names.sort();
    }
    holders
}

#[tokio::test]
async fn front_desk_holds_the_front_desk_role_permissions_at_its_office() {
    let office = practice().await;
    assign_template(&office.store, "fd", Some(NORTH)).await;
    let cookie = cookie(&office.app).await;
    let reply = send(&office.app, get(&permissions_path(NORTH), Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(held(&reply), template_permissions("fd"));
}

#[tokio::test]
async fn holding_chart_view_also_holds_the_summary_it_implies() {
    let office = practice().await;
    grant_chart_view_role(&office.store, NORTH).await;
    let cookie = cookie(&office.app).await;
    let reply = send(&office.app, get(&permissions_path(NORTH), Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        held(&reply),
        BTreeSet::from(["chart.view".to_string(), "chart.view_summary".to_string(),])
    );
}

#[tokio::test]
async fn a_grant_override_adds_a_permission_and_a_deny_override_removes_one() {
    let office = practice().await;
    assign_template(&office.store, "fd", Some(NORTH)).await;
    add_override(&office.store, "chart.view", "grant").await;
    add_override(&office.store, "schedule.book", "deny").await;
    let cookie = cookie(&office.app).await;
    let reply = send(&office.app, get(&permissions_path(NORTH), Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::OK);
    let mut expected = template_permissions("fd");
    expected.remove("schedule.book");
    expected.insert("chart.view".to_string());
    assert_eq!(held(&reply), expected);
}

#[tokio::test]
async fn an_office_scoped_assignment_is_held_only_at_that_office() {
    let office = practice().await;
    assign_template(&office.store, "fd", Some(NORTH)).await;
    let cookie = cookie(&office.app).await;
    let north = send(&office.app, get(&permissions_path(NORTH), Some(&cookie))).await;
    let south = send(&office.app, get(&permissions_path(SOUTH), Some(&cookie))).await;
    assert_eq!(north.status, StatusCode::OK);
    assert_eq!(south.status, StatusCode::OK);
    assert!(held(&north).contains("schedule.book"));
    assert!(held(&south).is_empty());
}

#[tokio::test]
async fn hidden_roles_are_absent_from_permission_holders() {
    let office = practice().await;
    let cookie = cookie(&office.app).await;
    let reply = send(&office.app, get(&permissions_path(NORTH), Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(held(&reply).is_empty());
    assert_eq!(holders(&reply), visible_holders());
}

#[tokio::test]
async fn permissions_without_a_session_are_unauthorized() {
    let office = practice().await;
    let reply = send(&office.app, get(&permissions_path(NORTH), None)).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert_eq!(reply.json()["error"], "unauthenticated");
}

#[tokio::test]
async fn an_unknown_office_is_not_found() {
    let office = practice().await;
    let cookie = cookie(&office.app).await;
    let reply = send(
        &office.app,
        get(
            &permissions_path("01JA0000000000000000000099"),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(reply.json()["error"], "not_found");
}

#[tokio::test]
async fn permissions_list_break_glass_grants_and_reason_codes_with_no_open_patient() {
    let office = practice().await;
    let cookie = cookie(&office.app).await;
    let reply = send(&office.app, get(&permissions_path(NORTH), Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(strings(&reply.json()["break_glass_grants"]), grant_names());
    assert_eq!(
        strings(&reply.json()["break_glass_reasons"]),
        reason_names()
    );
    assert_eq!(
        strings(&reply.json()["break_glass_patients"]),
        Vec::<String>::new()
    );
}

#[tokio::test]
async fn opening_break_glass_returns_the_window_end_and_lists_that_patient() {
    let office = practice().await;
    assign_template(&office.store, "fd", Some(NORTH)).await;
    insert_patient(&office.store).await;
    let cookie = cookie(&office.app).await;
    let reply = send(
        &office.app,
        post_json(
            &format!("/api/patients/{PATIENT}/break-glass"),
            &cookie,
            break_glass_body("patient_on_phone", Some(NOTE)),
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    let body = reply.json();
    let expires_at = window_end_text();
    assert_eq!(body["patient_id"], PATIENT);
    assert_eq!(body["expires_at"], expires_at);
    let use_id = body["id"].as_str().unwrap().to_string();
    assert_eq!(use_id.len(), 26);
    let stored = office
        .store
        .call({
            let use_id = use_id.clone();
            move |db| {
                db.conn()
                    .query_row(
                        "SELECT reason_code, note, expires_at FROM breakglass_use WHERE id = ?1",
                        [use_id],
                        |row| {
                            Ok((
                                row.get::<_, String>(0)?,
                                row.get::<_, String>(1)?,
                                row.get::<_, String>(2)?,
                            ))
                        },
                    )
                    .unwrap()
            }
        })
        .await
        .unwrap();
    assert_eq!(
        stored,
        (
            "patient_on_phone".to_string(),
            NOTE.to_string(),
            expires_at.clone()
        )
    );
    let permissions = send(&office.app, get(&permissions_path(NORTH), Some(&cookie))).await;
    assert_eq!(permissions.status, StatusCode::OK);
    assert_eq!(
        strings(&permissions.json()["break_glass_patients"]),
        vec![PATIENT.to_string()]
    );
    assert!(!held(&permissions).contains("chart.view"));
    assert!(held(&permissions).contains("breakglass.use"));
    let replay = send(
        &office.app,
        post_json(
            &format!("/api/patients/{PATIENT}/break-glass"),
            &cookie,
            break_glass_body("patient_on_phone", Some(NOTE)),
        ),
    )
    .await;
    assert_eq!(replay.status, StatusCode::OK);
    assert_eq!(replay.json(), body);
}

#[tokio::test]
async fn an_unknown_break_glass_reason_is_refused() {
    let office = practice().await;
    assign_template(&office.store, "fd", Some(NORTH)).await;
    insert_patient(&office.store).await;
    let cookie = cookie(&office.app).await;
    let reply = send(
        &office.app,
        post_json(
            &format!("/api/patients/{PATIENT}/break-glass"),
            &cookie,
            break_glass_body("not_a_reason", Some(NOTE)),
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "unknown_reason_code");
    assert_eq!(
        reply.json()["message"],
        "That reason code is not one of the closed list."
    );
}

#[tokio::test]
async fn a_break_glass_note_shorter_than_ten_characters_is_refused() {
    let office = practice().await;
    assign_template(&office.store, "fd", Some(NORTH)).await;
    insert_patient(&office.store).await;
    let cookie = cookie(&office.app).await;
    let short = send(
        &office.app,
        post_json(
            &format!("/api/patients/{PATIENT}/break-glass"),
            &cookie,
            break_glass_body("emergency_care", Some("too short")),
        ),
    )
    .await;
    assert_eq!(short.status, StatusCode::CONFLICT);
    assert_eq!(short.json()["error"], "note_too_short");
    assert_eq!(short.json()["message"], "The note needs 10 characters.");
    let omitted = send(
        &office.app,
        post_json(
            &format!("/api/patients/{PATIENT}/break-glass"),
            &cookie,
            break_glass_body("emergency_care", None),
        ),
    )
    .await;
    assert_eq!(omitted.status, StatusCode::CONFLICT);
    assert_eq!(omitted.json()["error"], "note_too_short");
    assert_eq!(omitted.json()["message"], "The note needs 10 characters.");
}

#[tokio::test]
async fn break_glass_for_an_unknown_patient_is_not_found() {
    let office = practice().await;
    assign_template(&office.store, "fd", Some(NORTH)).await;
    let cookie = cookie(&office.app).await;
    let reply = send(
        &office.app,
        post_json(
            "/api/patients/01JA0000000000000000000099/break-glass",
            &cookie,
            break_glass_body("records_request", Some(NOTE)),
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(reply.json()["error"], "not_found");
    assert_eq!(reply.json()["message"], Value::Null);
}

#[tokio::test]
async fn loading_permissions_writes_no_open_window_patients_audit() {
    let office = practice().await;
    assign_template(&office.store, "fd", Some(NORTH)).await;
    let cookie = cookie(&office.app).await;
    let reply = send(&office.app, get(&permissions_path(NORTH), Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(held(&reply).contains("breakglass.use"));
    let actions: Vec<String> = office
        .store
        .call(|db| {
            db.conn()
                .prepare(
                    "SELECT action FROM audit_event \
                     WHERE user_id = ?1 AND action = 'open_window_patients'",
                )
                .unwrap()
                .query_map([DESK], |row| row.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        })
        .await
        .unwrap();
    assert_eq!(actions, Vec::<String>::new());
}

#[tokio::test]
async fn break_glass_is_offered_when_breakglass_use_is_held_only_at_another_office() {
    let office = practice().await;
    assign_template(&office.store, "fd", Some(SOUTH)).await;
    let cookie = cookie(&office.app).await;
    let north = send(&office.app, get(&permissions_path(NORTH), Some(&cookie))).await;
    assert_eq!(north.status, StatusCode::OK);
    assert!(!held(&north).contains("breakglass.use"));
    assert_eq!(north.json()["can_break_glass"], json!(true));
}

#[tokio::test]
async fn break_glass_is_not_offered_without_breakglass_use() {
    let office = practice().await;
    let cookie = cookie(&office.app).await;
    let reply = send(&office.app, get(&permissions_path(NORTH), Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(held(&reply).is_empty());
    assert_eq!(reply.json()["can_break_glass"], json!(false));
}

#[tokio::test]
async fn a_deny_override_on_breakglass_use_is_not_offered_break_glass() {
    let office = practice().await;
    assign_template(&office.store, "fd", Some(SOUTH)).await;
    add_override(&office.store, "breakglass.use", "deny").await;
    let cookie = cookie(&office.app).await;
    let north = send(&office.app, get(&permissions_path(NORTH), Some(&cookie))).await;
    assert_eq!(north.status, StatusCode::OK);
    assert_eq!(north.json()["can_break_glass"], json!(false));
}

#[tokio::test]
async fn open_windows_load_when_breakglass_use_is_held_only_at_another_office() {
    let office = practice().await;
    assign_template(&office.store, "fd", Some(SOUTH)).await;
    insert_patient(&office.store).await;
    let cookie = cookie(&office.app).await;
    let opened = send(
        &office.app,
        post_json(
            &format!("/api/patients/{PATIENT}/break-glass"),
            &cookie,
            break_glass_body("patient_on_phone", Some(NOTE)),
        ),
    )
    .await;
    assert_eq!(opened.status, StatusCode::OK);
    let north = send(&office.app, get(&permissions_path(NORTH), Some(&cookie))).await;
    assert_eq!(north.status, StatusCode::OK);
    assert!(!held(&north).contains("breakglass.use"));
    assert_eq!(
        strings(&north.json()["break_glass_patients"]),
        vec![PATIENT.to_string()]
    );
}

#[tokio::test]
async fn break_glass_without_breakglass_use_is_forbidden() {
    let office = practice().await;
    insert_patient(&office.store).await;
    let cookie = cookie(&office.app).await;
    let reply = send(
        &office.app,
        post_json(
            &format!("/api/patients/{PATIENT}/break-glass"),
            &cookie,
            break_glass_body("other", Some(NOTE)),
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.json()["error"], "forbidden");
    assert_eq!(reply.json()["message"], Value::Null);
    let stored: (i64, i64) = office
        .store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT (SELECT COUNT(*) FROM breakglass_use), \
                            (SELECT COUNT(*) FROM command WHERE operation = 'open_breakglass')",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(stored, (0, 0));
}
