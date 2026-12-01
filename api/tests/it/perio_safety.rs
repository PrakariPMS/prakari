use api::app::{AppState, Mode, router};
use api::startup;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use prakari::demo::{DEMO_OFFICE_ID, DEMO_STOCK_FRONT_DESK_USER_ID};
use serde_json::{Value, json};
use tower::ServiceExt;

const DENTIST_USER_ID: &str = "01JD0000000000000000000012";
const MANAGER_USER_ID: &str = "01JD0000000000000000000015";
const HYGIENIST_USER_ID: &str = "01JD0000000000000000000017";

struct Reply {
    status: StatusCode,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }
}

async fn send(app: &Router, request: Request<Body>) -> (Reply, Option<String>) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let set_cookie = response.headers().get(header::SET_COOKIE).map(|value| {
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
    (Reply { status, body }, set_cookie)
}

fn get(path: &str, cookie: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder().method(Method::GET).uri(path);
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    builder.body(Body::empty()).unwrap()
}

fn post(path: &str, cookie: Option<&str>, body: Value) -> Request<Body> {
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
    let (reply, cookie) = send(
        app,
        post("/api/session", None, json!({ "user_id": user_id })),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
    cookie.unwrap()
}

async fn register_patient(
    app: &Router,
    front_desk: &str,
    key: &str,
    first_name: &str,
    last_name: &str,
    phone: &str,
) -> (String, String) {
    let (reg, _) = send(
        app,
        post(
            "/api/patients",
            Some(front_desk),
            json!({
                "idempotency_key": key,
                "home_office_id": DEMO_OFFICE_ID,
                "person": {
                    "first_name": first_name,
                    "last_name": last_name,
                    "birth_date": "1985-04-12",
                    "mobile_phone": phone
                },
                "responsible_person_id": null
            }),
        ),
    )
    .await;
    assert_eq!(reg.status, StatusCode::CREATED, "{}", reg.json());
    let body = reg.json();
    (
        body["patient_id"].as_str().unwrap().to_string(),
        body["chart_id"].as_str().unwrap().to_string(),
    )
}

#[tokio::test]
async fn perio_exam_versions_route_returns_original_finalized_current_revisions_and_enforces_chart_view()
 {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    let front_desk = sign_in(&app, DEMO_STOCK_FRONT_DESK_USER_ID).await;
    let dentist = sign_in(&app, DENTIST_USER_ID).await;

    let (_, chart_id) = register_patient(
        &app,
        &front_desk,
        "perio-versions-p1",
        "Nora",
        "Vance",
        "5552101122",
    )
    .await;
    let (_, other_chart_id) = register_patient(
        &app,
        &front_desk,
        "perio-versions-p2",
        "Clara",
        "Mercer",
        "5552101199",
    )
    .await;
    let today: String = store
        .call(|db| {
            prakari::dates::date_text(prakari::local_time::local_today(db, DEMO_OFFICE_ID).unwrap())
        })
        .await
        .unwrap();

    let (recorded, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/commands"),
            Some(&dentist),
            json!({
                "idempotency_key": "ver-record-e0",
                "commands": [{
                    "command": "record_perio_readings",
                    "input": {
                        "chart_id": chart_id,
                        "exam_on": today,
                        "entries": [
                            { "teeth": { "first": 3, "last": 3 }, "sites": ["MB"], "depth_mm": 4 }
                        ]
                    }
                }]
            }),
        ),
    )
    .await;
    assert_eq!(recorded.status, StatusCode::OK, "{}", recorded.json());

    let (current_before, _) = send(
        &app,
        get(&format!("/api/charts/{chart_id}/perio"), Some(&dentist)),
    )
    .await;
    assert_eq!(current_before.status, StatusCode::OK);
    let exam_id = current_before.json()["id"].as_str().unwrap().to_string();

    let (finished, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/commands"),
            Some(&dentist),
            json!({
                "idempotency_key": "ver-finish-e0",
                "commands": [{
                    "command": "finish_perio_exam",
                    "exam_id": exam_id,
                    "acknowledge_incomplete": true
                }]
            }),
        ),
    )
    .await;
    assert_eq!(finished.status, StatusCode::OK, "{}", finished.json());

    let (amended, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/commands"),
            Some(&dentist),
            json!({
                "idempotency_key": "ver-amend-e0",
                "commands": [{
                    "command": "revise_perio_exam",
                    "exam_id": exam_id,
                    "entries": [
                        { "teeth": { "first": 3, "last": 3 }, "sites": ["MB"], "depth_mm": 5 }
                    ],
                    "reason": "transcription correction"
                }]
            }),
        ),
    )
    .await;
    assert_eq!(amended.status, StatusCode::OK, "{}", amended.json());

    let (versions_reply, _) = send(
        &app,
        get(
            &format!("/api/charts/{chart_id}/perio/exams/{exam_id}/versions"),
            Some(&dentist),
        ),
    )
    .await;
    assert_eq!(
        versions_reply.status,
        StatusCode::OK,
        "{}",
        versions_reply.json()
    );
    let versions = versions_reply.json();
    assert_eq!(versions["exam_id"], exam_id);
    assert_eq!(versions["chart_id"], chart_id);

    let orig_3mb = versions["original_finalized"]["sites"]
        .as_array()
        .unwrap()
        .iter()
        .find(|site| site["tooth"] == 3 && site["site"] == "MB")
        .unwrap();
    assert_eq!(orig_3mb["depth_mm"], 4);

    let curr_3mb = versions["current"]["sites"]
        .as_array()
        .unwrap()
        .iter()
        .find(|site| site["tooth"] == 3 && site["site"] == "MB")
        .unwrap();
    assert_eq!(curr_3mb["depth_mm"], 5);

    let revisions = versions["revisions"].as_array().unwrap();
    assert_eq!(revisions.len(), 1);
    assert_eq!(revisions[0]["actor_user_id"], DENTIST_USER_ID);
    assert_eq!(revisions[0]["reason"], "transcription correction");
    assert_eq!(revisions[0]["changes"][0]["tooth"], 3);
    assert_eq!(revisions[0]["changes"][0]["site"], "MB");
    assert_eq!(revisions[0]["changes"][0]["field"], "depth_mm");
    assert_eq!(revisions[0]["changes"][0]["before"], "4");
    assert_eq!(revisions[0]["changes"][0]["after"], "5");

    let (wrong_chart, _) = send(
        &app,
        get(
            &format!("/api/charts/{other_chart_id}/perio/exams/{exam_id}/versions"),
            Some(&dentist),
        ),
    )
    .await;
    assert_eq!(wrong_chart.status, StatusCode::NOT_FOUND);

    let (unknown_exam, _) = send(
        &app,
        get(
            &format!("/api/charts/{chart_id}/perio/exams/01JZZZZZZZZZZZZZZZZZZZZZZZ/versions"),
            Some(&dentist),
        ),
    )
    .await;
    assert_eq!(unknown_exam.status, StatusCode::NOT_FOUND);

    let (denied_existing, _) = send(
        &app,
        get(
            &format!("/api/charts/{chart_id}/perio/exams/{exam_id}/versions"),
            Some(&front_desk),
        ),
    )
    .await;
    let (denied_unknown, _) = send(
        &app,
        get(
            &format!("/api/charts/{chart_id}/perio/exams/01JZZZZZZZZZZZZZZZZZZZZZZZ/versions"),
            Some(&front_desk),
        ),
    )
    .await;
    assert_eq!(denied_existing.status, StatusCode::FORBIDDEN);
    assert_eq!(denied_unknown.status, StatusCode::FORBIDDEN);
    assert_eq!(denied_existing.json(), denied_unknown.json());
}

#[tokio::test]
async fn practice_policy_forbid_delete_finalized_perio_blocks_finalized_enter_in_error_via_http() {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    let front_desk = sign_in(&app, DEMO_STOCK_FRONT_DESK_USER_ID).await;
    let dentist = sign_in(&app, DENTIST_USER_ID).await;
    let manager = sign_in(&app, MANAGER_USER_ID).await;

    let (_, chart_id) = register_patient(
        &app,
        &front_desk,
        "perio-policy-p1",
        "Mina",
        "Keller",
        "5552102233",
    )
    .await;
    let today: String = store
        .call(|db| {
            prakari::dates::date_text(prakari::local_time::local_today(db, DEMO_OFFICE_ID).unwrap())
        })
        .await
        .unwrap();

    let (recorded, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/commands"),
            Some(&dentist),
            json!({
                "idempotency_key": "pol-record-e0",
                "commands": [{
                    "command": "record_perio_readings",
                    "input": {
                        "chart_id": chart_id,
                        "exam_on": today,
                        "entries": [
                            { "teeth": { "first": 3, "last": 3 }, "sites": ["MB"], "depth_mm": 4 }
                        ]
                    }
                }]
            }),
        ),
    )
    .await;
    assert_eq!(recorded.status, StatusCode::OK, "{}", recorded.json());

    let (current, _) = send(
        &app,
        get(&format!("/api/charts/{chart_id}/perio"), Some(&dentist)),
    )
    .await;
    let exam_id = current.json()["id"].as_str().unwrap().to_string();

    let (finished, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/commands"),
            Some(&dentist),
            json!({
                "idempotency_key": "pol-finish-e0",
                "commands": [{
                    "command": "finish_perio_exam",
                    "exam_id": exam_id,
                    "acknowledge_incomplete": true
                }]
            }),
        ),
    )
    .await;
    assert_eq!(finished.status, StatusCode::OK, "{}", finished.json());

    let (policies_before, _) = send(&app, get("/api/practice/policies", Some(&manager))).await;
    assert_eq!(policies_before.status, StatusCode::OK);
    let policies_json = policies_before.json();
    assert_eq!(policies_json["forbid_delete_finalized_perio"], false);

    let (updated, _) = send(
        &app,
        post(
            "/api/practice/policies",
            Some(&manager),
            json!({
                "idempotency_key": "pol-forbid-finalized-perio",
                "late_cancel_hours": policies_json["late_cancel_hours"],
                "late_cancel_fee_cents": policies_json["late_cancel_fee_cents"],
                "late_cancel_fee_code": policies_json["late_cancel_fee_code"],
                "long_visit_threshold_minutes": policies_json["long_visit_threshold_minutes"],
                "long_visit_deposit_cents": policies_json["long_visit_deposit_cents"],
                "forbid_delete_finalized_perio": true
            }),
        ),
    )
    .await;
    assert_eq!(updated.status, StatusCode::OK, "{}", updated.json());
    assert_eq!(updated.json()["forbid_delete_finalized_perio"], true);

    let (current_blocked, _) = send(
        &app,
        get(&format!("/api/charts/{chart_id}/perio"), Some(&dentist)),
    )
    .await;
    assert_eq!(current_blocked.status, StatusCode::OK);
    let blocked_json = current_blocked.json();
    let allowed_actions = blocked_json["allowed_actions"].as_array().unwrap();
    assert!(
        !allowed_actions
            .iter()
            .any(|action| action == "entered_in_error")
    );
    assert_eq!(
        blocked_json["enter_in_error_refusal"],
        "Practice policy forbids deleting or entering a finalized periodontal exam in error."
    );

    let (denied_delete, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/commands"),
            Some(&dentist),
            json!({
                "idempotency_key": "pol-delete-e0",
                "commands": [{
                    "command": "enter_in_error",
                    "stream": { "perio_exam": exam_id },
                    "reason": "attempt delete"
                }]
            }),
        ),
    )
    .await;
    assert_eq!(
        denied_delete.status,
        StatusCode::CONFLICT,
        "{}",
        denied_delete.json()
    );
    assert_eq!(
        denied_delete.json()["error"],
        "finalized_perio_delete_forbidden"
    );
    assert_eq!(
        denied_delete.json()["message"],
        "Practice policy forbids deleting or entering a finalized periodontal exam in error."
    );

    let (still_readable, _) = send(
        &app,
        get(
            &format!("/api/charts/{chart_id}/perio/exams/{exam_id}/versions"),
            Some(&dentist),
        ),
    )
    .await;
    assert_eq!(still_readable.status, StatusCode::OK);
    assert_eq!(still_readable.json()["current"]["status"], "finished");
}

#[tokio::test]
async fn perio_site_writes_detect_stale_revision_conflict_auto_merge_disjoint_and_resolve_explicitly()
 {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    let front_desk = sign_in(&app, DEMO_STOCK_FRONT_DESK_USER_ID).await;
    let dentist = sign_in(&app, DENTIST_USER_ID).await;
    let hygienist = sign_in(&app, HYGIENIST_USER_ID).await;

    let (_, chart_id) = register_patient(
        &app,
        &front_desk,
        "perio-conflict-p1",
        "Sora",
        "Lin",
        "5552103344",
    )
    .await;
    let today: String = store
        .call(|db| {
            prakari::dates::date_text(prakari::local_time::local_today(db, DEMO_OFFICE_ID).unwrap())
        })
        .await
        .unwrap();

    let (seeded, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/commands"),
            Some(&dentist),
            json!({
                "idempotency_key": "conf-seed",
                "commands": [{
                    "command": "record_perio_readings",
                    "input": {
                        "chart_id": chart_id,
                        "exam_on": today,
                        "entries": [
                            { "teeth": { "first": 14, "last": 14 }, "sites": ["B"], "depth_mm": 3 }
                        ]
                    }
                }]
            }),
        ),
    )
    .await;
    assert_eq!(seeded.status, StatusCode::OK, "{}", seeded.json());

    let (initial, _) = send(
        &app,
        get(&format!("/api/charts/{chart_id}/perio"), Some(&dentist)),
    )
    .await;
    assert_eq!(initial.status, StatusCode::OK);
    let exam_id = initial.json()["id"].as_str().unwrap().to_string();
    assert_eq!(initial.json()["revision"], 1);

    let (client_a, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/commands"),
            Some(&dentist),
            json!({
                "idempotency_key": "conf-client-a",
                "commands": [{
                    "command": "record_perio_readings",
                    "input": {
                        "chart_id": chart_id,
                        "exam_on": today,
                        "entries": [
                            { "teeth": { "first": 3, "last": 3 }, "sites": ["MB"], "depth_mm": 4 }
                        ],
                        "expected_revision": 1
                    }
                }]
            }),
        ),
    )
    .await;
    assert_eq!(client_a.status, StatusCode::OK, "{}", client_a.json());

    let (disjoint_b, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/commands"),
            Some(&hygienist),
            json!({
                "idempotency_key": "conf-client-b-disjoint",
                "commands": [{
                    "command": "add_perio_readings",
                    "exam_id": exam_id,
                    "entries": [
                        { "teeth": { "first": 3, "last": 3 }, "sites": ["B"], "depth_mm": 5 }
                    ],
                    "expected_revision": 1
                }]
            }),
        ),
    )
    .await;
    assert_eq!(disjoint_b.status, StatusCode::OK, "{}", disjoint_b.json());

    let (conflict_b, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/commands"),
            Some(&hygienist),
            json!({
                "idempotency_key": "conf-client-b-overlap",
                "commands": [{
                    "command": "add_perio_readings",
                    "exam_id": exam_id,
                    "entries": [
                        { "teeth": { "first": 3, "last": 3 }, "sites": ["MB"], "depth_mm": 6 }
                    ],
                    "expected_revision": 1
                }]
            }),
        ),
    )
    .await;
    assert_eq!(
        conflict_b.status,
        StatusCode::CONFLICT,
        "{}",
        conflict_b.json()
    );
    let conflict_body = conflict_b.json();
    assert_eq!(conflict_body["error"], "perio_site_conflict");
    assert_eq!(conflict_body["tooth"], 3);
    assert_eq!(conflict_body["site"], "MB");
    assert_eq!(conflict_body["committed_depth_mm"], 4);
    assert_eq!(conflict_body["attempted_depth_mm"], 6);
    assert_eq!(conflict_body["current_revision"], 3);

    let (hyg_resolve, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/commands"),
            Some(&hygienist),
            json!({
                "idempotency_key": "conf-hyg-resolve-denied",
                "commands": [{
                    "command": "add_perio_readings",
                    "exam_id": exam_id,
                    "entries": [
                        { "teeth": { "first": 3, "last": 3 }, "sites": ["MB"], "depth_mm": 6 }
                    ],
                    "expected_revision": 3,
                    "resolve_conflict": true
                }]
            }),
        ),
    )
    .await;
    assert_eq!(
        hyg_resolve.status,
        StatusCode::FORBIDDEN,
        "{}",
        hyg_resolve.json()
    );

    let (unchanged, _) = send(
        &app,
        get(&format!("/api/charts/{chart_id}/perio"), Some(&dentist)),
    )
    .await;
    let unchanged_3mb = unchanged.json()["sites"]
        .as_array()
        .unwrap()
        .iter()
        .find(|site| site["tooth"] == 3 && site["site"] == "MB")
        .unwrap()
        .clone();
    assert_eq!(unchanged_3mb["depth_mm"], 4);
    assert_eq!(unchanged.json()["revision"], 3);

    let (resolved, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/commands"),
            Some(&dentist),
            json!({
                "idempotency_key": "conf-dentist-resolve",
                "commands": [{
                    "command": "record_perio_readings",
                    "input": {
                        "chart_id": chart_id,
                        "exam_on": today,
                        "entries": [
                            { "teeth": { "first": 3, "last": 3 }, "sites": ["MB"], "depth_mm": 6 }
                        ],
                        "expected_revision": 3,
                        "resolve_conflict": true
                    }
                }]
            }),
        ),
    )
    .await;
    assert_eq!(resolved.status, StatusCode::OK, "{}", resolved.json());

    let (after_resolve, _) = send(
        &app,
        get(&format!("/api/charts/{chart_id}/perio"), Some(&dentist)),
    )
    .await;
    let resolved_3mb = after_resolve.json()["sites"]
        .as_array()
        .unwrap()
        .iter()
        .find(|site| site["tooth"] == 3 && site["site"] == "MB")
        .unwrap()
        .clone();
    assert_eq!(resolved_3mb["depth_mm"], 6);
    assert_eq!(after_resolve.json()["revision"], 4);
}

#[tokio::test]
async fn stale_resolve_conflict_returns_409_perio_site_conflict_without_overwriting_intervening_write()
 {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    let front_desk = sign_in(&app, DEMO_STOCK_FRONT_DESK_USER_ID).await;
    let dentist = sign_in(&app, DENTIST_USER_ID).await;

    let (_, chart_id) = register_patient(
        &app,
        &front_desk,
        "perio-stale-resolve-p1",
        "Hana",
        "Okafor",
        "5552104455",
    )
    .await;
    let today: String = store
        .call(|db| {
            prakari::dates::date_text(prakari::local_time::local_today(db, DEMO_OFFICE_ID).unwrap())
        })
        .await
        .unwrap();

    let (seeded, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/commands"),
            Some(&dentist),
            json!({
                "idempotency_key": "sr-seed",
                "commands": [{
                    "command": "record_perio_readings",
                    "input": {
                        "chart_id": chart_id,
                        "exam_on": today,
                        "entries": [
                            { "teeth": { "first": 14, "last": 14 }, "sites": ["B"], "depth_mm": 3 }
                        ]
                    }
                }]
            }),
        ),
    )
    .await;
    assert_eq!(seeded.status, StatusCode::OK, "{}", seeded.json());

    let (initial, _) = send(
        &app,
        get(&format!("/api/charts/{chart_id}/perio"), Some(&dentist)),
    )
    .await;
    let exam_id = initial.json()["id"].as_str().unwrap().to_string();
    assert_eq!(initial.json()["revision"], 1);

    let (client_a, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/commands"),
            Some(&dentist),
            json!({
                "idempotency_key": "sr-client-a",
                "commands": [{
                    "command": "add_perio_readings",
                    "exam_id": exam_id,
                    "entries": [
                        { "teeth": { "first": 3, "last": 3 }, "sites": ["MB"], "depth_mm": 4 }
                    ],
                    "expected_revision": 1
                }]
            }),
        ),
    )
    .await;
    assert_eq!(client_a.status, StatusCode::OK, "{}", client_a.json());

    let (client_c, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/commands"),
            Some(&dentist),
            json!({
                "idempotency_key": "sr-client-c",
                "commands": [{
                    "command": "add_perio_readings",
                    "exam_id": exam_id,
                    "entries": [
                        { "teeth": { "first": 3, "last": 3 }, "sites": ["MB"], "depth_mm": 7 }
                    ],
                    "expected_revision": 2
                }]
            }),
        ),
    )
    .await;
    assert_eq!(client_c.status, StatusCode::OK, "{}", client_c.json());

    let (stale_resolve, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/commands"),
            Some(&dentist),
            json!({
                "idempotency_key": "sr-client-b-stale-resolve",
                "commands": [{
                    "command": "add_perio_readings",
                    "exam_id": exam_id,
                    "entries": [
                        { "teeth": { "first": 3, "last": 3 }, "sites": ["MB"], "depth_mm": 6 }
                    ],
                    "expected_revision": 2,
                    "resolve_conflict": true
                }]
            }),
        ),
    )
    .await;
    assert_eq!(
        stale_resolve.status,
        StatusCode::CONFLICT,
        "{}",
        stale_resolve.json()
    );
    let conflict_body = stale_resolve.json();
    assert_eq!(conflict_body["error"], "perio_site_conflict");
    assert_eq!(conflict_body["tooth"], 3);
    assert_eq!(conflict_body["site"], "MB");
    assert_eq!(conflict_body["committed_depth_mm"], 7);
    assert_eq!(conflict_body["attempted_depth_mm"], 6);
    assert_eq!(conflict_body["current_revision"], 3);

    let (still_seven, _) = send(
        &app,
        get(&format!("/api/charts/{chart_id}/perio"), Some(&dentist)),
    )
    .await;
    let site_3mb = still_seven.json()["sites"]
        .as_array()
        .unwrap()
        .iter()
        .find(|site| site["tooth"] == 3 && site["site"] == "MB")
        .unwrap()
        .clone();
    assert_eq!(site_3mb["depth_mm"], 7);
    assert_eq!(still_seven.json()["revision"], 3);

    let (fresh_resolve, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/commands"),
            Some(&dentist),
            json!({
                "idempotency_key": "sr-client-b-fresh-resolve",
                "commands": [{
                    "command": "add_perio_readings",
                    "exam_id": exam_id,
                    "entries": [
                        { "teeth": { "first": 3, "last": 3 }, "sites": ["MB"], "depth_mm": 6 }
                    ],
                    "expected_revision": 3,
                    "resolve_conflict": true
                }]
            }),
        ),
    )
    .await;
    assert_eq!(
        fresh_resolve.status,
        StatusCode::OK,
        "{}",
        fresh_resolve.json()
    );

    let (after_fresh, _) = send(
        &app,
        get(&format!("/api/charts/{chart_id}/perio"), Some(&dentist)),
    )
    .await;
    let final_3mb = after_fresh.json()["sites"]
        .as_array()
        .unwrap()
        .iter()
        .find(|site| site["tooth"] == 3 && site["site"] == "MB")
        .unwrap()
        .clone();
    assert_eq!(final_3mb["depth_mm"], 6);
    assert_eq!(after_fresh.json()["revision"], 4);
}
