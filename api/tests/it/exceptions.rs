use api::app::{AppState, Mode, router};
use api::startup;
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use prakari::demo::{DEMO_OFFICE_ID, DEMO_STOCK_FRONT_DESK_USER_ID};
use serde_json::{Value, json};
use tower::ServiceExt;

const NO_PERM_USER: &str = "01EXAPI0000000000000000001";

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

fn put_json(path: &str, cookie: Option<&str>, body: Value) -> Request<Body> {
    let mut builder = Request::builder()
        .method(Method::PUT)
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
        Request::builder()
            .method(Method::POST)
            .uri("/api/session")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json!({ "user_id": user_id }).to_string()))
            .unwrap(),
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
async fn daily_exceptions_and_thresholds_api_flow_permissions_and_strict_validation() {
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

    let unauth = send(&app, get("/api/daily-exceptions", None)).await;
    assert_eq!(unauth.status, StatusCode::UNAUTHORIZED);

    let denied_known = send(
        &app,
        get(
            &format!("/api/daily-exceptions?office_id={DEMO_OFFICE_ID}"),
            Some(&no_perm_cookie),
        ),
    )
    .await;
    let denied_unknown = send(
        &app,
        get(
            "/api/daily-exceptions?office_id=01EXMISSING000000000000000",
            Some(&no_perm_cookie),
        ),
    )
    .await;
    assert_eq!(denied_known.status, StatusCode::FORBIDDEN);
    assert_eq!(denied_unknown.status, StatusCode::FORBIDDEN);
    assert_eq!(denied_known.body, denied_unknown.body);

    let unknown_for_owner = send(
        &app,
        get(
            "/api/daily-exceptions?office_id=01EXMISSING000000000000000",
            Some(&owner_cookie),
        ),
    )
    .await;
    assert_eq!(unknown_for_owner.status, StatusCode::NOT_FOUND);

    let bad_query = send(
        &app,
        get("/api/daily-exceptions?stray=1", Some(&owner_cookie)),
    )
    .await;
    assert_eq!(bad_query.status, StatusCode::BAD_REQUEST);

    let defaults = send(
        &app,
        get("/api/practice/exception-thresholds", Some(&owner_cookie)),
    )
    .await;
    assert_eq!(defaults.status, StatusCode::OK);
    assert_eq!(defaults.json().as_array().unwrap().len(), 9);

    let fd_put = send(
        &app,
        put_json(
            "/api/practice/exception-thresholds",
            Some(&fd_cookie),
            json!({
                "idempotency_key": "fd-denied-thresh",
                "thresholds": [{
                    "kind": "aged_or_denied_claims",
                    "fyi_threshold": 10,
                    "important_threshold": 20,
                    "urgent_threshold": 30
                }]
            }),
        ),
    )
    .await;
    assert_eq!(fd_put.status, StatusCode::FORBIDDEN);

    let stray_body = send(
        &app,
        put_json(
            "/api/practice/exception-thresholds",
            Some(&owner_cookie),
            json!({
                "idempotency_key": "owner-stray",
                "extra": true,
                "thresholds": [{
                    "kind": "aged_or_denied_claims",
                    "fyi_threshold": 10,
                    "important_threshold": 20,
                    "urgent_threshold": 30
                }]
            }),
        ),
    )
    .await;
    assert_eq!(stray_body.status, StatusCode::BAD_REQUEST);

    let update_body = json!({
        "idempotency_key": "owner-update-claims-thresh",
        "thresholds": [{
            "kind": "aged_or_denied_claims",
            "fyi_threshold": 10,
            "important_threshold": 20,
            "urgent_threshold": 30
        }]
    });
    let updated = send(
        &app,
        put_json(
            "/api/practice/exception-thresholds",
            Some(&owner_cookie),
            update_body.clone(),
        ),
    )
    .await;
    assert_eq!(updated.status, StatusCode::OK);
    let replayed = send(
        &app,
        put_json(
            "/api/practice/exception-thresholds",
            Some(&owner_cookie),
            update_body,
        ),
    )
    .await;
    assert_eq!(replayed.status, StatusCode::OK);
    assert_eq!(replayed.json(), updated.json());

    let conflict = send(
        &app,
        put_json(
            "/api/practice/exception-thresholds",
            Some(&owner_cookie),
            json!({
                "idempotency_key": "owner-update-claims-thresh",
                "thresholds": [{
                    "kind": "aged_or_denied_claims",
                    "fyi_threshold": 5,
                    "important_threshold": 15,
                    "urgent_threshold": 25
                }]
            }),
        ),
    )
    .await;
    assert_eq!(conflict.status, StatusCode::CONFLICT);

    let feed = send(
        &app,
        get(
            &format!("/api/daily-exceptions?office_id={DEMO_OFFICE_ID}"),
            Some(&owner_cookie),
        ),
    )
    .await;
    assert_eq!(feed.status, StatusCode::OK);
    let body = feed.json();
    assert_eq!(body["thresholds"].as_array().unwrap().len(), 9);
    let claim_thresh = body["thresholds"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["kind"] == "aged_or_denied_claims")
        .unwrap();
    assert_eq!(claim_thresh["urgent_threshold"], json!(30));
    let total = body["urgent_count"].as_u64().unwrap()
        + body["important_count"].as_u64().unwrap()
        + body["fyi_count"].as_u64().unwrap();
    assert_eq!(total as usize, body["items"].as_array().unwrap().len());
    assert!(total > 0);

    let urgent_only = send(
        &app,
        get(
            &format!("/api/daily-exceptions?office_id={DEMO_OFFICE_ID}&severity=urgent"),
            Some(&owner_cookie),
        ),
    )
    .await;
    assert_eq!(urgent_only.status, StatusCode::OK);
    for item in urgent_only.json()["items"].as_array().unwrap() {
        assert_eq!(item["severity"], json!("urgent"));
    }
}
