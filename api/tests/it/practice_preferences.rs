use api::app::{AppState, Mode, router};
use api::startup;
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use prakari::demo::{DEMO_OFFICE_ID, DEMO_USER_ID};
use serde_json::{Value, json};
use tower::ServiceExt;

const OWNER_USER: &str = "01JD0000000000000000000013";
const STOCK_FRONT_DESK: &str = "01JD0000000000000000000016";
const TECH_SUPPORT: &str = "01JD0000000000000000000022";
const SCOPED_MANAGER: &str = "01JD00000000000000000099B1";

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

fn demo_app() -> (Router, Store) {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    (app, store)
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

#[tokio::test]
async fn get_and_post_menu_overlay_enforce_auth_query_strictness_permissions_and_shape() {
    let (app, store) = demo_app();

    let unauth_get = send(&app, get("/api/practice/menu-overlay", None)).await;
    assert_eq!(unauth_get.status, StatusCode::UNAUTHORIZED);
    let unauth_post = send(
        &app,
        post_json("/api/practice/menu-overlay", None, json!({ "overlay": {} })),
    )
    .await;
    assert_eq!(unauth_post.status, StatusCode::UNAUTHORIZED);

    let owner_cookie = sign_in(&app, OWNER_USER).await;
    let fd_cookie = sign_in(&app, STOCK_FRONT_DESK).await;
    let it_cookie = sign_in(&app, TECH_SUPPORT).await;

    let with_query = send(
        &app,
        get("/api/practice/menu-overlay?extra=1", Some(&owner_cookie)),
    )
    .await;
    assert_eq!(with_query.status, StatusCode::BAD_REQUEST);

    for cookie in [&owner_cookie, &fd_cookie, &it_cookie] {
        let initial = send(&app, get("/api/practice/menu-overlay", Some(cookie))).await;
        assert_eq!(initial.status, StatusCode::OK);
        assert_eq!(initial.json(), json!({ "overlay": null }));
    }

    let unknown_field = send(
        &app,
        post_json(
            "/api/practice/menu-overlay",
            Some(&owner_cookie),
            json!({ "overlay": {}, "extra": true }),
        ),
    )
    .await;
    assert_eq!(unknown_field.status, StatusCode::BAD_REQUEST);
    assert_eq!(unknown_field.json()["error"], "malformed_body");

    let fd_denied = send(
        &app,
        post_json(
            "/api/practice/menu-overlay",
            Some(&fd_cookie),
            json!({ "overlay": [1, 2, 3] }),
        ),
    )
    .await;
    assert_eq!(fd_denied.status, StatusCode::FORBIDDEN);
    let denied_count: i64 = store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT COUNT(*) FROM audit_event \
                     WHERE user_id = ?1 AND action = 'set_command_menu_overlay' \
                       AND outcome = 'denied' AND permission = 'setup.catalog'",
                    [STOCK_FRONT_DESK],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(denied_count, 1);

    store
        .call(|db| {
            db.conn()
                .execute(
                    "INSERT INTO user (id, name) VALUES (?1, 'Scoped OM')",
                    [SCOPED_MANAGER],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO user_role (id, user_id, role_id, office_id, effective_from) \
                     SELECT '01JD' || hex(randomblob(11)), ?1, id, ?2, '2020-01-01' \
                     FROM role WHERE template_key = 'om'",
                    [SCOPED_MANAGER, DEMO_OFFICE_ID],
                )
                .unwrap();
        })
        .await
        .unwrap();
    let scoped_cookie = sign_in(&app, SCOPED_MANAGER).await;
    let scoped_denied = send(
        &app,
        post_json(
            "/api/practice/menu-overlay",
            Some(&scoped_cookie),
            json!({ "overlay": { "goto.today": { "label": "Jump" } } }),
        ),
    )
    .await;
    assert_eq!(scoped_denied.status, StatusCode::FORBIDDEN);

    for bad in [json!([]), json!("not-object"), json!(42), json!(true)] {
        let refused = send(
            &app,
            post_json(
                "/api/practice/menu-overlay",
                Some(&owner_cookie),
                json!({ "overlay": bad }),
            ),
        )
        .await;
        assert_eq!(refused.status, StatusCode::BAD_REQUEST);
        assert_eq!(refused.json()["error"], "invalid_menu_overlay");
    }

    let overlay = json!({
        "goto.today": { "label": "Jump to Today", "favorite": true },
        "goto.office": { "hidden": true },
    });
    let saved = send(
        &app,
        post_json(
            "/api/practice/menu-overlay",
            Some(&owner_cookie),
            json!({ "idempotency_key": "overlay-k1", "overlay": overlay }),
        ),
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK);
    assert_eq!(saved.json(), json!({ "overlay": overlay }));

    let replayed = send(
        &app,
        post_json(
            "/api/practice/menu-overlay",
            Some(&owner_cookie),
            json!({ "idempotency_key": "overlay-k1", "overlay": overlay }),
        ),
    )
    .await;
    assert_eq!(replayed.status, StatusCode::OK);
    assert_eq!(replayed.json(), json!({ "overlay": overlay }));

    let demo_cookie = sign_in(&app, DEMO_USER_ID).await;
    for cookie in [&fd_cookie, &it_cookie, &demo_cookie] {
        let read = send(&app, get("/api/practice/menu-overlay", Some(cookie))).await;
        assert_eq!(read.status, StatusCode::OK);
        assert_eq!(read.json(), json!({ "overlay": overlay }));
    }

    let cleared = send(
        &app,
        post_json(
            "/api/practice/menu-overlay",
            Some(&owner_cookie),
            json!({ "overlay": null }),
        ),
    )
    .await;
    assert_eq!(cleared.status, StatusCode::OK);
    assert_eq!(cleared.json(), json!({ "overlay": null }));

    let after_clear = send(&app, get("/api/practice/menu-overlay", Some(&fd_cookie))).await;
    assert_eq!(after_clear.status, StatusCode::OK);
    assert_eq!(after_clear.json(), json!({ "overlay": null }));
}
