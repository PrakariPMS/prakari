use api::app::{AppState, Mode, router};
use api::startup;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use prakari::demo::{DEMO_OFFICE_ID, DEMO_USER_ID};
use prakari::permissions::Permission;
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
}

async fn send(app: &Router, req: Request<Body>) -> Reply {
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let body = to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec();
    Reply { status, body }
}

fn authed_get(uri: &str, cookie: &str) -> Request<Body> {
    Request::builder()
        .method(Method::GET)
        .uri(uri)
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap()
}

fn authed_post(uri: &str, cookie: &str, body: Value) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header(header::COOKIE, cookie)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

async fn demo_sign_in(app: &Router, user_id: &str) -> String {
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/session")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({ "user_id": user_id }).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    resp.headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

#[tokio::test]
async fn workflow_http_api_lifecycle_preview_packs_unknown_fields_and_existence_leaks() {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);

    let owner_id = store
        .call(|db| prakari::users::owner_user_id(db).unwrap().unwrap())
        .await
        .unwrap();
    let owner_cookie = demo_sign_in(&app, &owner_id).await;

    let limited_id = store
        .call(|db| {
            let uid = "01WFLIMITEDUSER00000000001".to_string();
            db.conn()
                .execute(
                    "INSERT INTO user (id, name) VALUES (?1, 'Front Desk Limited')",
                    [&uid],
                )
                .unwrap();
            let rid = "role-wf-limited";
            db.conn()
                .execute(
                    "INSERT INTO role (id, name, assignable_by_manager) VALUES (?1, 'Limited', 1)",
                    [rid],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO role_permission (role_id, permission) VALUES (?1, ?2)",
                    [rid, Permission::ScheduleView.as_str()],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO user_role (id, user_id, role_id, office_id, effective_from) \
                     VALUES ('01WFLIMASGN000000000000001', ?1, ?2, ?3, '2020-01-01')",
                    [&uid, rid, DEMO_OFFICE_ID],
                )
                .unwrap();
            uid
        })
        .await
        .unwrap();
    let limited_cookie = demo_sign_in(&app, &limited_id).await;
    let _ = DEMO_USER_ID;

    let spec = json!({
        "trigger": {
            "kind": "domain_event",
            "event_types": ["appointment.arrived"]
        },
        "criteria": {
            "all": [
                { "field": "has_premed_flag", "op": "eq", "value": true }
            ]
        },
        "actions": [
            {
                "kind": "in_app_alert",
                "severity": "urgent",
                "title": "Premedication check",
                "body": "Confirm premedication taken."
            }
        ]
    });

    let unknown_field = send(
        &app,
        authed_post(
            "/api/workflows/preview",
            &owner_cookie,
            json!({ "spec": spec, "bogus": true }),
        ),
    )
    .await;
    assert_eq!(unknown_field.status, StatusCode::BAD_REQUEST);

    let preview = send(
        &app,
        authed_post(
            "/api/workflows/preview",
            &owner_cookie,
            json!({ "spec": spec, "sample_limit": 5 }),
        ),
    )
    .await;
    assert_eq!(preview.status, StatusCode::OK);
    assert!(preview.json()["evaluated_count"].as_u64().is_some());

    let created = send(
        &app,
        authed_post(
            "/api/workflows/rules",
            &owner_cookie,
            json!({
                "idempotency_key": "wf-api-1",
                "slug": "api-premed-alert",
                "name": "API Premed Alert",
                "office_id": DEMO_OFFICE_ID,
                "spec": spec
            }),
        ),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED);
    let rule_id = created.json()["id"].as_str().unwrap().to_string();
    assert_eq!(created.json()["status"], json!("draft"));

    for id in [&rule_id, "01MISSINGRULE0000000000000", "not-a-ulid"] {
        let resp = send(
            &app,
            authed_post(
                &format!("/api/workflows/rules/{id}/pause"),
                &limited_cookie,
                json!({ "idempotency_key": format!("leak-{id}") }),
            ),
        )
        .await;
        assert_eq!(resp.status, StatusCode::FORBIDDEN);
        assert_eq!(resp.json()["error"], json!("forbidden"));
    }

    let activated = send(
        &app,
        authed_post(
            &format!("/api/workflows/rules/{rule_id}/activate"),
            &owner_cookie,
            json!({ "idempotency_key": "wf-api-act" }),
        ),
    )
    .await;
    assert_eq!(activated.status, StatusCode::OK);
    assert_eq!(activated.json()["status"], json!("active"));

    let exported = send(
        &app,
        authed_post(
            "/api/workflows/packs/export",
            &owner_cookie,
            json!({ "pack_name": "API Pack" }),
        ),
    )
    .await;
    assert_eq!(exported.status, StatusCode::OK);
    let pack = exported.json();

    let imp_preview = send(
        &app,
        authed_post(
            "/api/workflows/packs/preview-import",
            &owner_cookie,
            json!({ "pack": pack }),
        ),
    )
    .await;
    assert_eq!(imp_preview.status, StatusCode::OK);
    assert_eq!(imp_preview.json()["schema_valid"], json!(true));
    assert_eq!(imp_preview.json()["conflicts"].as_array().unwrap().len(), 1);

    let imported = send(
        &app,
        authed_post(
            "/api/workflows/packs/import",
            &owner_cookie,
            json!({ "idempotency_key": "wf-api-imp", "pack": pack }),
        ),
    )
    .await;
    assert_eq!(imported.status, StatusCode::CREATED);
    assert_eq!(
        imported.json()["imported_rule_ids"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let list = send(&app, authed_get("/api/workflows/rules", &owner_cookie)).await;
    assert_eq!(list.status, StatusCode::OK);
    assert_eq!(list.json()["rules"].as_array().unwrap().len(), 2);
}
