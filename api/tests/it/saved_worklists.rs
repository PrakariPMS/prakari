use api::app::{AppState, Mode, router};
use api::startup;
use api::store::Store;
use axum::Router;
use axum::http::{Method, StatusCode};
use prakari::demo::DEMO_OFFICE_ID;
use serde_json::json;

use crate::common::{get, json_request as json_req, send, sign_in as sign_in_as};

const NO_PERM_USER: &str = "01SWHTTP000000000000000001";

fn demo() -> (Router, Store) {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    (app, store)
}

#[tokio::test]
async fn saved_worklists_http_crud_run_csv_export_strict_validation_and_existence_leaks() {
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

    let unauth = send(&app, get("/api/worklists/saved", None)).await;
    assert_eq!(unauth.status, StatusCode::UNAUTHORIZED);

    let owner_cookie = sign_in_as(&app, &owner_id).await;
    let no_perm_cookie = sign_in_as(&app, NO_PERM_USER).await;

    let bad_body = send(
        &app,
        json_req(
            Method::POST,
            "/api/worklists/saved",
            Some(&owner_cookie),
            json!({
                "idempotency_key": "sw-bad-field",
                "name": "Bad",
                "source_report": "unconfirmed",
                "extra": 1
            }),
        ),
    )
    .await;
    assert_eq!(bad_body.status, StatusCode::BAD_REQUEST);

    let created = send(
        &app,
        json_req(
            Method::POST,
            "/api/worklists/saved",
            Some(&owner_cookie),
            json!({
                "idempotency_key": "sw-http-create-1",
                "name": "Riverbend Unconfirmed",
                "source_report": "unconfirmed",
                "filters": { "office_id": DEMO_OFFICE_ID },
                "columns": ["patient", "visit"],
                "sort_column": "patient",
                "sort_dir": "asc",
                "shared": true
            }),
        ),
    )
    .await;
    assert_eq!(
        created.status,
        StatusCode::CREATED,
        "{}",
        created.text_lossy()
    );
    let worklist_id = created.json_or_null()["id"].as_str().unwrap().to_string();

    let conflict = send(
        &app,
        json_req(
            Method::POST,
            "/api/worklists/saved",
            Some(&owner_cookie),
            json!({
                "idempotency_key": "sw-http-create-1",
                "name": "Different Name",
                "source_report": "unconfirmed"
            }),
        ),
    )
    .await;
    assert_eq!(conflict.status, StatusCode::CONFLICT);

    let denied_known = send(
        &app,
        get(
            &format!("/api/worklists/saved/{worklist_id}/run"),
            Some(&no_perm_cookie),
        ),
    )
    .await;
    let denied_unknown = send(
        &app,
        get(
            "/api/worklists/saved/01SWMISSING000000000000000/run",
            Some(&no_perm_cookie),
        ),
    )
    .await;
    assert_eq!(denied_known.status, StatusCode::FORBIDDEN);
    assert_eq!(denied_unknown.status, StatusCode::FORBIDDEN);
    assert_eq!(denied_known.text_lossy(), denied_unknown.text_lossy());

    let list = send(&app, get("/api/worklists/saved", Some(&owner_cookie))).await;
    assert_eq!(list.status, StatusCode::OK);
    assert!(
        list.json_or_null()
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["id"] == worklist_id)
    );

    let run_json = send(
        &app,
        get(
            &format!("/api/worklists/saved/{worklist_id}/run"),
            Some(&owner_cookie),
        ),
    )
    .await;
    assert_eq!(run_json.status, StatusCode::OK, "{}", run_json.text_lossy());
    let run_body = run_json.json_or_null();
    assert_eq!(run_body["title"], "Riverbend Unconfirmed");
    assert_eq!(run_body["columns"].as_array().unwrap().len(), 2);

    let run_csv = send(
        &app,
        get(
            &format!("/api/worklists/saved/{worklist_id}/run?format=csv"),
            Some(&owner_cookie),
        ),
    )
    .await;
    assert_eq!(run_csv.status, StatusCode::OK);
    assert!(run_csv.headers.contains_key("x-export-row-count"));
    assert!(run_csv.text_lossy().starts_with("Patient,Visit\r\n"));

    let bad_query = send(
        &app,
        get(
            &format!("/api/worklists/saved/{worklist_id}/run?bogus=1"),
            Some(&owner_cookie),
        ),
    )
    .await;
    assert_eq!(bad_query.status, StatusCode::BAD_REQUEST);

    let updated = send(
        &app,
        json_req(
            Method::PUT,
            &format!("/api/worklists/saved/{worklist_id}"),
            Some(&owner_cookie),
            json!({
                "idempotency_key": "sw-http-upd-1",
                "name": "Riverbend Unconfirmed Renamed",
                "filters": { "office_id": DEMO_OFFICE_ID },
                "columns": ["patient"],
                "sort_column": "patient",
                "sort_dir": "desc",
                "shared": true
            }),
        ),
    )
    .await;
    assert_eq!(updated.status, StatusCode::OK, "{}", updated.text_lossy());
    assert_eq!(
        updated.json_or_null()["name"],
        "Riverbend Unconfirmed Renamed"
    );

    let retired = send(
        &app,
        json_req(
            Method::POST,
            &format!("/api/worklists/saved/{worklist_id}/retire"),
            Some(&owner_cookie),
            json!({ "idempotency_key": "sw-http-ret-1" }),
        ),
    )
    .await;
    assert_eq!(retired.status, StatusCode::OK, "{}", retired.text_lossy());
    assert_eq!(retired.json_or_null()["retired"], true);

    let run_after_retire = send(
        &app,
        get(
            &format!("/api/worklists/saved/{worklist_id}/run"),
            Some(&owner_cookie),
        ),
    )
    .await;
    assert_eq!(run_after_retire.status, StatusCode::NOT_FOUND);
}
