use api::app::{AppState, Mode, router};
use api::startup;
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use chrono::{FixedOffset, NaiveDate, TimeZone};
use prakari::access::{self, NewOverride};
use prakari::commands::CommandRequest;
use prakari::dates::date_text;
use prakari::db::{Clock, Db};
use prakari::demo::{DEMO_STOCK_FRONT_DESK_USER_ID, DEMO_USER_ID};
use prakari::local_time;
use prakari::permissions::{AGENT_TEMPLATE, OverrideEffect, Permission};
use serde_json::{Value, json};
use tower::ServiceExt;

const PRACTICE: &str = "01JS0000000000000000000001";
const BUILDING: &str = "01JS0000000000000000000002";
const OFFICE: &str = "01JS0000000000000000000003";
const GRACE: &str = "01JS0000000000000000000010";
const DESK: &str = "01JS0000000000000000000011";
const PROVIDER: &str = "01JS0000000000000000000030";
const GRACE_NAME: &str = "Dr. Grace";
const DEMO_OWNER_USER_ID: &str = "01JD0000000000000000000013";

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

enum Service {
    Open,
    EndedBeforeToday,
    LastDayToday,
}

struct Seed {
    id: &'static str,
    name: &'static str,
    service: Service,
    user_id: Option<&'static str>,
}

struct Ready {
    app: Router,
    store: Store,
    today: NaiveDate,
    utc_day: NaiveDate,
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

fn sign_in(user_id: &str) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri("/api/session")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(format!(r#"{{"user_id":"{user_id}"}}"#)))
        .unwrap()
}

fn get_session(cookie: &str) -> Request<Body> {
    Request::builder()
        .method(Method::GET)
        .uri("/api/session")
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap()
}

fn session_clock() -> Clock {
    Clock::Fixed(
        FixedOffset::west_opt(6 * 3600)
            .unwrap()
            .with_ymd_and_hms(2026, 11, 3, 20, 0, 0)
            .unwrap(),
    )
}

fn install(db: &Db, providers: &[Seed]) -> (NaiveDate, NaiveDate) {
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
            "INSERT INTO office (id, practice_id, building_id, name) VALUES (?1, ?2, ?3, 'Office')",
            (OFFICE, PRACTICE, BUILDING),
        )
        .unwrap();
    for (id, name) in [(GRACE, GRACE_NAME), (DESK, "Front Desk")] {
        db.conn()
            .execute("INSERT INTO user (id, name) VALUES (?1, ?2)", (id, name))
            .unwrap();
    }
    let today = local_time::local_today(db, OFFICE).unwrap();
    let utc_day = db.now_utc().date();
    for provider in providers {
        db.conn()
            .execute(
                "INSERT INTO provider (id, practice_id, name, user_id) VALUES (?1, ?2, ?3, ?4)",
                (provider.id, PRACTICE, provider.name, provider.user_id),
            )
            .unwrap();
        db.conn()
            .execute(
                "INSERT INTO provider_office (provider_id, office_id, effective_from) \
                 VALUES (?1, ?2, '2020-01-01')",
                (provider.id, OFFICE),
            )
            .unwrap();
        let ended = match provider.service {
            Service::Open => None,
            Service::EndedBeforeToday => Some(date_text(today.pred_opt().unwrap())),
            Service::LastDayToday => Some(date_text(today)),
        };
        if let Some(ended) = ended {
            db.conn()
                .execute(
                    "UPDATE provider SET terminated_on = ?1 WHERE id = ?2",
                    (ended, provider.id),
                )
                .unwrap();
        }
    }
    (today, utc_day)
}

async fn ready(providers: Vec<Seed>) -> Ready {
    installed(providers, false).await
}

async fn ready_renamed(providers: Vec<Seed>) -> Ready {
    installed(providers, true).await
}

async fn installed(providers: Vec<Seed>, rename_user: bool) -> Ready {
    let store = Store::spawn(Db::create_prakari_in_memory(session_clock()).unwrap());
    let (today, utc_day) = store
        .call(move |db| {
            let dates = install(db, &providers);
            if rename_user {
                db.conn()
                    .execute(
                        "UPDATE user SET name = 'Renamed Clinician' WHERE id = ?1",
                        [GRACE],
                    )
                    .unwrap();
            }
            dates
        })
        .await
        .unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    Ready {
        app,
        store,
        today,
        utc_day,
    }
}

async fn session_post_and_get(app: &Router, user_id: &str) -> (Value, Value) {
    let opened = send(app, sign_in(user_id)).await;
    assert_eq!(opened.status, StatusCode::OK);
    let read = send(app, get_session(&opened.session_pair())).await;
    assert_eq!(read.status, StatusCode::OK);
    (opened.json(), read.json())
}

fn demo_app() -> (Router, Store) {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    (app, store)
}

fn owner_command(key: &str) -> CommandRequest<'_> {
    CommandRequest {
        user_id: DEMO_OWNER_USER_ID,
        idempotency_key: key,
        request_hash: "session-test",
    }
}

async fn session(app: &Router, user_id: &str) -> Value {
    let opened = send(app, sign_in(user_id)).await;
    assert_eq!(opened.status, StatusCode::OK);
    let read = send(app, get_session(&opened.session_pair())).await;
    assert_eq!(read.status, StatusCode::OK);
    read.json()
}

fn provider_of(body: &Value) -> Option<(String, String)> {
    match (body.get("provider_id"), body.get("provider_name")) {
        (None, None) => None,
        (Some(id), Some(name)) => Some((
            id.as_str().unwrap().to_string(),
            name.as_str().unwrap().to_string(),
        )),
        other => panic!("provider id and name must both be set or both be absent, got {other:?}"),
    }
}

#[tokio::test]
async fn get_session_names_the_provider_linked_to_the_user() {
    let ready = ready(vec![Seed {
        id: PROVIDER,
        name: GRACE_NAME,
        service: Service::Open,
        user_id: Some(GRACE),
    }])
    .await;
    let body = session(&ready.app, GRACE).await;
    assert_eq!(body["user_id"], GRACE);
    assert_eq!(
        provider_of(&body),
        Some((PROVIDER.to_string(), GRACE_NAME.to_string()))
    );
}

#[tokio::test]
async fn get_session_names_no_provider_when_the_user_is_not_linked_even_if_the_names_match() {
    let ready = ready(vec![Seed {
        id: PROVIDER,
        name: GRACE_NAME,
        service: Service::Open,
        user_id: None,
    }])
    .await;
    let body = session(&ready.app, GRACE).await;
    assert_eq!(body["user_id"], GRACE);
    assert_eq!(body["user_name"], GRACE_NAME);
    assert_eq!(provider_of(&body), None);
}

#[tokio::test]
async fn get_session_names_no_provider_when_the_linked_provider_ended_before_the_office_today() {
    let ready = ready(vec![Seed {
        id: PROVIDER,
        name: GRACE_NAME,
        service: Service::EndedBeforeToday,
        user_id: Some(GRACE),
    }])
    .await;
    let body = session(&ready.app, GRACE).await;
    assert_eq!(body["user_id"], GRACE);
    assert_eq!(provider_of(&body), None);
}

#[tokio::test]
async fn get_session_names_the_linked_provider_on_the_last_day_of_the_office_today() {
    let ready = ready(vec![Seed {
        id: PROVIDER,
        name: GRACE_NAME,
        service: Service::LastDayToday,
        user_id: Some(GRACE),
    }])
    .await;
    assert_ne!(ready.today, ready.utc_day);
    let body = session(&ready.app, GRACE).await;
    assert_eq!(
        provider_of(&body),
        Some((PROVIDER.to_string(), GRACE_NAME.to_string()))
    );
}

#[tokio::test]
async fn get_session_names_the_desk_user_when_no_provider_is_linked() {
    let ready = ready(vec![]).await;
    let body = session(&ready.app, DESK).await;
    assert_eq!(body["user_id"], DESK);
    assert_eq!(body["user_name"], "Front Desk");
    assert_eq!(provider_of(&body), None);
}

#[tokio::test]
async fn get_session_carries_the_server_clock_as_a_utc_instant() {
    let ready = ready(vec![]).await;
    let opened = send(&ready.app, sign_in(DESK)).await;
    assert_eq!(opened.json()["server_now"], "2026-11-04T02:00:00.000Z");
    let read = send(&ready.app, get_session(&opened.session_pair())).await;
    assert_eq!(read.json()["server_now"], "2026-11-04T02:00:00.000Z");
}

#[tokio::test]
async fn get_session_keeps_the_linked_provider_after_the_user_is_renamed() {
    let ready = ready_renamed(vec![Seed {
        id: PROVIDER,
        name: GRACE_NAME,
        service: Service::Open,
        user_id: Some(GRACE),
    }])
    .await;
    let body = session(&ready.app, GRACE).await;
    assert_eq!(body["user_name"], "Renamed Clinician");
    assert_eq!(
        provider_of(&body),
        Some((PROVIDER.to_string(), GRACE_NAME.to_string()))
    );
}

#[tokio::test]
async fn session_payload_serializes_every_field_literally_on_post_and_get_without_auditing_get() {
    let ready = ready_renamed(vec![Seed {
        id: PROVIDER,
        name: GRACE_NAME,
        service: Service::Open,
        user_id: Some(GRACE),
    }])
    .await;
    ready
        .store
        .call(|db| {
            db.conn()
                .execute(
                    "INSERT INTO user_role (id, user_id, role_id, effective_from) \
                     SELECT '01JS0000000000000000000040', ?1, id, '2020-01-01' \
                     FROM role WHERE template_key = ?2",
                    (GRACE, AGENT_TEMPLATE),
                )
                .unwrap();
        })
        .await
        .unwrap();
    let expected = json!({
        "user_id": GRACE,
        "user_name": "Renamed Clinician",
        "provider_id": PROVIDER,
        "provider_name": GRACE_NAME,
        "server_now": "2026-11-04T02:00:00.000Z",
        "held_anywhere": ["patient.view", "schedule.view"],
        "idle_lock_minutes": 10,
    });
    let opened = send(&ready.app, sign_in(GRACE)).await;
    assert_eq!(opened.status, StatusCode::OK);
    assert_eq!(opened.json(), expected);
    let audits_before: i64 = ready
        .store
        .call(|db| {
            db.conn()
                .query_row("SELECT COUNT(*) FROM audit_event", [], |row| row.get(0))
                .unwrap()
        })
        .await
        .unwrap();
    let read = send(&ready.app, get_session(&opened.session_pair())).await;
    assert_eq!(read.status, StatusCode::OK);
    assert_eq!(read.json(), expected);
    let audits_after: i64 = ready
        .store
        .call(|db| {
            db.conn()
                .query_row("SELECT COUNT(*) FROM audit_event", [], |row| row.get(0))
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(audits_after, audits_before);
}

#[tokio::test]
async fn demo_owner_session_lists_the_twenty_owner_permissions_without_implications_on_post_and_get()
 {
    let (app, _store) = demo_app();
    let (posted, fetched) = session_post_and_get(&app, DEMO_OWNER_USER_ID).await;
    let expected = json!([
        "breakglass.review",
        "chart.view",
        "chart.view_summary",
        "claim.view",
        "import.run",
        "money.close_period",
        "money.view_ledger",
        "note.view",
        "patient.merge",
        "patient.view",
        "phi.export",
        "phi.view_identifiers",
        "report.financial",
        "report.production",
        "schedule.view",
        "security.admin",
        "security.audit_view",
        "setup.catalog",
        "setup.fees",
        "setup.office",
        "users.manage",
    ]);
    assert_eq!(posted["held_anywhere"], expected);
    assert_eq!(fetched["held_anywhere"], expected);
}

#[tokio::test]
async fn stock_front_desk_and_demo_user_with_overrides_reflect_role_and_grant_overrides() {
    let (app, _store) = demo_app();
    let (stock_post, stock_get) = session_post_and_get(&app, DEMO_STOCK_FRONT_DESK_USER_ID).await;
    let expected_stock = json!([
        "breakglass.use",
        "chart.view_summary",
        "claim.view",
        "money.adjust",
        "money.charge",
        "money.receive",
        "money.reverse_own",
        "money.view_ledger",
        "patient.edit",
        "patient.view",
        "phi.view_identifiers",
        "schedule.book",
        "schedule.flow",
        "schedule.view",
    ]);
    assert_eq!(stock_post["held_anywhere"], expected_stock);
    assert_eq!(stock_get["held_anywhere"], expected_stock);

    let (override_post, override_get) = session_post_and_get(&app, DEMO_USER_ID).await;
    let expected_with_overrides = json!([
        "breakglass.use",
        "chart.record",
        "chart.view",
        "chart.view_summary",
        "claim.view",
        "money.adjust",
        "money.charge",
        "money.receive",
        "money.reverse_own",
        "money.view_ledger",
        "patient.edit",
        "patient.view",
        "phi.view_identifiers",
        "schedule.book",
        "schedule.flow",
        "schedule.view",
    ]);
    assert_eq!(override_post["held_anywhere"], expected_with_overrides);
    assert_eq!(override_get["held_anywhere"], expected_with_overrides);
}

#[tokio::test]
async fn a_deny_override_removes_a_template_permission_from_session_held_anywhere() {
    let (app, store) = demo_app();
    store
        .call(|db| {
            access::add_override(
                db,
                &owner_command("deny-schedule-view"),
                &NewOverride {
                    user_id: DEMO_STOCK_FRONT_DESK_USER_ID,
                    permission: Permission::ScheduleView,
                    effect: OverrideEffect::Deny,
                    reason: "temporarily removing schedule view",
                    permanent_reason: None,
                },
            )
            .unwrap();
        })
        .await
        .unwrap();
    let (posted, fetched) = session_post_and_get(&app, DEMO_STOCK_FRONT_DESK_USER_ID).await;
    let expected = json!([
        "breakglass.use",
        "chart.view_summary",
        "claim.view",
        "money.adjust",
        "money.charge",
        "money.receive",
        "money.reverse_own",
        "money.view_ledger",
        "patient.edit",
        "patient.view",
        "phi.view_identifiers",
        "schedule.book",
        "schedule.flow",
    ]);
    assert_eq!(posted["held_anywhere"], expected);
    assert_eq!(fetched["held_anywhere"], expected);
}

#[tokio::test]
async fn a_deactivated_user_is_refused_on_post_and_get_session() {
    let (app, store) = demo_app();
    let opened = send(&app, sign_in(DEMO_STOCK_FRONT_DESK_USER_ID)).await;
    assert_eq!(opened.status, StatusCode::OK);
    let cookie = opened.session_pair();
    assert_eq!(
        send(&app, get_session(&cookie)).await.status,
        StatusCode::OK
    );

    store
        .call(|db| {
            access::deactivate_user(
                db,
                &owner_command("deactivate-stock-fd"),
                DEMO_STOCK_FRONT_DESK_USER_ID,
            )
            .unwrap();
        })
        .await
        .unwrap();

    let refused_get = send(&app, get_session(&cookie)).await;
    assert_eq!(refused_get.status, StatusCode::UNAUTHORIZED);
    assert_eq!(refused_get.json(), json!({ "error": "unauthenticated" }));

    let refused_post = send(&app, sign_in(DEMO_STOCK_FRONT_DESK_USER_ID)).await;
    assert_eq!(refused_post.status, StatusCode::UNAUTHORIZED);
    assert_eq!(refused_post.json(), json!({ "error": "unauthenticated" }));
    assert!(refused_post.set_cookie.is_none());
}
