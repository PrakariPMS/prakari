use api::app::{AppState, Mode, router};
use api::startup;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use prakari::api_clients::{self, NewApiClient};
use prakari::commands::CommandRequest;
use prakari::dates::date_text;
use prakari::demo::{DEMO_MANAGER_USER_ID, DEMO_OFFICE_ID};
use prakari::local_time;
use serde_json::{Value, json};
use tower::ServiceExt;

struct Reply {
    status: StatusCode,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }

    fn text(&self) -> String {
        String::from_utf8(self.body.clone()).unwrap()
    }
}

struct World {
    app: Router,
    store: api::store::Store,
}

impl World {
    async fn new() -> Self {
        let store = startup::every_day_demo_store().unwrap();
        let app = router(AppState::new(store.clone(), Mode::Demo), None);
        Self { app, store }
    }

    async fn send(&self, request: Request<Body>) -> (Reply, Option<String>) {
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let cookie = headers.get(header::SET_COOKIE).map(|value| {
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
        (Reply { status, body }, cookie)
    }

    async fn sign_in(&self, user_id: &str) -> String {
        let req = Request::builder()
            .method(Method::POST)
            .uri("/api/session")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json!({ "user_id": user_id }).to_string()))
            .unwrap();
        let (reply, cookie) = self.send(req).await;
        assert_eq!(reply.status, StatusCode::OK);
        cookie.unwrap()
    }

    async fn user_with(&self, user_id: &'static str, permissions: &[&'static str]) -> String {
        let perms: Vec<&'static str> = permissions.to_vec();
        self.store
            .call(move |db| {
                let conn = db.conn();
                conn.execute(
                    "INSERT INTO user (id, name) VALUES (?1, 'Analytics User')",
                    [user_id],
                )
                .unwrap();
                conn.execute(
                    "INSERT INTO role (id, name) VALUES (?1, 'Analytics Role')",
                    [user_id],
                )
                .unwrap();
                conn.execute(
                    "INSERT INTO user_role (id, user_id, role_id, effective_from) \
                     VALUES (?1, ?1, ?1, '2000-01-01')",
                    [user_id],
                )
                .unwrap();
                for perm in perms {
                    conn.execute(
                        "INSERT INTO role_permission (role_id, permission) VALUES (?1, ?2)",
                        [user_id, perm],
                    )
                    .unwrap();
                }
            })
            .await
            .unwrap();
        self.sign_in(user_id).await
    }

    async fn get(&self, path: &str, cookie: &str) -> Reply {
        let req = Request::builder()
            .method(Method::GET)
            .uri(path)
            .header(header::COOKIE, cookie)
            .body(Body::empty())
            .unwrap();
        self.send(req).await.0
    }

    async fn post_json(&self, path: &str, cookie: &str, body: Value) -> Reply {
        let req = Request::builder()
            .method(Method::POST)
            .uri(path)
            .header(header::COOKIE, cookie)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        self.send(req).await.0
    }
}

#[tokio::test]
async fn analytics_goals_huddle_scorecard_and_accounting_summary_endpoints_and_rbac_work() {
    let world = World::new().await;
    let owner_id = world
        .store
        .call(|db| prakari::users::owner_user_id(db).unwrap().unwrap())
        .await
        .unwrap();
    let owner = world.sign_in(&owner_id).await;
    let manager = world.sign_in(DEMO_MANAGER_USER_ID).await;
    let prod_only = world
        .user_with("01JD000000000000000000A001", &["report.production"])
        .await;
    let sched_only = world
        .user_with("01JD000000000000000000A002", &["schedule.view"])
        .await;

    // 1. Analytics goals: manager sets & reads; non-SetupOffice user cannot POST
    let initial_goals = world.get("/api/practice/analytics-goals", &prod_only).await;
    assert_eq!(initial_goals.status, StatusCode::OK);
    assert!(initial_goals.json()["monthly_production_goal_cents"].is_null());

    let denied_post = world
        .post_json(
            "/api/practice/analytics-goals",
            &prod_only,
            json!({ "monthly_production_goal_cents": 500000 }),
        )
        .await;
    assert_eq!(denied_post.status, StatusCode::FORBIDDEN);

    let invalid_post = world
        .post_json(
            "/api/practice/analytics-goals",
            &owner,
            json!({ "collection_rate_target_pct": 101 }),
        )
        .await;
    assert_eq!(invalid_post.status, StatusCode::BAD_REQUEST);
    assert_eq!(invalid_post.json()["error"], "invalid_analytics_goals");

    let saved_goals = world
        .post_json(
            "/api/practice/analytics-goals",
            &owner,
            json!({
                "idempotency_key": "api-analytics-goals-1",
                "monthly_production_goal_cents": 1500000,
                "collection_rate_target_pct": 97,
                "hygiene_reappointment_target_pct": 85
            }),
        )
        .await;
    assert_eq!(saved_goals.status, StatusCode::OK);
    assert_eq!(saved_goals.json()["monthly_production_goal_cents"], 1500000);
    assert_eq!(saved_goals.json()["collection_rate_target_pct"], 97);

    // 2. Morning huddle: schedule.view allowed, report.production-only forbidden
    let today = world
        .store
        .call(|db| local_time::local_today(db, DEMO_OFFICE_ID).unwrap())
        .await
        .unwrap();
    let today_str = date_text(today);
    let huddle_denied = world
        .get(
            &format!("/api/huddle?office_id={DEMO_OFFICE_ID}&date={today_str}"),
            &prod_only,
        )
        .await;
    assert_eq!(huddle_denied.status, StatusCode::FORBIDDEN);

    let huddle_ok = world
        .get(
            &format!("/api/huddle?office_id={DEMO_OFFICE_ID}"),
            &sched_only,
        )
        .await;
    assert_eq!(huddle_ok.status, StatusCode::OK);
    assert_eq!(huddle_ok.json()["office_id"], DEMO_OFFICE_ID);
    assert_eq!(huddle_ok.json()["date"], today_str);
    assert!(huddle_ok.json()["yesterday"]["date"].is_string());

    // 3. Practice scorecard: manager sees financial KPIs; prod_only omits them; sched_only forbidden
    let scorecard_denied = world.get("/api/scorecard", &sched_only).await;
    assert_eq!(scorecard_denied.status, StatusCode::FORBIDDEN);

    let scorecard_mgr = world
        .get("/api/scorecard?period=trailing_90_days", &manager)
        .await;
    assert_eq!(scorecard_mgr.status, StatusCode::OK);
    assert_eq!(scorecard_mgr.json()["includes_financial"], true);
    assert_eq!(
        scorecard_mgr.json()["goals"]["monthly_production_goal_cents"],
        1500000
    );

    let scorecard_prod = world
        .get("/api/scorecard?period=last_12_months", &prod_only)
        .await;
    assert_eq!(scorecard_prod.status, StatusCode::OK);
    assert_eq!(scorecard_prod.json()["includes_financial"], false);
    assert!(scorecard_prod.json()["net_collections_cents"]["current"].is_null());

    // Unknown query parameter rejected
    let bogus = world.get("/api/scorecard?bogus=1", &manager).await;
    assert_eq!(bogus.status, StatusCode::BAD_REQUEST);

    // 4. Accounting summary report (JSON & CSV)
    let acct_json = world
        .get(
            "/api/reports/accounting_summary?period=last_month",
            &manager,
        )
        .await;
    assert_eq!(acct_json.status, StatusCode::OK);
    assert_eq!(acct_json.json()["name"], "accounting_summary");

    let acct_csv = world
        .get(
            "/api/reports/accounting_summary?period=last_month&format=csv",
            &manager,
        )
        .await;
    assert_eq!(acct_csv.status, StatusCode::OK);
    assert!(
        acct_csv
            .text()
            .starts_with("Account,Role,Basis,Period status,Debits,Credits,Net activity\r\n")
    );

    // Accounting summary requires ReportFinancial
    let acct_denied = world
        .get(
            "/api/reports/accounting_summary?period=last_month",
            &prod_only,
        )
        .await;
    assert_eq!(acct_denied.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn mcp_huddle_and_scorecard_tools_enforce_scopes_and_return_payloads() {
    let world = World::new().await;
    let token = world
        .store
        .call(|db| {
            let actor = "01JD000000000000000000A010";
            db.conn()
                .execute(
                    "INSERT INTO user (id, name) VALUES (?1, 'MCP Analytics User')",
                    [actor],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO role (id, name) VALUES ('mcp-analytics-role', 'MCP Analytics')",
                    [],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO user_role (id, user_id, role_id, effective_from) \
                     VALUES ('mcp-analytics-ur', ?1, 'mcp-analytics-role', '2000-01-01')",
                    [actor],
                )
                .unwrap();
            for perm in ["schedule.view", "report.production", "report.financial"] {
                db.conn()
                    .execute(
                        "INSERT INTO role_permission (role_id, permission) \
                         VALUES ('mcp-analytics-role', ?1)",
                        [perm],
                    )
                    .unwrap();
            }
            let creator = prakari::users::owner_user_id(db).unwrap().unwrap();
            api_clients::create_api_client(
                db,
                &CommandRequest {
                    user_id: &creator,
                    idempotency_key: "mcp-analytics-client",
                    request_hash: "mcp-analytics-client",
                },
                &NewApiClient {
                    name: "MCP Analytics Client",
                    scopes: &["schedule.view", "report.production"],
                    office_id: Some(DEMO_OFFICE_ID),
                    acting_user_id: Some(actor),
                    rate_limit_per_minute: Some(60),
                    sandbox: false,
                },
            )
            .unwrap()
            .token
            .unwrap()
        })
        .await
        .unwrap();

    for (name, args) in [
        ("get_morning_huddle", json!({})),
        (
            "get_practice_scorecard",
            json!({ "period": "trailing_90_days" }),
        ),
    ] {
        let req = Request::builder()
            .method(Method::POST)
            .uri("/mcp")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .body(Body::from(
                json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "tools/call",
                    "params": {
                        "name": name,
                        "arguments": args,
                    }
                })
                .to_string(),
            ))
            .unwrap();
        let (reply, _) = world.send(req).await;
        assert_eq!(reply.status, StatusCode::OK, "{name}");
        let body = reply.json();
        assert!(body.get("error").is_none(), "{name} returned error: {body}");
        assert!(
            body["result"]["structuredContent"].is_object() || body["result"]["content"].is_array(),
            "{name} missing tool result: {body}"
        );
    }
}
