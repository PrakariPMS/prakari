use api::app::{AppState, Mode, router};
use api::startup;
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use prakari::demo::{DEMO_OFFICE_ID, DEMO_STOCK_FRONT_DESK_USER_ID};
use serde_json::{Value, json};
use tower::ServiceExt;

const NO_PERM_USER: &str = "01WBHTTP000000000000000001";

struct Reply {
    status: StatusCode,
    headers: axum::http::HeaderMap,
    text: String,
    json: Value,
}

impl Reply {
    fn session_pair(&self) -> String {
        let raw = self
            .headers
            .get(header::SET_COOKIE)
            .expect("session cookie")
            .to_str()
            .unwrap();
        raw.split(';').next().unwrap().to_string()
    }
}

async fn send(app: &Router, request: Request<Body>) -> Reply {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    Reply {
        status,
        headers,
        text,
        json,
    }
}

fn get(path: &str, cookie: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder().method(Method::GET).uri(path);
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    builder.body(Body::empty()).unwrap()
}

fn json_req(method: Method, path: &str, cookie: Option<&str>, body: Value) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    builder.body(Body::from(body.to_string())).unwrap()
}

async fn sign_in_as(app: &Router, user_id: &str) -> String {
    let reply = send(
        app,
        json_req(
            Method::POST,
            "/api/session",
            None,
            json!({ "user_id": user_id }),
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    reply.session_pair()
}

fn demo() -> (Router, Store) {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    (app, store)
}

#[tokio::test]
async fn worklist_batch_http_preview_cap_execute_idempotency_and_rbac() {
    let (app, store) = demo();
    let owner_id = store
        .call(|db| {
            db.conn()
                .execute(
                    "INSERT INTO user (id, name) VALUES (?1, 'No Perm')",
                    [NO_PERM_USER],
                )
                .unwrap();
            prakari::users::owner_user_id(db).unwrap().unwrap()
        })
        .await
        .unwrap();

    let owner_cookie = sign_in_as(&app, &owner_id).await;
    let fd_cookie = sign_in_as(&app, DEMO_STOCK_FRONT_DESK_USER_ID).await;
    let no_perm_cookie = sign_in_as(&app, NO_PERM_USER).await;

    let policy = send(
        &app,
        get("/api/practice/worklist-batch-policy", Some(&fd_cookie)),
    )
    .await;
    assert_eq!(policy.status, StatusCode::OK);
    assert_eq!(policy.json["max_batch_size"], 50);

    let fd_set_policy = send(
        &app,
        json_req(
            Method::PUT,
            "/api/practice/worklist-batch-policy",
            Some(&fd_cookie),
            json!({ "idempotency_key": "wb-http-cap-fd", "max_batch_size": 10 }),
        ),
    )
    .await;
    assert_eq!(fd_set_policy.status, StatusCode::FORBIDDEN);

    let bad_body = send(
        &app,
        json_req(
            Method::POST,
            "/api/worklists/batch/preview",
            Some(&fd_cookie),
            json!({
                "target": { "kind": "built_in", "report_name": "unconfirmed" },
                "action": { "kind": "record_outreach", "purpose": "recall", "outcome": "left_message" },
                "extra": true
            }),
        ),
    )
    .await;
    assert_eq!(bad_body.status, StatusCode::BAD_REQUEST);

    let denied_preview = send(
        &app,
        json_req(
            Method::POST,
            "/api/worklists/batch/preview",
            Some(&no_perm_cookie),
            json!({
                "target": { "kind": "built_in", "report_name": "unconfirmed" },
                "action": { "kind": "record_outreach", "purpose": "recall", "outcome": "left_message" }
            }),
        ),
    )
    .await;
    assert_eq!(denied_preview.status, StatusCode::FORBIDDEN);

    let preview = send(
        &app,
        json_req(
            Method::POST,
            "/api/worklists/batch/preview",
            Some(&fd_cookie),
            json!({
                "target": {
                    "kind": "built_in",
                    "report_name": "unconfirmed",
                    "filters": { "office_id": DEMO_OFFICE_ID }
                },
                "action": {
                    "kind": "record_outreach",
                    "purpose": "recall",
                    "outcome": "left_message"
                }
            }),
        ),
    )
    .await;
    assert_eq!(preview.status, StatusCode::OK, "{}", preview.text);
    let preview_hash = preview.json["preview_hash"].as_str().unwrap().to_string();
    let eligible_count = preview.json["eligible_count"].as_u64().unwrap();
    assert!(eligible_count >= 2);

    let bad_hash = send(
        &app,
        json_req(
            Method::POST,
            "/api/worklists/batch/execute",
            Some(&fd_cookie),
            json!({
                "idempotency_key": "wb-http-bad-hash",
                "target": {
                    "kind": "built_in",
                    "report_name": "unconfirmed",
                    "filters": { "office_id": DEMO_OFFICE_ID }
                },
                "action": {
                    "kind": "record_outreach",
                    "purpose": "recall",
                    "outcome": "left_message"
                },
                "preview_hash": "wrong-hash"
            }),
        ),
    )
    .await;
    assert_eq!(bad_hash.status, StatusCode::CONFLICT);
    assert_eq!(bad_hash.json["error"], "worklist_batch_preview_mismatch");

    let cap_one = send(
        &app,
        json_req(
            Method::PUT,
            "/api/practice/worklist-batch-policy",
            Some(&owner_cookie),
            json!({ "idempotency_key": "wb-http-cap-1", "max_batch_size": 1 }),
        ),
    )
    .await;
    assert_eq!(cap_one.status, StatusCode::OK);
    assert_eq!(cap_one.json["max_batch_size"], 1);

    let cap_exceeded = send(
        &app,
        json_req(
            Method::POST,
            "/api/worklists/batch/execute",
            Some(&fd_cookie),
            json!({
                "idempotency_key": "wb-http-cap-refused",
                "target": {
                    "kind": "built_in",
                    "report_name": "unconfirmed",
                    "filters": { "office_id": DEMO_OFFICE_ID }
                },
                "action": {
                    "kind": "record_outreach",
                    "purpose": "recall",
                    "outcome": "left_message"
                },
                "preview_hash": preview_hash
            }),
        ),
    )
    .await;
    assert_eq!(cap_exceeded.status, StatusCode::CONFLICT);
    assert_eq!(cap_exceeded.json["error"], "worklist_batch_exceeds_cap");

    let cap_restore = send(
        &app,
        json_req(
            Method::PUT,
            "/api/practice/worklist-batch-policy",
            Some(&owner_cookie),
            json!({ "idempotency_key": "wb-http-cap-50", "max_batch_size": 50 }),
        ),
    )
    .await;
    assert_eq!(cap_restore.status, StatusCode::OK);

    let exec_body = json!({
        "idempotency_key": "wb-http-exec-1",
        "target": {
            "kind": "built_in",
            "report_name": "unconfirmed",
            "filters": { "office_id": DEMO_OFFICE_ID }
        },
        "action": {
            "kind": "record_outreach",
            "purpose": "recall",
            "outcome": "left_message"
        },
        "preview_hash": preview_hash
    });
    let executed = send(
        &app,
        json_req(
            Method::POST,
            "/api/worklists/batch/execute",
            Some(&fd_cookie),
            exec_body.clone(),
        ),
    )
    .await;
    assert_eq!(executed.status, StatusCode::OK, "{}", executed.text);
    assert_eq!(executed.json["succeeded"].as_u64().unwrap(), eligible_count);

    let replayed = send(
        &app,
        json_req(
            Method::POST,
            "/api/worklists/batch/execute",
            Some(&fd_cookie),
            exec_body,
        ),
    )
    .await;
    assert_eq!(replayed.status, StatusCode::OK);
    assert_eq!(replayed.json["batch_run_id"], executed.json["batch_run_id"]);

    let conflict = send(
        &app,
        json_req(
            Method::POST,
            "/api/worklists/batch/execute",
            Some(&fd_cookie),
            json!({
                "idempotency_key": "wb-http-exec-1",
                "target": {
                    "kind": "built_in",
                    "report_name": "unconfirmed",
                    "filters": { "office_id": DEMO_OFFICE_ID }
                },
                "action": {
                    "kind": "record_outreach",
                    "purpose": "treatment",
                    "outcome": "no_answer"
                },
                "preview_hash": preview_hash
            }),
        ),
    )
    .await;
    assert_eq!(conflict.status, StatusCode::CONFLICT);
}
