use api::app::{AppState, Mode, router};
use api::startup;
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use prakari::dates::date_text;
use prakari::db::OfflineMode;
use prakari::demo::{DEMO_OFFICE_ID, DEMO_USER_ID};
use prakari::local_time;
use prakari::offline_clock::OFFLINE_SKEW_LIMIT_MS;
use serde_json::{Value, json};
use tower::ServiceExt;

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

async fn demo_app() -> (Router, Store) {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    (app, store)
}

#[tokio::test]
async fn staff_task_http_lifecycle_filters_overdue_report_unknown_fields_and_offline_skew() {
    let (app, store) = demo_app().await;
    let cookie = sign_in(&app, DEMO_USER_ID).await;

    let (patient_id, other_user_id, today, yesterday, next_week) = store
        .call(|db| {
            let patient_id: String = db
                .conn()
                .query_row(
                    "SELECT id FROM patient WHERE record_state = 'active' ORDER BY id LIMIT 1",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            let other_user_id: String = db
                .conn()
                .query_row(
                    "SELECT id FROM user WHERE id <> ?1 AND deactivation_state = 'active' ORDER BY id LIMIT 1",
                    [DEMO_USER_ID],
                    |row| row.get(0),
                )
                .unwrap();
            let today = local_time::local_today(db, DEMO_OFFICE_ID).unwrap();
            (
                patient_id,
                other_user_id,
                date_text(today),
                date_text(today - chrono::Days::new(2)),
                date_text(today + chrono::Days::new(7)),
            )
        })
        .await
        .unwrap();

    let unknown_field = send(
        &app,
        post_json(
            "/api/tasks",
            Some(&cookie),
            json!({
                "idempotency_key": "api-task-unknown",
                "office_id": DEMO_OFFICE_ID,
                "title": "Should fail",
                "stray": true
            }),
        ),
    )
    .await;
    assert_eq!(unknown_field.status, StatusCode::BAD_REQUEST);
    assert_eq!(unknown_field.json()["error"], "malformed_body");

    let bad_query = send(&app, get("/api/tasks?bogus=1", Some(&cookie))).await;
    assert_eq!(bad_query.status, StatusCode::BAD_REQUEST);
    assert_eq!(bad_query.json()["error"], "malformed_body");

    let create_body = json!({
        "idempotency_key": "api-task-create-1",
        "office_id": DEMO_OFFICE_ID,
        "patient_id": patient_id,
        "title": "Call Delta Dental on denied crown",
        "notes": "Confirm attachment received",
        "priority": "urgent",
        "assigned_user_id": DEMO_USER_ID,
        "due_on": yesterday
    });
    let created = send(
        &app,
        post_json("/api/tasks", Some(&cookie), create_body.clone()),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED);
    let created_json = created.json();
    let task_id = created_json["task"]["id"].as_str().unwrap().to_string();
    assert_eq!(created_json["task"]["status"], "open");
    assert_eq!(created_json["task"]["priority"], "urgent");
    assert_eq!(created_json["task"]["overdue"], true);
    assert_eq!(created_json["task"]["entity_kind"], "patient");
    assert_eq!(created_json["task"]["entity_id"], patient_id);
    assert_eq!(
        created_json["task"]["allowed_actions"],
        json!(["assign", "snooze", "complete", "cancel"])
    );
    assert_eq!(created_json["events"].as_array().unwrap().len(), 1);

    let replayed = send(&app, post_json("/api/tasks", Some(&cookie), create_body)).await;
    assert_eq!(replayed.status, StatusCode::CREATED);
    assert_eq!(replayed.json()["task"]["id"], task_id);
    assert_eq!(replayed.json()["events"].as_array().unwrap().len(), 1);

    let fetched = send(&app, get(&format!("/api/tasks/{task_id}"), Some(&cookie))).await;
    assert_eq!(fetched.status, StatusCode::OK);
    assert_eq!(
        fetched.json()["task"]["title"],
        "Call Delta Dental on denied crown"
    );

    let patient_tasks = send(
        &app,
        get(&format!("/api/patients/{patient_id}/tasks"), Some(&cookie)),
    )
    .await;
    assert_eq!(patient_tasks.status, StatusCode::OK);
    assert!(
        patient_tasks
            .json()
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["id"] == task_id)
    );

    let overdue_list = send(
        &app,
        get(
            &format!("/api/tasks?mine=true&overdue_only=true&due_on_or_before={today}"),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(overdue_list.status, StatusCode::OK);
    assert!(
        overdue_list
            .json()
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["id"] == task_id)
    );

    let overdue_report = send(&app, get("/api/reports/overdue_tasks", Some(&cookie))).await;
    assert_eq!(overdue_report.status, StatusCode::OK);
    assert!(
        overdue_report.json()["rows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["key"] == task_id)
    );

    let reassigned = send(
        &app,
        post_json(
            &format!("/api/tasks/{task_id}/assign"),
            Some(&cookie),
            json!({
                "idempotency_key": "api-task-assign-1",
                "assigned_user_id": other_user_id
            }),
        ),
    )
    .await;
    assert_eq!(reassigned.status, StatusCode::OK);
    assert_eq!(reassigned.json()["task"]["assigned_user_id"], other_user_id);

    let snoozed = send(
        &app,
        post_json(
            &format!("/api/tasks/{task_id}/snooze"),
            Some(&cookie),
            json!({
                "idempotency_key": "api-task-snooze-1",
                "snoozed_until": next_week,
                "note": "Callback scheduled"
            }),
        ),
    )
    .await;
    assert_eq!(snoozed.status, StatusCode::OK);
    assert_eq!(snoozed.json()["task"]["status"], "snoozed");
    assert_eq!(snoozed.json()["task"]["snoozed_until"], next_week);

    let completed = send(
        &app,
        post_json(
            &format!("/api/tasks/{task_id}/complete"),
            Some(&cookie),
            json!({
                "idempotency_key": "api-task-complete-1",
                "completion_note": "Paid on follow-up"
            }),
        ),
    )
    .await;
    assert_eq!(completed.status, StatusCode::OK);
    assert_eq!(completed.json()["task"]["status"], "completed");
    assert_eq!(
        completed.json()["task"]["allowed_actions"],
        json!(["reopen"])
    );

    let complete_again = send(
        &app,
        post_json(
            &format!("/api/tasks/{task_id}/complete"),
            Some(&cookie),
            json!({
                "idempotency_key": "api-task-complete-2"
            }),
        ),
    )
    .await;
    assert_eq!(complete_again.status, StatusCode::CONFLICT);
    assert_eq!(complete_again.json()["error"], "task_already_completed");
    assert_eq!(
        complete_again.json()["message"],
        "This task is already completed. Reopen it first."
    );

    let reopened = send(
        &app,
        post_json(
            &format!("/api/tasks/{task_id}/reopen"),
            Some(&cookie),
            json!({
                "idempotency_key": "api-task-reopen-1",
                "note": "Need follow-up verification"
            }),
        ),
    )
    .await;
    assert_eq!(reopened.status, StatusCode::OK);
    assert_eq!(reopened.json()["task"]["status"], "open");

    let cancelled = send(
        &app,
        post_json(
            &format!("/api/tasks/{task_id}/cancel"),
            Some(&cookie),
            json!({
                "idempotency_key": "api-task-cancel-1",
                "reason": "Handled by billing"
            }),
        ),
    )
    .await;
    assert_eq!(cancelled.status, StatusCode::OK);
    assert_eq!(cancelled.json()["task"]["status"], "cancelled");

    store
        .call(|db| {
            db.set_offline_mode(Some(OfflineMode {
                office_pc_id: "front-desk-pc-1".to_string(),
                skew_ms: OFFLINE_SKEW_LIMIT_MS + 5_000,
                limit_ms: OFFLINE_SKEW_LIMIT_MS,
            }));
        })
        .await
        .unwrap();

    let skewed = send(
        &app,
        post_json(
            "/api/tasks",
            Some(&cookie),
            json!({
                "idempotency_key": "api-task-skew",
                "office_id": DEMO_OFFICE_ID,
                "title": "Blocked by skew"
            }),
        ),
    )
    .await;
    assert_eq!(skewed.status, StatusCode::CONFLICT);
    assert_eq!(skewed.json()["error"], "offline_clock_skew_exceeded");
}
