use api::app::{AppState, Mode, router};
use api::startup;
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use chrono::{Datelike, Days, Months, NaiveDate};
use prakari::charges;
use prakari::clinical::{self, AnatomicalTargetInput, CompletedProcedure};
use prakari::commands::CommandRequest;
use prakari::dates::date_text;
use prakari::demo::{DEMO_BILLING_USER_ID, DEMO_MANAGER_USER_ID, DEMO_OFFICE_ID, EVERY_WEEKDAY};
use prakari::local_time;
use serde_json::{Value, json};
use tower::ServiceExt;

const PRODUCTION_READER: &str = "01JD00000000000000000R0001";
const FINANCIAL_READER: &str = "01JD00000000000000000R0002";
const SCHEDULE_READER: &str = "01JD00000000000000000R0003";
const LEDGER_READER: &str = "01JD00000000000000000R0003";
const CHART_READER: &str = "01JD00000000000000000R0004";
const UNLINKED_OWN_READER: &str = "01JD00000000000000000R0005";
const DEMO_DENTIST_USER: &str = "01JD0000000000000000000012";
const DEMO_HYGIENIST_USER: &str = "01JD0000000000000000000017";
const DEMO_DENTIST_PROVIDER: &str = "01JD0000000000000000000030";
const DEMO_HYGIENIST_PROVIDER: &str = "01JD0000000000000000000031";
const REACTIVATION_MONTHS_AGO: u32 = 27;
const REACTIVATION_WALK_DAYS: u64 = 6;
const SEEDED_BILLING_DENIALS: usize = 0;
const EVERYTHING: &str = "from=2000-01-01&to=2099-12-31";

const AUDIT_READER: &str = "01JD00000000000000000R0006";
const DEMO_OWNER_USER: &str = "01JD0000000000000000000013";

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }

    fn text(&self) -> String {
        String::from_utf8(self.body.clone()).unwrap()
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|value| value.to_str().ok())
    }
}

struct World {
    app: Router,
    store: Store,
}

impl World {
    async fn new() -> World {
        let store = startup::every_day_demo_store().unwrap();
        let app = router(AppState::new(store.clone(), Mode::Demo), None);
        World { app, store }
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
        (
            Reply {
                status,
                headers,
                body,
            },
            cookie,
        )
    }

    async fn user_with(&self, user_id: &'static str, permission: &'static str) -> String {
        self.store
            .call(move |db| {
                let conn = db.conn();
                conn.execute(
                    "INSERT INTO user (id, name) VALUES (?1, 'Report reader')",
                    [user_id],
                )
                .unwrap();
                conn.execute(
                    "INSERT INTO role (id, name) VALUES (?1, 'Reader')",
                    [user_id],
                )
                .unwrap();
                conn.execute(
                    "INSERT INTO user_role (id, user_id, role_id, effective_from) \
                     VALUES (?1, ?1, ?1, '2000-01-01')",
                    [user_id],
                )
                .unwrap();
                conn.execute(
                    "INSERT INTO role_permission (role_id, permission) VALUES (?1, ?2)",
                    [user_id, permission],
                )
                .unwrap();
            })
            .await
            .unwrap();
        let request = Request::builder()
            .method(Method::POST)
            .uri("/api/session")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json!({ "user_id": user_id }).to_string()))
            .unwrap();
        let (reply, cookie) = self.send(request).await;
        assert_eq!(reply.status, StatusCode::OK);
        cookie.unwrap()
    }

    async fn sign_in(&self, user_id: &str) -> String {
        let request = Request::builder()
            .method(Method::POST)
            .uri("/api/session")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json!({ "user_id": user_id }).to_string()))
            .unwrap();
        let (reply, cookie) = self.send(request).await;
        assert_eq!(reply.status, StatusCode::OK);
        cookie.unwrap()
    }

    async fn audit_rows(&self) -> i64 {
        self.store
            .call(|db| {
                db.conn()
                    .query_row("SELECT COUNT(*) FROM audit_event", [], |row| row.get(0))
                    .unwrap()
            })
            .await
            .unwrap()
    }

    async fn chart_and_patient(&self, chart_number: &'static str) -> (String, String) {
        self.store
            .call(move |db| {
                db.conn()
                    .query_row(CHART_NUMBER_SQL, [chart_number], |row| {
                        Ok((row.get(0)?, row.get(1)?))
                    })
                    .unwrap()
            })
            .await
            .unwrap()
    }

    async fn get(&self, path: &str, cookie: &str) -> Reply {
        let request = Request::builder()
            .method(Method::GET)
            .uri(path)
            .header(header::COOKIE, cookie)
            .body(Body::empty())
            .unwrap();
        self.send(request).await.0
    }
}

#[tokio::test]
async fn the_index_lists_production_with_its_key_group_default_period_and_filters() {
    let world = World::new().await;
    let cookie = world
        .user_with(PRODUCTION_READER, "report.production")
        .await;
    let reply = world.get("/api/reports", &cookie).await;
    assert_eq!(reply.status, StatusCode::OK);
    let entries = reply.json();
    let entries = entries.as_array().unwrap();
    let production = entries
        .iter()
        .find(|entry| entry["name"] == "production")
        .unwrap();
    assert_eq!(
        production,
        &json!({
            "name": "production",
            "key": "p",
            "title": "Production",
            "group": "production",
            "default_period": "this_month",
            "filters": ["group_by"],
            "required_filters": [],
            "group_by": [
                {"value": "provider", "label": "By provider"},
                {"value": "month", "label": "By month"},
                {"value": "office", "label": "By location"},
                {"value": "office_provider", "label": "By provider within location"},
                {"value": "consolidated", "label": "Consolidated"},
            ],
        })
    );
    assert_eq!(
        entries
            .iter()
            .filter(|entry| entry["name"] == "payer_variance" || entry["name"] == "denials")
            .cloned()
            .collect::<Vec<_>>(),
        Vec::<Value>::new()
    );
}

#[tokio::test]
async fn the_index_lists_unconfirmed_and_emergency_visits_for_a_schedule_view_holder_who_holds_no_other_report()
 {
    let world = World::new().await;
    let cookie = world.user_with(SCHEDULE_READER, "schedule.view").await;
    let reply = world.get("/api/reports", &cookie).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        reply.json(),
        json!([
            {
                "name": "unconfirmed",
                "key": "u",
                "title": "Unconfirmed call list",
                "group": "worklist",
                "default_period": null,
                "filters": [],
                "required_filters": [],
                "group_by": [],
            },
            {
                "name": "emergency_visits",
                "key": "y",
                "title": "Emergency visits",
                "group": "schedule",
                "default_period": "this_month",
                "filters": [],
                "required_filters": [],
                "group_by": [],
            },
            {
                "name": "lab_cases",
                "key": "l",
                "title": "Lab cases",
                "group": "worklist",
                "default_period": null,
                "filters": ["group_by"],
                "required_filters": [],
                "group_by": [
                    {"value": "dentist", "label": "By dentist"},
                    {"value": "lab", "label": "By lab"},
                    {"value": "month", "label": "By month"},
                ],
            },
            {
                "name": "recall_outreach",
                "key": "k",
                "title": "Recall outreach",
                "group": "schedule",
                "default_period": null,
                "filters": ["group_by", "user_id"],
                "required_filters": [],
                "group_by": [
                    {"value": "stopped", "label": "Outreach stopped"},
                    {"value": "effectiveness", "label": "Effectiveness"},
                    {"value": "campaign", "label": "Campaign eligible"},
                ],
            },
            {
                "name": "schedule_calls",
                "key": "z",
                "title": "Schedule change call list",
                "group": "worklist",
                "default_period": null,
                "filters": [],
                "required_filters": [],
                "group_by": [],
            },
            {
                "name": "referrals",
                "key": "2",
                "title": "Referrals",
                "group": "worklist",
                "default_period": null,
                "filters": [],
                "required_filters": [],
                "group_by": [],
            },
            {
                "name": "overdue_tasks",
                "key": "3",
                "title": "Overdue tasks",
                "group": "worklist",
                "default_period": null,
                "filters": [],
                "required_filters": [],
                "group_by": [],
            },
        ])
    );
}

#[tokio::test]
async fn the_index_lists_emergency_visits_with_key_y_group_schedule_and_this_month_as_default() {
    let world = World::new().await;
    let schedule = world.user_with(SCHEDULE_READER, "schedule.view").await;
    let financial = world.user_with(FINANCIAL_READER, "report.financial").await;
    let offered = world.get("/api/reports", &schedule).await;
    assert_eq!(offered.status, StatusCode::OK);
    assert_eq!(
        index_named(&offered.json(), "emergency_visits"),
        Some(json!({
            "name": "emergency_visits",
            "key": "y",
            "title": "Emergency visits",
            "group": "schedule",
            "default_period": "this_month",
            "filters": [],
            "required_filters": [],
            "group_by": [],
        }))
    );
    let hidden_index = world.get("/api/reports", &financial).await;
    assert_eq!(hidden_index.status, StatusCode::OK);
    assert_eq!(index_named(&hidden_index.json(), "emergency_visits"), None);
    let before = world.audit_rows().await;
    let hidden = world.get("/api/reports/emergency_visits", &financial).await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND);
    assert_eq!(hidden.json(), json!({ "error": "not_found" }));
    assert_eq!(world.audit_rows().await, before + 1);
    let reply = world.get("/api/reports/emergency_visits", &schedule).await;
    assert_eq!(reply.status, StatusCode::OK);
    let body = reply.json();
    assert_eq!(body["name"], "emergency_visits");
    assert_eq!(body["title"], "Emergency visits");
    assert_eq!(
        body["columns"],
        json!([
            {"key": "date", "label": "Date", "kind": "date", "basis": null, "phi": false},
            {"key": "time", "label": "Time", "kind": "text", "basis": null, "phi": false},
            {"key": "patient", "label": "Patient", "kind": "text", "basis": null, "phi": true},
            {"key": "provider", "label": "Provider", "kind": "text", "basis": null, "phi": false},
            {"key": "chair", "label": "Chair", "kind": "text", "basis": null, "phi": false},
            {"key": "status", "label": "Status", "kind": "text", "basis": null, "phi": false},
            {"key": "visits", "label": "Visits", "kind": "count", "basis": null, "phi": false},
        ])
    );
    let rows = body["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["cells"][2], "Amara Castellanos");
    assert_eq!(rows[0]["cells"][5], "Scheduled");
    assert_eq!(rows[0]["cells"][6], 1);
    assert_eq!(
        body["totals"],
        json!([null, null, null, null, null, null, 1])
    );
}

#[tokio::test]
async fn the_index_omits_what_the_caller_lacks_and_that_report_is_not_found_by_name() {
    let world = World::new().await;
    let cookie = world.user_with(FINANCIAL_READER, "report.financial").await;
    let index = world.get("/api/reports", &cookie).await;
    assert_eq!(index.status, StatusCode::OK);
    let entries = index.json();
    let entries = entries.as_array().unwrap();
    assert_eq!(
        entries
            .iter()
            .filter(|entry| {
                matches!(
                    entry["name"].as_str(),
                    Some("production" | "payer_variance" | "denials")
                )
            })
            .cloned()
            .collect::<Vec<_>>(),
        Vec::<Value>::new()
    );
    let hidden = world.get("/api/reports/production", &cookie).await;
    let unknown = world.get("/api/reports/nonesuch", &cookie).await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND);
    assert_eq!(hidden.json(), json!({ "error": "not_found" }));
    assert_eq!(unknown.status, hidden.status);
    assert_eq!(unknown.body, hidden.body);
}

#[tokio::test]
async fn an_unknown_report_name_is_not_found_for_a_caller_who_may_read_reports() {
    let world = World::new().await;
    let cookie = world
        .user_with(PRODUCTION_READER, "report.production")
        .await;
    let reply = world.get("/api/reports/nonesuch", &cookie).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(reply.json(), json!({ "error": "not_found" }));
}

#[tokio::test]
async fn exactly_one_explicit_date_is_a_bad_request_naming_the_missing_one() {
    let world = World::new().await;
    let cookie = world
        .user_with(PRODUCTION_READER, "report.production")
        .await;
    for (query, missing) in [("from=2026-10-01", "to"), ("to=2026-10-31", "from")] {
        let reply = world
            .get(&format!("/api/reports/production?{query}"), &cookie)
            .await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{query}");
        assert_eq!(
            reply.json(),
            json!({
                "error": "invalid_query",
                "message": format!("Give {missing} as well: explicit dates need both from and to."),
            }),
            "{query}"
        );
    }
}

#[tokio::test]
async fn a_hidden_report_leaves_one_denied_audit_row_naming_the_permission_and_an_unknown_one_none()
{
    let world = World::new().await;
    let cookie = world.user_with(FINANCIAL_READER, "report.financial").await;
    let before = world.audit_rows().await;
    world.get("/api/reports/nonesuch", &cookie).await;
    assert_eq!(world.audit_rows().await, before);
    world.get("/api/reports/production", &cookie).await;
    assert_eq!(world.audit_rows().await, before + 1);
    let last: (Option<String>, String) = world
        .store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT permission, outcome FROM audit_event ORDER BY position DESC LIMIT 1",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(
        last,
        (
            Some("report.own_production".to_string()),
            "denied".to_string()
        )
    );
}

#[tokio::test]
async fn the_index_and_detail_both_read_permissions_on_the_report_connection() {
    let world = World::new().await;
    let cookie = world
        .user_with(PRODUCTION_READER, "report.production")
        .await;
    world
        .store
        .call(|db| {
            db.conn()
                .execute_batch(
                    "CREATE TEMP TABLE user_role AS SELECT * FROM main.user_role WHERE 0",
                )
                .unwrap();
        })
        .await
        .unwrap();
    let index = world.get("/api/reports", &cookie).await;
    assert_eq!(index.status, StatusCode::OK);
    assert_eq!(index.json()[0]["name"], "production");
    let detail = world.get("/api/reports/production", &cookie).await;
    assert_eq!(detail.status, StatusCode::OK);
    assert_eq!(detail.json()["name"], "production");
}

#[tokio::test]
async fn a_report_is_returned_only_after_its_success_audit_commits() {
    let world = World::new().await;
    let cookie = world
        .user_with(PRODUCTION_READER, "report.production")
        .await;
    let before = world.audit_rows().await;
    assert_eq!(
        world.get("/api/reports", &cookie).await.status,
        StatusCode::OK
    );
    assert_eq!(world.audit_rows().await, before);
    assert_eq!(
        world.get("/api/reports/production", &cookie).await.status,
        StatusCode::OK
    );
    assert_eq!(world.audit_rows().await, before + 1);
    world.store.call(|db| {
        let last: (String, String, String, String) = db.conn().query_row(
            "SELECT user_id, action, target_table, outcome FROM audit_event ORDER BY position DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        ).unwrap();
        assert_eq!(last, (PRODUCTION_READER.into(), "production".into(), "practice".into(), "success".into()));
        db.conn().execute_batch(
            "CREATE TRIGGER refuse_report_audit BEFORE INSERT ON audit_event
             WHEN NEW.action = 'production' BEGIN SELECT RAISE(ABORT, 'audit unavailable'); END"
        ).unwrap();
    }).await.unwrap();
    let reply = world.get("/api/reports/production", &cookie).await;
    assert_eq!(reply.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(reply.json().get("rows").is_none());
    assert_eq!(world.audit_rows().await, before + 1);
}

#[tokio::test]
async fn a_disconnected_request_still_audits_its_admitted_report() {
    use std::future::{Future, poll_fn};
    use std::task::Poll;
    use std::time::Duration;

    let world = World::new().await;
    let cookie = world
        .user_with(PRODUCTION_READER, "report.production")
        .await;
    let before = world.audit_rows().await;
    let limit = Duration::from_secs(10);
    let (started, waiting) = tokio::sync::oneshot::channel();
    let (release, held) = std::sync::mpsc::channel();
    let store = world.store.clone();
    let blocker = tokio::spawn(async move {
        store
            .report(move |_| {
                started.send(()).unwrap();
                held.recv_timeout(limit).unwrap();
                Ok::<_, prakari::db::DbError>(())
            })
            .await
            .unwrap()
            .unwrap();
    });
    waiting.await.unwrap();
    let mut response = Box::pin(world.get("/api/reports/production", &cookie));
    assert!(poll_fn(|cx| Poll::Ready(response.as_mut().poll(cx).is_pending())).await);
    world.store.read_auth(true, |_| ()).await.unwrap();
    assert!(poll_fn(|cx| Poll::Ready(response.as_mut().poll(cx).is_pending())).await);
    drop(response);
    release.send(()).unwrap();
    blocker.await.unwrap();
    tokio::time::timeout(limit, async {
        while world.audit_rows().await == before {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(world.audit_rows().await, before + 1);
}

#[tokio::test]
async fn a_report_needs_a_session() {
    let world = World::new().await;
    let request = Request::builder()
        .method(Method::GET)
        .uri("/api/reports")
        .body(Body::empty())
        .unwrap();
    assert_eq!(world.send(request).await.0.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_filter_the_report_does_not_declare_or_an_unknown_parameter_is_a_bad_request() {
    let world = World::new().await;
    let cookie = world
        .user_with(PRODUCTION_READER, "report.production")
        .await;
    for undeclared in ["provider_id=x", "carrier_id=x", "weekday=monday"] {
        let reply = world
            .get(&format!("/api/reports/production?{undeclared}"), &cookie)
            .await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{undeclared}");
        assert_eq!(reply.json(), json!({ "error": "invalid_query" }));
    }
    for unknown in ["misspelt=1"] {
        let reply = world
            .get(&format!("/api/reports/production?{unknown}"), &cookie)
            .await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{unknown}");
        assert_eq!(reply.json(), json!({ "error": "malformed_body" }));
    }
    for bad_format in ["format=xml", "format=json", "format=pdf"] {
        let reply = world
            .get(&format!("/api/reports/production?{bad_format}"), &cookie)
            .await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{bad_format}");
        assert_eq!(reply.json(), json!({ "error": "invalid_query" }));
    }
    let bad_period = world
        .get("/api/reports/production?period=fortnight", &cookie)
        .await;
    assert_eq!(bad_period.status, StatusCode::BAD_REQUEST);
    assert_eq!(bad_period.json(), json!({ "error": "invalid_query" }));
}

#[tokio::test]
async fn a_from_after_the_to_and_an_unparseable_date_are_invalid_dates() {
    let world = World::new().await;
    let cookie = world
        .user_with(PRODUCTION_READER, "report.production")
        .await;
    for query in ["from=2026-11-30&to=2026-11-01", "from=11/01/2026"] {
        let reply = world
            .get(&format!("/api/reports/production?{query}"), &cookie)
            .await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{query}");
        assert_eq!(reply.json(), json!({ "error": "invalid_date" }), "{query}");
    }
}

#[tokio::test]
async fn production_serves_labelled_columns_cents_and_a_drill_whose_totals_equal_the_row() {
    let world = World::new().await;
    let cookie = world
        .user_with(PRODUCTION_READER, "report.production")
        .await;
    let reply = world
        .get(&format!("/api/reports/production?{EVERYTHING}"), &cookie)
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    let report = reply.json();
    assert_eq!(report["name"], "production");
    assert_eq!(report["drilled"], false);
    assert_eq!(report["period"]["from"], "2000-01-01");
    assert_eq!(report["period"]["to"], "2099-12-31");
    assert!(report["generated_at"].as_str().unwrap().ends_with('Z'));
    let labels: Vec<&str> = report["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|column| column["label"].as_str().unwrap())
        .collect();
    assert_eq!(labels, ["Provider", "Gross", "Adjustments", "Net"]);
    let rows = report["rows"].as_array().unwrap();
    assert!(!rows.is_empty());
    for row in rows {
        let cells = row["cells"].as_array().unwrap();
        assert!(cells[1].is_i64() && cells[2].is_i64() && cells[3].is_i64());
        let drill = row["drill"].as_str().unwrap();
        let lines = world
            .get(
                &format!("/api/reports/production?{EVERYTHING}&drill={drill}"),
                &cookie,
            )
            .await
            .json();
        assert_eq!(lines["drilled"], true);
        assert_eq!(lines["totals"].as_array().unwrap()[4..7], cells[1..4]);
        for line in lines["rows"].as_array().unwrap() {
            assert_eq!(line["key"].as_str().unwrap().len(), 26);
        }
    }
    let all = world
        .get(
            &format!(
                "/api/reports/production?{EVERYTHING}&drill={}",
                report["totals_drill"].as_str().unwrap()
            ),
            &cookie,
        )
        .await
        .json();
    assert_eq!(
        all["totals"].as_array().unwrap()[4..7],
        report["totals"].as_array().unwrap()[1..4]
    );
}

#[tokio::test]
async fn the_patient_audit_report_is_indexed_only_for_audit_viewers_and_needs_a_patient() {
    const DEMO_OWNER: &str = "01JD0000000000000000000013";
    let world = World::new().await;
    let owner = world.sign_in(DEMO_OWNER).await;
    let front = world
        .sign_in(prakari::demo::DEMO_STOCK_FRONT_DESK_USER_ID)
        .await;
    let patient_id: String = world
        .store
        .call(|db| {
            db.conn()
                .query_row("SELECT id FROM patient ORDER BY id LIMIT 1", [], |row| {
                    row.get(0)
                })
                .unwrap()
        })
        .await
        .unwrap();
    let owner_index = world.get("/api/reports", &owner).await.json();
    let audit_entry = owner_index
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == "patient_audit")
        .unwrap();
    assert_eq!(
        audit_entry,
        &json!({
            "name": "patient_audit",
            "key": "a",
            "title": "Patient audit trail",
            "group": "security",
            "default_period": "this_month",
            "filters": ["patient_id", "user_id"],
            "required_filters": ["patient_id"],
            "group_by": [],
        })
    );
    let front_index = world.get("/api/reports", &front).await.json();
    assert_eq!(
        front_index
            .as_array()
            .unwrap()
            .iter()
            .filter(|entry| entry["name"] == "patient_audit")
            .cloned()
            .collect::<Vec<_>>(),
        Vec::<Value>::new()
    );
    let missing = world.get("/api/reports/patient_audit", &owner).await;
    assert_eq!(missing.status, StatusCode::BAD_REQUEST);
    assert_eq!(missing.json(), json!({ "error": "invalid_query" }));
    let unknown = world
        .get(
            "/api/reports/patient_audit?patient_id=01JA0000000000000000000999",
            &owner,
        )
        .await;
    assert_eq!(unknown.status, StatusCode::BAD_REQUEST);
    assert_eq!(unknown.json(), json!({ "error": "invalid_query" }));
    let seen = world
        .get(
            &format!(
                "/api/reports/patient_audit?patient_id={patient_id}&from=2000-01-01&to=2099-12-31"
            ),
            &owner,
        )
        .await;
    assert_eq!(seen.status, StatusCode::OK);
    let body = seen.json();
    let columns: Vec<(String, String)> = body["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|column| {
            (
                column["key"].as_str().unwrap().to_string(),
                column["label"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        columns,
        [
            ("when", "When"),
            ("user", "User"),
            ("action", "Action"),
            ("record", "Record"),
            ("field", "Field"),
            ("before", "Before"),
            ("after", "After"),
            ("outcome", "Outcome"),
            ("permission", "Missing permission"),
        ]
        .map(|(key, label)| (key.to_string(), label.to_string()))
    );
    let before = world.audit_rows().await;
    let hidden = world
        .get(
            &format!("/api/reports/patient_audit?patient_id={patient_id}"),
            &front,
        )
        .await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND);
    assert_eq!(hidden.json(), json!({ "error": "not_found" }));
    assert_eq!(world.audit_rows().await, before + 1);
    let last: (String, String, Option<String>) = world
        .store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT action, outcome, permission FROM audit_event ORDER BY position DESC LIMIT 1",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(
        last,
        (
            "patient_audit".to_string(),
            "denied".to_string(),
            Some("security.audit_view".to_string()),
        )
    );
}

const CHART_NUMBER_SQL: &str = "SELECT chart.id, chart.patient_id FROM external_identifier \
     JOIN chart ON chart.patient_id = external_identifier.target_id AND chart.role = 'office' \
     WHERE external_identifier.entity_type = 'chart_number' AND external_identifier.raw_value = ?1";

#[tokio::test]
async fn a_billing_sessions_refused_notes_and_documents_requests_are_listed_as_denied_on_that_patients_audit_trail()
 {
    let world = World::new().await;
    let owner = world.sign_in(DEMO_OWNER_USER).await;
    let billing = world.sign_in(DEMO_BILLING_USER_ID).await;
    let (chart_id, patient_id) = world.chart_and_patient("C-1001").await;
    let (_, other_patient_id) = world.chart_and_patient("C-1004").await;
    let trail = |patient_id: String| {
        let world = &world;
        let owner = owner.clone();
        async move {
            let reply = world
                .get(
                    &format!(
                        "/api/reports/patient_audit?patient_id={patient_id}&from=2000-01-01&to=2099-12-31"
                    ),
                    &owner,
                )
                .await;
            assert_eq!(reply.status, StatusCode::OK);
            reply.json()["rows"].as_array().unwrap().clone()
        }
    };
    let denied_by_billing = |rows: &[Value]| {
        rows.iter()
            .filter(|row| row["cells"][1] == "Billing" && row["cells"][7] == "denied")
            .count()
    };
    let before = denied_by_billing(&trail(patient_id.clone()).await);
    assert_eq!(before, SEEDED_BILLING_DENIALS);

    let notes = world
        .get(&format!("/api/charts/{chart_id}/notes"), &billing)
        .await;
    assert_eq!(notes.status, StatusCode::FORBIDDEN);
    let documents = world
        .get(&format!("/api/charts/{chart_id}/documents"), &billing)
        .await;
    assert_eq!(documents.status, StatusCode::FORBIDDEN);

    let rows = trail(patient_id).await;
    assert_eq!(denied_by_billing(&rows), before + 2);
    let newest: Vec<Vec<Value>> = rows[..2]
        .iter()
        .map(|row| {
            let cells = row["cells"].as_array().unwrap();
            vec![
                cells[1].clone(),
                cells[2].clone(),
                cells[7].clone(),
                cells[8].clone(),
            ]
        })
        .collect();
    assert_eq!(
        newest,
        vec![
            vec![
                json!("Billing"),
                json!("chart_documents"),
                json!("denied"),
                json!("chart.view")
            ],
            vec![
                json!("Billing"),
                json!("chart_notes"),
                json!("denied"),
                json!("note.view")
            ],
        ]
    );
    assert_eq!(denied_by_billing(&trail(other_patient_id).await), 0);
}

fn reactivation_visit_on(today: NaiveDate) -> NaiveDate {
    let anchor = (0..=REACTIVATION_WALK_DAYS)
        .filter_map(|offset| today.checked_sub_days(Days::new(offset)))
        .find_map(|day| day.checked_sub_months(Months::new(REACTIVATION_MONTHS_AGO)))
        .unwrap_or(today);
    (0..=REACTIVATION_WALK_DAYS)
        .filter_map(|offset| anchor.checked_sub_days(Days::new(offset)))
        .find(|day| EVERY_WEEKDAY.contains(&day.weekday()))
        .unwrap_or(anchor)
}

#[tokio::test]
async fn reactivation_serves_five_labelled_columns_with_the_patient_column_marked_phi_and_audits_the_practice_and_the_patient_it_shows()
 {
    let world = World::new().await;
    let (today, stored) = world
        .store
        .call(|db| {
            let today = local_time::local_today(db, DEMO_OFFICE_ID).unwrap();
            let stored: String = db
                .conn()
                .query_row(
                    "SELECT substr(appointment.starts_local, 1, 10) FROM appointment \
                     JOIN chart ON chart.id = appointment.chart_id \
                     JOIN patient ON patient.id = chart.patient_id \
                     JOIN person ON person.id = patient.person_id \
                     WHERE person.first_name = 'Odette' AND person.last_name = 'Brandvold' \
                       AND appointment.status = 'completed'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            (today, stored)
        })
        .await
        .unwrap();
    let visit = date_text(reactivation_visit_on(today));
    assert_eq!(stored, visit);
    let cookie = world.user_with(LEDGER_READER, "money.view_ledger").await;
    let before = world.audit_rows().await;
    let reply = world.get("/api/reports/reactivation", &cookie).await;
    assert_eq!(reply.status, StatusCode::OK);
    let report = reply.json();
    assert_eq!(report["name"], "reactivation");
    assert_eq!(report["title"], "Reactivation");
    assert_eq!(report["period"], Value::Null);
    assert_eq!(report["totals_drill"], Value::Null);
    assert_eq!(report["drilled"], false);
    assert_eq!(
        report["columns"],
        json!([
            {"key": "patient", "label": "Patient", "kind": "text", "basis": null, "phi": true},
            {"key": "last_visit", "label": "Last visit", "kind": "date", "basis": null, "phi": false},
            {"key": "last_provider", "label": "Last provider", "kind": "text", "basis": null, "phi": false},
            {"key": "lifetime_production", "label": "Lifetime production", "kind": "money", "basis": "fees posted to production for this patient, all dates", "phi": false},
            {"key": "unscheduled_treatment", "label": "Unscheduled treatment", "kind": "money", "basis": "fees of accepted plan items not completed and not on a booked visit", "phi": false},
            {"key": "last_outreach", "label": "Last outreach", "kind": "date", "basis": null, "phi": false},
            {"key": "last_outcome", "label": "Outreach outcome", "kind": "text", "basis": null, "phi": false}
        ])
    );
    let rows = report["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["drill"], Value::Null);
    assert_eq!(rows[0]["key"], rows[0]["patient_id"]);
    assert_eq!(
        rows[0]["cells"],
        json!([
            "Brandvold, Odette",
            visit,
            "Dr. Naomi Abernathy",
            145_000,
            35_000,
            null,
            null
        ])
    );
    assert_eq!(
        report["totals"],
        json!([null, null, null, 145_000, 35_000, null, null])
    );
    assert_eq!(world.audit_rows().await, before + 2);
    let patient_id = rows[0]["patient_id"].as_str().unwrap().to_string();
    let practice_id: String = world
        .store
        .call(|db| {
            db.conn()
                .query_row("SELECT id FROM practice", [], |row| row.get(0))
                .unwrap()
        })
        .await
        .unwrap();
    let last_two: Vec<(String, String, String, String, Option<String>, String)> = world
        .store
        .call(|db| {
            db.conn()
                .prepare(
                    "SELECT user_id, action, target_table, target_id, patient_id, outcome \
                     FROM audit_event ORDER BY position DESC LIMIT 2",
                )
                .unwrap()
                .query_map([], |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                    ))
                })
                .unwrap()
                .map(Result::unwrap)
                .collect()
        })
        .await
        .unwrap();
    assert_eq!(
        last_two,
        vec![
            (
                LEDGER_READER.to_string(),
                "reactivation".to_string(),
                "patient".to_string(),
                patient_id.clone(),
                Some(patient_id),
                "success".to_string(),
            ),
            (
                LEDGER_READER.to_string(),
                "reactivation".to_string(),
                "practice".to_string(),
                practice_id,
                None,
                "success".to_string(),
            ),
        ]
    );
}

const PERIO_STAGE_ENTRY: &str = "perio_stage_changes";

fn index_named(index: &Value, name: &str) -> Option<Value> {
    index
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == name)
        .cloned()
}

#[tokio::test]
async fn the_index_offers_perio_stage_changes_to_a_reader_with_chart_view_and_not_to_one_without() {
    let world = World::new().await;
    let chart = world.user_with(CHART_READER, "chart.view").await;
    let financial = world.user_with(FINANCIAL_READER, "report.financial").await;
    let offered = world.get("/api/reports", &chart).await;
    assert_eq!(offered.status, StatusCode::OK);
    assert_eq!(
        index_named(&offered.json(), PERIO_STAGE_ENTRY),
        Some(json!({
            "name": "perio_stage_changes",
            "key": "g",
            "title": "Perio stage changes",
            "group": "clinical",
            "default_period": null,
            "filters": [],
            "required_filters": [],
            "group_by": [],
        }))
    );
    let hidden = world.get("/api/reports", &financial).await;
    assert_eq!(hidden.status, StatusCode::OK);
    assert_eq!(index_named(&hidden.json(), PERIO_STAGE_ENTRY), None);
}

#[tokio::test]
async fn reading_perio_stage_changes_without_chart_view_is_refused_and_audited_as_denied() {
    let world = World::new().await;
    let cookie = world.user_with(FINANCIAL_READER, "report.financial").await;
    let before = world.audit_rows().await;
    let hidden = world.get("/api/reports/perio_stage_changes", &cookie).await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND);
    assert_eq!(hidden.json(), json!({ "error": "not_found" }));
    assert_eq!(world.audit_rows().await, before + 1);
    let last: (String, String, Option<String>) = world
        .store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT action, outcome, permission FROM audit_event ORDER BY position DESC LIMIT 1",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(
        last,
        (
            "perio_stage_changes".to_string(),
            "denied".to_string(),
            Some("chart.view".to_string()),
        )
    );
}

#[tokio::test]
async fn perio_stage_changes_returns_marisols_rise_from_stage_ii_grade_b_to_stage_iii_grade_b() {
    let world = World::new().await;
    let exams: Vec<(String, String, i64, String, String)> = world
        .store
        .call(|db| {
            let mut statement = db
                .conn()
                .prepare(
                    "SELECT exam.id, exam.exam_on, exam.stage, exam.grade, chart.patient_id \
                     FROM perio_exam exam \
                     JOIN chart ON chart.id = exam.chart_id \
                     JOIN patient ON patient.id = chart.patient_id \
                     JOIN person ON person.id = patient.person_id \
                     WHERE person.first_name = 'Marisol' AND person.last_name = 'Vega' \
                       AND exam.stage IS NOT NULL AND exam.status <> 'entered_in_error' \
                     ORDER BY exam.exam_on, exam.id",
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
                .collect::<Result<Vec<_>, _>>()
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(exams.len(), 2);
    assert_eq!((exams[0].2, exams[0].3.as_str()), (2, "B"));
    assert_eq!((exams[1].2, exams[1].3.as_str()), (3, "B"));
    assert!(exams[0].1 < exams[1].1);
    let cookie = world.user_with(CHART_READER, "chart.view").await;
    let reply = world.get("/api/reports/perio_stage_changes", &cookie).await;
    assert_eq!(reply.status, StatusCode::OK);
    let report = reply.json();
    assert_eq!(report["name"], "perio_stage_changes");
    assert_eq!(report["title"], "Perio stage changes");
    assert_eq!(report["period"], Value::Null);
    assert_eq!(report["totals"], Value::Null);
    assert_eq!(report["totals_drill"], Value::Null);
    assert_eq!(report["drilled"], false);
    assert_eq!(
        report["columns"],
        json!([
            {"key": "patient", "label": "Patient", "kind": "text", "basis": null, "phi": true},
            {"key": "previous_exam_on", "label": "Previous exam", "kind": "date", "basis": null, "phi": false},
            {"key": "was", "label": "Was", "kind": "text", "basis": null, "phi": false},
            {"key": "exam_on", "label": "Exam", "kind": "date", "basis": null, "phi": false},
            {"key": "now", "label": "Now", "kind": "text", "basis": null, "phi": false}
        ])
    );
    assert_eq!(
        report["definitions"],
        json!([{
            "term": "Change",
            "text": "An exam whose stage or grade differs from the patient's previous staged exam. Exams entered in error are left out."
        }])
    );
    assert_eq!(
        report["rows"],
        json!([{
            "key": exams[1].0,
            "cells": [
                "Vega, Marisol",
                exams[0].1,
                "Stage II grade B",
                exams[1].1,
                "Stage III grade B"
            ],
            "drill": null,
            "patient_id": exams[0].4
        }])
    );
}

#[tokio::test]
async fn associate_dentist_sees_only_own_production_and_drill_while_financial_reports_are_hidden_and_audited_denied()
 {
    let world = World::new().await;
    let hygienist_fee = 11_500_i64;
    let hygienist_procedure = world
        .store
        .call(|db| {
            let today = local_time::local_today(db, DEMO_OFFICE_ID).unwrap();
            let chart_id: String = db
                .conn()
                .query_row("SELECT id FROM chart ORDER BY id LIMIT 1", [], |row| {
                    row.get(0)
                })
                .unwrap();
            let prophy_code: String = db
                .conn()
                .query_row(
                    "SELECT id FROM procedurecode WHERE code = 'DEMO-PROPHY'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            let completed = clinical::complete_procedure(
                db,
                &CommandRequest {
                    user_id: DEMO_HYGIENIST_USER,
                    idempotency_key: "r8-hyg-prophy",
                    request_hash: "r8-hash",
                },
                &CompletedProcedure {
                    chart_id: &chart_id,
                    procedure_code_id: &prophy_code,
                    service_date: today,
                    provider_id: DEMO_HYGIENIST_PROVIDER,
                    office_id: DEMO_OFFICE_ID,
                    target: AnatomicalTargetInput {
                        numbering_system: None,
                        tooth: None,
                        surfaces: None,
                        region_kind: Some("whole_mouth"),
                        region: None,
                    },
                    plan_item_id: None,
                    material: None,
                    alloy: None,
                    missing_tooth_override: None,
                    appointment_id: None,
                },
            )
            .unwrap();
            charges::post_charge(
                db,
                &CommandRequest {
                    user_id: DEMO_BILLING_USER_ID,
                    idempotency_key: "r8-hyg-charge",
                    request_hash: "r8-hash",
                },
                &completed.procedure_id,
            )
            .unwrap();
            completed.procedure_id
        })
        .await
        .unwrap();

    let manager = world.sign_in(DEMO_MANAGER_USER_ID).await;
    let dentist = world.sign_in(DEMO_DENTIST_USER).await;
    let hygienist = world.sign_in(DEMO_HYGIENIST_USER).await;
    let unlinked = world
        .user_with(UNLINKED_OWN_READER, "report.own_production")
        .await;

    let dentist_index = world.get("/api/reports", &dentist).await;
    assert_eq!(dentist_index.status, StatusCode::OK);
    let dentist_json = dentist_index.json();
    let dentist_names: Vec<&str> = dentist_json
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        dentist_names,
        vec![
            "production",
            "payer_variance",
            "denials",
            "unconfirmed",
            "reactivation",
            "aged_unbilled",
            "perio_stage_changes",
            "emergency_visits",
            "lab_cases",
            "predeterminations",
            "payment_plans",
            "recall_outreach",
            "schedule_calls",
            "referrals",
            "overdue_tasks",
            "clinical_quality",
        ]
    );
    let hygienist_index = world.get("/api/reports", &hygienist).await;
    assert_eq!(hygienist_index.status, StatusCode::OK);
    let hygienist_json = hygienist_index.json();
    let hygienist_names: Vec<&str> = hygienist_json
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        hygienist_names,
        vec![
            "production",
            "unconfirmed",
            "perio_stage_changes",
            "emergency_visits",
            "lab_cases",
            "recall_outreach",
            "schedule_calls",
            "referrals",
            "overdue_tasks",
            "clinical_quality",
        ]
    );
    let unlinked_index = world.get("/api/reports", &unlinked).await;
    assert_eq!(unlinked_index.status, StatusCode::OK);
    let unlinked_json = unlinked_index.json();
    let unlinked_names: Vec<&str> = unlinked_json
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["name"].as_str().unwrap())
        .collect();
    assert_eq!(unlinked_names, vec!["production"]);

    let manager_prod = world
        .get(&format!("/api/reports/production?{EVERYTHING}"), &manager)
        .await
        .json();
    let manager_rows = manager_prod["rows"].as_array().unwrap();
    assert_eq!(manager_rows.len(), 2);
    let dentist_row = manager_rows
        .iter()
        .find(|row| row["key"] == DEMO_DENTIST_PROVIDER)
        .unwrap();
    let hygienist_row = manager_rows
        .iter()
        .find(|row| row["key"] == DEMO_HYGIENIST_PROVIDER)
        .unwrap();
    let seeded_hygienist_fee = 11_500_i64;
    let hygienist_total = seeded_hygienist_fee + hygienist_fee;
    assert_eq!(
        hygienist_row["cells"],
        json!(["Hannah Brooks, RDH", hygienist_total, 0, hygienist_total])
    );

    let dentist_prod = world
        .get(&format!("/api/reports/production?{EVERYTHING}"), &dentist)
        .await;
    assert_eq!(dentist_prod.status, StatusCode::OK);
    let dentist_body = dentist_prod.json();
    assert_eq!(dentist_body["rows"], json!([dentist_row]));
    assert_eq!(
        dentist_body["totals"],
        json!([
            null,
            dentist_row["cells"][1],
            dentist_row["cells"][2],
            dentist_row["cells"][3]
        ])
    );

    let dentist_all = world
        .get(
            &format!("/api/reports/production?{EVERYTHING}&drill=all"),
            &dentist,
        )
        .await
        .json();
    assert_eq!(
        dentist_all["totals"].as_array().unwrap()[4..7],
        dentist_row["cells"].as_array().unwrap()[1..4]
    );
    assert!(
        !dentist_all["rows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["key"] == hygienist_procedure)
    );

    let dentist_other_drill = world
        .get(
            &format!(
                "/api/reports/production?{EVERYTHING}&drill=provider:{DEMO_HYGIENIST_PROVIDER}"
            ),
            &dentist,
        )
        .await;
    assert_eq!(dentist_other_drill.status, StatusCode::OK);
    let dentist_other_body = dentist_other_drill.json();
    assert_eq!(dentist_other_body["rows"], json!([]));
    assert_eq!(
        dentist_other_body["totals"],
        json!([null, null, null, null, 0, 0, 0])
    );

    let hygienist_prod = world
        .get(&format!("/api/reports/production?{EVERYTHING}"), &hygienist)
        .await
        .json();
    assert_eq!(hygienist_prod["rows"], json!([hygienist_row]));
    assert_eq!(
        hygienist_prod["totals"],
        json!([null, hygienist_total, 0, hygienist_total])
    );

    let hygienist_other_drill = world
        .get(
            &format!("/api/reports/production?{EVERYTHING}&drill=provider:{DEMO_DENTIST_PROVIDER}"),
            &hygienist,
        )
        .await
        .json();
    assert_eq!(hygienist_other_drill["rows"], json!([]));
    assert_eq!(
        hygienist_other_drill["totals"],
        json!([null, null, null, null, 0, 0, 0])
    );

    let unlinked_prod = world
        .get(&format!("/api/reports/production?{EVERYTHING}"), &unlinked)
        .await;
    assert_eq!(unlinked_prod.status, StatusCode::OK);
    let unlinked_body = unlinked_prod.json();
    assert_eq!(unlinked_body["rows"], json!([]));
    assert_eq!(unlinked_body["totals"], json!([null, 0, 0, 0]));

    for financial in ["ar_aging", "write_offs"] {
        let before = world.audit_rows().await;
        let reply = world
            .get(&format!("/api/reports/{financial}"), &dentist)
            .await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{financial}");
        assert_eq!(reply.json(), json!({ "error": "not_found" }), "{financial}");
        assert_eq!(world.audit_rows().await, before + 1, "{financial}");
        let last: (String, String, String, Option<String>) = world
            .store
            .call(|db| {
                db.conn()
                    .query_row(
                        "SELECT user_id, action, outcome, permission \
                         FROM audit_event ORDER BY position DESC LIMIT 1",
                        [],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                    )
                    .unwrap()
            })
            .await
            .unwrap();
        assert_eq!(
            last,
            (
                DEMO_DENTIST_USER.to_string(),
                financial.to_string(),
                "denied".to_string(),
                Some("report.financial".to_string()),
            )
        );
    }
}

#[tokio::test]
async fn the_index_lists_no_shows_with_its_four_filters_and_the_route_enforces_permission_and_query_validation()
 {
    let world = World::new().await;
    let production = world
        .user_with(PRODUCTION_READER, "report.production")
        .await;
    let financial = world.user_with(FINANCIAL_READER, "report.financial").await;
    let offered = world.get("/api/reports", &production).await;
    assert_eq!(offered.status, StatusCode::OK);
    assert_eq!(
        index_named(&offered.json(), "no_shows"),
        Some(json!({
            "name": "no_shows",
            "key": "n",
            "title": "No-shows",
            "group": "schedule",
            "default_period": "last_month",
            "filters": ["provider_id", "appointment_type_id", "weekday", "patient_id"],
            "required_filters": [],
            "group_by": [],
        }))
    );
    let hidden_index = world.get("/api/reports", &financial).await;
    assert_eq!(hidden_index.status, StatusCode::OK);
    assert_eq!(index_named(&hidden_index.json(), "no_shows"), None);

    let before = world.audit_rows().await;
    let hidden = world.get("/api/reports/no_shows", &financial).await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND);
    assert_eq!(hidden.json(), json!({ "error": "not_found" }));
    assert_eq!(world.audit_rows().await, before + 1);
    let last: (String, String, Option<String>) = world
        .store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT action, outcome, permission FROM audit_event ORDER BY position DESC LIMIT 1",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(
        last,
        (
            "no_shows".to_string(),
            "denied".to_string(),
            Some("report.production".to_string()),
        )
    );

    let bad_weekday = world
        .get("/api/reports/no_shows?weekday=monday", &production)
        .await;
    assert_eq!(bad_weekday.status, StatusCode::BAD_REQUEST);
    assert_eq!(bad_weekday.json(), json!({ "error": "invalid_query" }));

    let bad_drill = world
        .get("/api/reports/no_shows?drill=other", &production)
        .await;
    assert_eq!(bad_drill.status, StatusCode::BAD_REQUEST);
    assert_eq!(bad_drill.json(), json!({ "error": "invalid_query" }));

    let summary = world
        .get("/api/reports/no_shows?period=this_month", &production)
        .await;
    assert_eq!(summary.status, StatusCode::OK);
    let body = summary.json();
    assert_eq!(body["name"], "no_shows");
    assert_eq!(body["title"], "No-shows");
    assert_eq!(body["drilled"], false);
    assert_eq!(body["totals"], Value::Null);
    assert_eq!(
        body["columns"],
        json!([
            {"key": "measure", "label": "Measure", "kind": "text", "basis": null, "phi": false},
            {"key": "value", "label": "Value", "kind": "percent", "basis": "no-shows over appointments", "phi": false},
            {"key": "numerator", "label": "Numerator", "kind": "text", "basis": null, "phi": false},
            {"key": "denominator", "label": "Denominator", "kind": "text", "basis": null, "phi": false},
        ])
    );
    assert_eq!(body["rows"][0]["key"], "no_show_rate");
    assert_eq!(body["rows"][0]["drill"], "repeat_patients");

    let drill = world
        .get(
            "/api/reports/no_shows?period=this_month&weekday=mon&drill=repeat_patients",
            &production,
        )
        .await;
    assert_eq!(drill.status, StatusCode::OK);
    let drill_body = drill.json();
    assert_eq!(drill_body["title"], "No-shows · Repeat patients");
    assert_eq!(drill_body["drilled"], true);
    assert_eq!(
        drill_body["filters"],
        json!([{"name": "weekday", "value": "mon", "label": "Monday"}])
    );
    assert_eq!(
        drill_body["columns"],
        json!([
            {"key": "patient", "label": "Patient", "kind": "text", "basis": null, "phi": true},
            {"key": "no_shows", "label": "No-shows", "kind": "count", "basis": null, "phi": false},
            {"key": "appointments", "label": "Appointments", "kind": "count", "basis": null, "phi": false},
            {"key": "latest_no_show", "label": "Latest no-show", "kind": "date", "basis": null, "phi": false},
            {"key": "late_cancels", "label": "Late cancels", "kind": "count", "basis": "unexcused patient late cancels in rolling reliability window", "phi": false},
            {"key": "effective_misses", "label": "Effective misses", "kind": "count", "basis": "unexcused misses in rolling reliability window after family deduplication and kept-visit recovery", "phi": false},
            {"key": "kept_streak", "label": "Kept streak", "kind": "count", "basis": "consecutive completed native visits since latest unexcused miss", "phi": false},
        ])
    );
}

#[tokio::test]
async fn the_index_lists_unscheduled_treatment_on_s_and_the_route_enforces_permission_filters_and_shape()
 {
    let world = World::new().await;
    let production = world
        .user_with(PRODUCTION_READER, "report.production")
        .await;
    let financial = world.user_with(FINANCIAL_READER, "report.financial").await;

    let offered = world.get("/api/reports", &production).await;
    assert_eq!(offered.status, StatusCode::OK);
    assert_eq!(
        index_named(&offered.json(), "unscheduled_treatment"),
        Some(json!({
            "name": "unscheduled_treatment",
            "key": "s",
            "title": "Unscheduled treatment",
            "group": "worklist",
            "default_period": null,
            "filters": ["provider_id", "patient_id", "user_id", "procedure_code_id", "min_days"],
            "required_filters": [],
            "group_by": [],
        }))
    );

    let hidden_index = world.get("/api/reports", &financial).await;
    assert_eq!(hidden_index.status, StatusCode::OK);
    assert_eq!(
        index_named(&hidden_index.json(), "unscheduled_treatment"),
        None
    );

    let before = world.audit_rows().await;
    let hidden = world
        .get("/api/reports/unscheduled_treatment", &financial)
        .await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND);
    assert_eq!(hidden.json(), json!({ "error": "not_found" }));
    assert_eq!(world.audit_rows().await, before + 1);
    let last: (String, String, Option<String>) = world
        .store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT action, outcome, permission FROM audit_event ORDER BY position DESC LIMIT 1",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(
        last,
        (
            "unscheduled_treatment".to_string(),
            "denied".to_string(),
            Some("report.production".to_string()),
        )
    );

    let bad_filter = world
        .get(
            "/api/reports/unscheduled_treatment?weekday=mon",
            &production,
        )
        .await;
    assert_eq!(bad_filter.status, StatusCode::BAD_REQUEST);
    assert_eq!(bad_filter.json(), json!({ "error": "invalid_query" }));

    let bad_drill = world
        .get("/api/reports/unscheduled_treatment?drill=any", &production)
        .await;
    assert_eq!(bad_drill.status, StatusCode::BAD_REQUEST);
    assert_eq!(bad_drill.json(), json!({ "error": "invalid_query" }));

    let reply = world
        .get("/api/reports/unscheduled_treatment", &production)
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    let body = reply.json();
    assert_eq!(body["name"], "unscheduled_treatment");
    assert_eq!(body["title"], "Unscheduled treatment");
    assert_eq!(body["period"], Value::Null);
    assert_eq!(body["drilled"], false);
    assert_eq!(body["totals_drill"], Value::Null);
    assert_eq!(
        body["columns"],
        json!([
            {"key": "patient", "label": "Patient", "kind": "text", "basis": null, "phi": true},
            {"key": "unscheduled_value", "label": "Unscheduled value", "kind": "money", "basis": "accepted unscheduled plan item fees", "phi": false},
            {"key": "accepted_on", "label": "Date accepted", "kind": "date", "basis": null, "phi": false},
            {"key": "days_since_acceptance", "label": "Days since acceptance", "kind": "count", "basis": null, "phi": false},
            {"key": "items", "label": "Items", "kind": "count", "basis": null, "phi": false},
            {"key": "follow_up_owner", "label": "Follow-up owner", "kind": "text", "basis": null, "phi": false},
        ])
    );
    let rows = body["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["cells"][0], "Brandvold, Odette");
    assert_eq!(rows[0]["cells"][1], 35_000);
    assert_eq!(rows[0]["cells"][4], 1);
    assert_eq!(rows[0]["key"], rows[0]["patient_id"]);
    assert_eq!(body["totals"], json!([null, 35_000, null, null, 1, null]));

    let patient_id = rows[0]["patient_id"].as_str().unwrap();
    let filtered = world
        .get(
            &format!("/api/reports/unscheduled_treatment?patient_id={patient_id}"),
            &production,
        )
        .await;
    assert_eq!(filtered.status, StatusCode::OK);
    let filtered_body = filtered.json();
    assert_eq!(
        filtered_body["filters"],
        json!([{"name": "patient_id", "value": patient_id, "label": "Brandvold, Odette"}])
    );
    assert_eq!(filtered_body["rows"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn format_csv_returns_text_csv_headers_matching_json_rows_and_audits_both_tables() {
    let world = World::new().await;
    let manager = world.sign_in(DEMO_MANAGER_USER_ID).await;
    let json_reply = world
        .get(&format!("/api/reports/production?{EVERYTHING}"), &manager)
        .await;
    assert_eq!(json_reply.status, StatusCode::OK);
    let report = json_reply.json();
    let json_rows = report["rows"].as_array().unwrap();
    assert!(!json_rows.is_empty());

    let before_audit = world.audit_rows().await;
    let csv_reply = world
        .get(
            &format!("/api/reports/production?{EVERYTHING}&format=csv"),
            &manager,
        )
        .await;
    assert_eq!(csv_reply.status, StatusCode::OK);
    assert_eq!(
        csv_reply.header("content-type"),
        Some("text/csv; charset=utf-8")
    );
    assert_eq!(
        csv_reply.header("content-disposition"),
        Some("attachment; filename=\"production-2000-01-01-2099-12-31.csv\"")
    );
    assert_eq!(csv_reply.header("x-content-type-options"), Some("nosniff"));
    assert_eq!(
        csv_reply.header("x-export-row-count"),
        Some(json_rows.len().to_string().as_str())
    );
    let csv_text = csv_reply.text();
    let lines: Vec<&str> = csv_text.lines().collect();
    assert_eq!(lines.len(), json_rows.len() + 1);
    assert_eq!(lines[0], "Provider,Gross,Adjustments,Net");
    assert_eq!(world.audit_rows().await, before_audit + 1);

    let (audit_action, export_row): (String, (String, String, String, i64, String, i64)) = world
        .store
        .call(|db| {
            let action = db
                .conn()
                .query_row(
                    "SELECT action FROM audit_event ORDER BY position DESC LIMIT 1",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            let export = db
                .conn()
                .query_row(
                    "SELECT user_id, report, query, row_count, columns, phi \
                     FROM report_export ORDER BY position DESC LIMIT 1",
                    [],
                    |row| {
                        Ok((
                            row.get(0)?,
                            row.get(1)?,
                            row.get(2)?,
                            row.get(3)?,
                            row.get(4)?,
                            row.get(5)?,
                        ))
                    },
                )
                .unwrap();
            (action, export)
        })
        .await
        .unwrap();
    assert_eq!(audit_action, "export_report");
    assert_eq!(
        export_row,
        (
            DEMO_MANAGER_USER_ID.to_string(),
            "production".to_string(),
            EVERYTHING.to_string(),
            json_rows.len() as i64,
            "[\"Provider\",\"Gross\",\"Adjustments\",\"Net\"]".to_string(),
            0,
        )
    );
}

#[tokio::test]
async fn format_csv_strips_phi_columns_without_phi_export_and_keeps_them_with_phi_export() {
    let world = World::new().await;
    let billing = world.sign_in(DEMO_BILLING_USER_ID).await;
    let owner = world.sign_in(DEMO_OWNER_USER).await;

    let billing_csv = world
        .get("/api/reports/reactivation?format=csv", &billing)
        .await;
    assert_eq!(billing_csv.status, StatusCode::OK);
    assert_eq!(
        billing_csv.header("content-disposition"),
        Some("attachment; filename=\"reactivation.csv\"")
    );
    assert_eq!(billing_csv.header("x-export-row-count"), Some("1"));
    let billing_text = billing_csv.text();
    let billing_lines: Vec<&str> = billing_text.lines().collect();
    assert_eq!(billing_lines.len(), 2);
    assert_eq!(
        billing_lines[0],
        "Last visit,Last provider,Lifetime production,Unscheduled treatment,Last outreach,Outreach outcome"
    );
    assert!(!billing_text.contains("Brandvold"));

    let owner_csv = world
        .get("/api/reports/reactivation?format=csv", &owner)
        .await;
    assert_eq!(owner_csv.status, StatusCode::OK);
    assert_eq!(owner_csv.header("x-export-row-count"), Some("1"));
    let owner_text = owner_csv.text();
    let owner_lines: Vec<&str> = owner_text.lines().collect();
    assert_eq!(owner_lines.len(), 2);
    assert_eq!(
        owner_lines[0],
        "Patient,Last visit,Last provider,Lifetime production,Unscheduled treatment,Last outreach,Outreach outcome"
    );
    assert!(owner_lines[1].starts_with("\"Brandvold, Odette\","));

    let hidden_csv = world
        .get("/api/reports/production?format=csv", &billing)
        .await;
    assert_eq!(hidden_csv.status, StatusCode::NOT_FOUND);
    assert_eq!(hidden_csv.json(), json!({ "error": "not_found" }));

    let rows: Vec<(String, i64)> = world
        .store
        .call(|db| {
            let mut stmt = db
                .conn()
                .prepare("SELECT user_id, phi FROM report_export ORDER BY position")
                .unwrap();
            stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        })
        .await
        .unwrap();
    assert_eq!(
        rows,
        vec![
            (DEMO_BILLING_USER_ID.to_string(), 0),
            (DEMO_OWNER_USER.to_string(), 1),
        ]
    );
}

#[tokio::test]
async fn exports_report_is_indexed_for_security_audit_view_and_flags_over_limit_exports() {
    let world = World::new().await;
    let auditor = world.user_with(AUDIT_READER, "security.audit_view").await;
    let financial = world.user_with(FINANCIAL_READER, "report.financial").await;
    let owner = world.sign_in(DEMO_OWNER_USER).await;

    let auditor_index = world.get("/api/reports", &auditor).await;
    assert_eq!(auditor_index.status, StatusCode::OK);
    assert_eq!(
        auditor_index.json(),
        json!([
            {
                "name": "patient_audit",
                "key": "a",
                "title": "Patient audit trail",
                "group": "security",
                "default_period": "this_month",
                "filters": ["patient_id", "user_id"],
                "required_filters": ["patient_id"],
                "group_by": [],
            },
            {
                "name": "exports",
                "key": "x",
                "title": "Exports",
                "group": "security",
                "default_period": null,
                "filters": [],
                "required_filters": [],
                "group_by": [],
            },
        ])
    );

    let financial_index = world.get("/api/reports", &financial).await;
    assert_eq!(index_named(&financial_index.json(), "exports"), None);
    let before = world.audit_rows().await;
    let hidden = world.get("/api/reports/exports", &financial).await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND);
    assert_eq!(hidden.json(), json!({ "error": "not_found" }));
    assert_eq!(world.audit_rows().await, before + 1);

    world
        .store
        .call(|db| {
            db.conn()
                .execute("UPDATE practice SET export_alert_rows = 1", [])
                .unwrap();
        })
        .await
        .unwrap();

    assert_eq!(
        world
            .get("/api/reports/reactivation?format=csv", &owner)
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        world
            .get(
                &format!("/api/reports/production?{EVERYTHING}&format=csv"),
                &owner
            )
            .await
            .status,
        StatusCode::OK
    );

    let reply = world.get("/api/reports/exports", &auditor).await;
    assert_eq!(reply.status, StatusCode::OK);
    let body = reply.json();
    assert_eq!(body["name"], "exports");
    assert_eq!(body["title"], "Exports");
    assert_eq!(body["period"], Value::Null);
    let rows = body["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["cells"][1], "Owner");
    assert_eq!(rows[0]["cells"][2], "production");
    assert_eq!(rows[0]["cells"][5], "No");
    assert_eq!(rows[0]["cells"][6], "No");
    assert_eq!(rows[1]["cells"][1], "Owner");
    assert_eq!(rows[1]["cells"][2], "reactivation");
    assert_eq!(rows[1]["cells"][3], 1);
    assert_eq!(
        rows[1]["cells"][4],
        "Patient, Last visit, Last provider, Lifetime production, Unscheduled treatment, Last outreach, Outreach outcome"
    );
    assert_eq!(rows[1]["cells"][5], "Yes");
    assert_eq!(rows[1]["cells"][6], "Yes");
}

#[tokio::test]
async fn the_index_lists_predeterminations_on_q_and_the_route_enforces_claim_view_and_returns_exact_columns_and_totals()
 {
    let world = World::new().await;
    let claim_viewer = world
        .user_with("01JD00000000000000000R0006", "claim.view")
        .await;
    let financial = world.user_with(FINANCIAL_READER, "report.financial").await;

    let offered = world.get("/api/reports", &claim_viewer).await;
    assert_eq!(offered.status, StatusCode::OK);
    let offered_json = offered.json();
    let names: Vec<&str> = offered_json
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        vec![
            "payer_variance",
            "denials",
            "aged_unbilled",
            "predeterminations",
        ]
    );
    assert_eq!(
        index_named(&offered_json, "predeterminations"),
        Some(json!({
            "name": "predeterminations",
            "key": "q",
            "title": "Predeterminations",
            "group": "worklist",
            "default_period": null,
            "filters": ["group_by"],
            "required_filters": [],
            "group_by": [{ "value": "exceptions", "label": "Exceptions" }],
        }))
    );

    let hidden_index = world.get("/api/reports", &financial).await;
    assert_eq!(hidden_index.status, StatusCode::OK);
    assert_eq!(index_named(&hidden_index.json(), "predeterminations"), None);

    let before = world.audit_rows().await;
    let hidden = world
        .get("/api/reports/predeterminations", &financial)
        .await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND);
    assert_eq!(hidden.json(), json!({ "error": "not_found" }));
    assert_eq!(world.audit_rows().await, before + 1);
    let last: (String, String, Option<String>) = world
        .store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT action, outcome, permission FROM audit_event ORDER BY position DESC LIMIT 1",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(
        last,
        (
            "predeterminations".to_string(),
            "denied".to_string(),
            Some("claim.view".to_string()),
        )
    );

    let bad_filter = world
        .get("/api/reports/predeterminations?carrier_id=x", &claim_viewer)
        .await;
    assert_eq!(bad_filter.status, StatusCode::BAD_REQUEST);
    assert_eq!(bad_filter.json(), json!({ "error": "invalid_query" }));

    let bad_drill = world
        .get("/api/reports/predeterminations?drill=any", &claim_viewer)
        .await;
    assert_eq!(bad_drill.status, StatusCode::BAD_REQUEST);
    assert_eq!(bad_drill.json(), json!({ "error": "invalid_query" }));

    let reply = world
        .get("/api/reports/predeterminations", &claim_viewer)
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    let body = reply.json();
    assert_eq!(body["name"], "predeterminations");
    assert_eq!(body["title"], "Predeterminations");
    assert_eq!(body["period"], Value::Null);
    assert_eq!(body["drilled"], false);
    assert_eq!(body["totals_drill"], Value::Null);
    assert_eq!(
        body["columns"],
        json!([
            {"key": "patient", "label": "Patient", "kind": "text", "basis": null, "phi": true},
            {"key": "payer", "label": "Payer", "kind": "text", "basis": null, "phi": false},
            {"key": "plan", "label": "Plan", "kind": "text", "basis": null, "phi": false},
            {"key": "sent", "label": "Sent", "kind": "date", "basis": null, "phi": false},
            {"key": "days_outstanding", "label": "Days outstanding", "kind": "count", "basis": null, "phi": false},
            {"key": "turnaround", "label": "Turnaround", "kind": "count", "basis": null, "phi": false},
            {"key": "amount", "label": "Amount", "kind": "money", "basis": "submitted predetermination fees", "phi": false},
            {"key": "status", "label": "Status", "kind": "text", "basis": null, "phi": false},
        ])
    );
    let rows = body["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["cells"][0], "Reardon, Colm");
    assert_eq!(rows[0]["cells"][1], "Delta");
    assert_eq!(rows[0]["cells"][2], "PPO");
    assert_eq!(rows[0]["cells"][4], 20);
    assert_eq!(rows[0]["cells"][5], 14);
    assert_eq!(rows[0]["cells"][6], 145_000);
    assert_eq!(rows[0]["cells"][7], "Past turnaround");
    assert!(rows[0]["patient_id"].as_str().is_some());
    assert_eq!(rows[1]["cells"][0], "Whitcomb, Imani");
    assert_eq!(rows[1]["cells"][1], "Delta");
    assert_eq!(rows[1]["cells"][2], "PPO");
    assert_eq!(rows[1]["cells"][4], 5);
    assert_eq!(rows[1]["cells"][5], 14);
    assert_eq!(rows[1]["cells"][6], 73_250);
    assert_eq!(rows[1]["cells"][7], "Pending");
    assert!(rows[1]["patient_id"].as_str().is_some());
    assert_eq!(
        body["totals"],
        json!([null, null, null, null, null, null, 218_250, null])
    );
}

#[tokio::test]
async fn the_index_lists_payment_plans_on_o_and_the_route_enforces_money_view_ledger_and_returns_exact_columns_and_totals()
 {
    use chrono::TimeZone;

    let world = World::new().await;
    let ledger_viewer = world
        .user_with("01JD00000000000000000R0007", "money.view_ledger")
        .await;
    let financial = world.user_with(FINANCIAL_READER, "report.financial").await;

    let offered = world.get("/api/reports", &ledger_viewer).await;
    assert_eq!(offered.status, StatusCode::OK);
    let offered_json = offered.json();
    assert_eq!(
        index_named(&offered_json, "payment_plans"),
        Some(json!({
            "name": "payment_plans",
            "key": "o",
            "title": "Payment plans",
            "group": "worklist",
            "default_period": null,
            "filters": [],
            "required_filters": [],
            "group_by": [],
        }))
    );

    let hidden_index = world.get("/api/reports", &financial).await;
    assert_eq!(hidden_index.status, StatusCode::OK);
    assert_eq!(index_named(&hidden_index.json(), "payment_plans"), None);

    let denied = world.get("/api/reports/payment_plans", &financial).await;
    assert_eq!(denied.status, StatusCode::NOT_FOUND);

    let bad_filter = world
        .get("/api/reports/payment_plans?carrier_id=x", &ledger_viewer)
        .await;
    assert_eq!(bad_filter.status, StatusCode::BAD_REQUEST);
    assert_eq!(bad_filter.json(), json!({ "error": "invalid_query" }));

    let bad_drill = world
        .get("/api/reports/payment_plans?drill=any", &ledger_viewer)
        .await;
    assert_eq!(bad_drill.status, StatusCode::BAD_REQUEST);
    assert_eq!(bad_drill.json(), json!({ "error": "invalid_query" }));

    let (patient_id, plan_id, due_str, future) = world
        .store
        .call(|db| {
            let (patient_id, office_id): (String, String) = db
                .conn()
                .query_row(
                    "SELECT id, home_office_id FROM patient ORDER BY id LIMIT 1",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            let today = prakari::local_time::local_today(db, &office_id).unwrap();
            let plan_id = prakari::payment_plans::set_up_payment_plan(
                db,
                &prakari::commands::CommandRequest {
                    user_id: prakari::demo::DEMO_USER_ID,
                    idempotency_key: "api-rep-plan",
                    request_hash: "api-rep-plan",
                },
                &prakari::payment_plans::NewPaymentPlan {
                    patient_id: &patient_id,
                    total_cents: 580_000,
                    down_cents: 100_000,
                    monthly_cents: 20_000,
                    monthly_count: 24,
                    first_monthly_on: today,
                },
            )
            .unwrap();
            let future = chrono::FixedOffset::west_opt(6 * 3600)
                .unwrap()
                .from_local_datetime(
                    &(today + chrono::Duration::days(2))
                        .and_hms_opt(12, 0, 0)
                        .unwrap(),
                )
                .unwrap();
            (
                patient_id,
                plan_id,
                prakari::dates::date_text(today),
                future,
            )
        })
        .await
        .unwrap();
    world
        .store
        .set_clock(prakari::db::Clock::Fixed(future))
        .await
        .unwrap();

    let reply = world
        .get("/api/reports/payment_plans", &ledger_viewer)
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    let body = reply.json();
    assert_eq!(body["name"], "payment_plans");
    assert_eq!(body["title"], "Payment plans");
    assert_eq!(body["period"], Value::Null);
    assert_eq!(body["drilled"], false);
    assert_eq!(body["totals_drill"], Value::Null);
    assert_eq!(
        body["columns"],
        json!([
            {"key": "patient", "label": "Patient", "kind": "text", "basis": null, "phi": true},
            {"key": "missed_amount", "label": "Missed", "kind": "money", "basis": "overdue payment plan installments", "phi": false},
            {"key": "missed_count", "label": "Missed count", "kind": "count", "basis": null, "phi": false},
            {"key": "earliest_missed", "label": "Earliest missed", "kind": "date", "basis": null, "phi": false},
            {"key": "balance", "label": "Plan balance", "kind": "money", "basis": "remaining payment plan balance", "phi": false},
            {"key": "total", "label": "Plan total", "kind": "money", "basis": "payment plan total", "phi": false},
        ])
    );
    let rows = body["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["key"], plan_id);
    assert_eq!(rows[0]["patient_id"], patient_id);
    assert_eq!(rows[0]["cells"][1], 120_000);
    assert_eq!(rows[0]["cells"][2], 2);
    assert_eq!(rows[0]["cells"][3], due_str);
    assert_eq!(rows[0]["cells"][4], 580_000);
    assert_eq!(rows[0]["cells"][5], 580_000);
    assert_eq!(
        body["totals"],
        json!([null, 120_000, 2, null, 580_000, 580_000])
    );
}

#[tokio::test]
async fn lab_cases_report_serves_worklist_and_grouped_costs_while_close_history_stays_reachable_off_index()
 {
    let world = World::new().await;
    let schedule = world.user_with(SCHEDULE_READER, "schedule.view").await;
    let financial = world.user_with(FINANCIAL_READER, "report.financial").await;

    let financial_index = world.get("/api/reports", &financial).await;
    assert_eq!(financial_index.status, StatusCode::OK);
    assert_eq!(index_named(&financial_index.json(), "close_history"), None);
    assert_eq!(index_named(&financial_index.json(), "lab_cases"), None);

    let close_history = world.get("/api/reports/close_history", &financial).await;
    assert_eq!(close_history.status, StatusCode::OK);
    assert_eq!(close_history.json()["name"], "close_history");

    let denied_lab_cases = world.get("/api/reports/lab_cases", &financial).await;
    assert_eq!(denied_lab_cases.status, StatusCode::NOT_FOUND);
    assert_eq!(denied_lab_cases.json(), json!({ "error": "not_found" }));

    let worklist = world.get("/api/reports/lab_cases", &schedule).await;
    assert_eq!(worklist.status, StatusCode::OK);
    let body = worklist.json();
    assert_eq!(body["name"], "lab_cases");
    assert_eq!(body["title"], "Lab cases");
    assert_eq!(body["period"], Value::Null);
    assert_eq!(
        body["columns"],
        json!([
            {"key": "patient", "label": "Patient", "kind": "text", "basis": null, "phi": true},
            {"key": "items", "label": "Items", "kind": "text", "basis": null, "phi": false},
            {"key": "lab", "label": "Lab", "kind": "text", "basis": null, "phi": false},
            {"key": "lab_phone", "label": "Lab phone", "kind": "text", "basis": null, "phi": false},
            {"key": "stage", "label": "Stage", "kind": "text", "basis": null, "phi": false},
            {"key": "since", "label": "Since", "kind": "date", "basis": null, "phi": false},
            {"key": "due", "label": "Due", "kind": "date", "basis": null, "phi": false},
            {"key": "lab_cost", "label": "Lab cost", "kind": "money", "basis": null, "phi": false},
            {"key": "why", "label": "Why", "kind": "text", "basis": null, "phi": false},
        ])
    );

    let rows = body["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["cells"][0], "Elspeth Bramwell");
    assert_eq!(rows[0]["cells"][3], "312-555-0142");
    assert_eq!(rows[0]["cells"][8], "No invoice 30 days after sending");
    assert_eq!(rows[1]["cells"][0], "Nia Calder");
    assert_eq!(rows[1]["cells"][3], "312-555-0142");
    assert_eq!(rows[1]["cells"][8], "No change in 5 business days");

    let by_lab = world
        .get("/api/reports/lab_cases?group_by=lab", &schedule)
        .await;
    assert_eq!(by_lab.status, StatusCode::OK);
    let grouped = by_lab.json();
    assert_eq!(grouped["name"], "lab_cases");
    assert!(grouped["period"].is_object());
    assert_eq!(
        grouped["filters"],
        json!([{ "name": "group_by", "value": "lab", "label": "By lab" }])
    );
    assert_eq!(
        grouped["columns"],
        json!([
            {"key": "lab", "label": "Lab", "kind": "text", "basis": null, "phi": false},
            {"key": "cases", "label": "Cases", "kind": "count", "basis": null, "phi": false},
            {"key": "lab_cost", "label": "Lab cost", "kind": "money", "basis": "lab invoices dated in the period", "phi": false},
        ])
    );
    assert_eq!(grouped["totals"], json!([null, 1, 42_000]));
    assert_eq!(
        grouped["rows"][0]["cells"],
        json!(["Dental Arts", 1, 42_000])
    );
}

#[tokio::test]
async fn month_close_stays_off_index_ties_insurance_ar_to_ar_aging_and_gates_statements_on_closed_period()
 {
    let world = World::new().await;
    let financial = world.user_with(FINANCIAL_READER, "report.financial").await;
    let schedule = world.user_with(SCHEDULE_READER, "schedule.view").await;

    let financial_index = world.get("/api/reports", &financial).await;
    assert_eq!(financial_index.status, StatusCode::OK);
    assert_eq!(index_named(&financial_index.json(), "month_close"), None);

    let denied = world.get("/api/reports/month_close", &schedule).await;
    assert_eq!(denied.status, StatusCode::NOT_FOUND);
    assert_eq!(denied.json(), json!({ "error": "not_found" }));

    let month_close = world.get("/api/reports/month_close", &financial).await;
    assert_eq!(month_close.status, StatusCode::OK);
    let body = month_close.json();
    assert_eq!(body["name"], "month_close");
    assert_eq!(body["title"], "Month close");
    let rows = body["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 6);
    assert_eq!(rows[0]["key"], "period_status");
    assert_eq!(rows[1]["key"], "claims_submitted");
    assert_eq!(rows[2]["key"], "claims_paid");
    assert_eq!(rows[3]["key"], "claims_denied");
    assert_eq!(rows[4]["key"], "claims_outstanding");
    assert_eq!(rows[5]["key"], "insurance_ar");

    let aging = world.get("/api/reports/ar_aging", &financial).await;
    assert_eq!(aging.status, StatusCode::OK);
    assert_eq!(rows[5]["cells"][2], aging.json()["totals"][2]);

    let unclosed_statements = world
        .get("/api/reports/month_close?group_by=statements", &financial)
        .await;
    assert_eq!(unclosed_statements.status, StatusCode::OK);
    assert_eq!(unclosed_statements.json()["rows"], json!([]));
    assert_eq!(
        unclosed_statements.json()["definitions"][0]["term"],
        "Period not closed"
    );
}
