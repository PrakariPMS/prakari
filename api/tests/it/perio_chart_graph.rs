use api::app::{AppState, Mode, router};
use api::startup;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use prakari::demo::{DEMO_BILLING_USER_ID, DEMO_OFFICE_ID, DEMO_STOCK_FRONT_DESK_USER_ID};
use serde_json::{Value, json};
use tower::ServiceExt;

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

async fn register_patient(app: &Router, front_desk: &str, last_name: &str) -> (String, String) {
    let (reply, _) = send(
        app,
        post(
            "/api/patients",
            Some(front_desk),
            json!({
                "idempotency_key": format!("reg-{last_name}"),
                "home_office_id": DEMO_OFFICE_ID,
                "person": {
                    "first_name": "Nora",
                    "last_name": last_name,
                    "birth_date": "1988-05-14",
                    "mobile_phone": "3035550199"
                },
                "responsible_person_id": null
            }),
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.json());
    let body = reply.json();
    (
        body["patient_id"].as_str().unwrap().to_string(),
        body["chart_id"].as_str().unwrap().to_string(),
    )
}

async fn app_and_chart(tag: &str) -> (Router, String, String, String, String) {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store, Mode::Demo), None);
    let front_desk = sign_in(&app, DEMO_STOCK_FRONT_DESK_USER_ID).await;
    let hygienist = sign_in(&app, HYGIENIST_USER_ID).await;
    let billing = sign_in(&app, DEMO_BILLING_USER_ID).await;
    let (patient_id, chart_id) = register_patient(&app, &front_desk, tag).await;
    (app, chart_id, patient_id, hygienist, billing)
}

#[tokio::test]
async fn perio_readings_and_revision_round_trip_mgj_and_mucogingival_defect_and_refuse_out_of_range()
 {
    let (app, chart_id, _, hygienist, _) = app_and_chart("MgjTest").await;
    let (post_reply, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/commands"),
            Some(&hygienist),
            json!({
                "idempotency_key": "mgj-record-1",
                "commands": [{
                    "command": "record_perio_readings",
                    "input": {
                        "chart_id": chart_id,
                        "exam_on": "2026-11-12",
                        "entries": [{
                            "teeth": { "first": 3, "last": 3 },
                            "sites": ["MB"],
                            "depth_mm": 5,
                            "bleeding": true,
                            "suppuration": true,
                            "recession_mm": 2,
                            "mgj_mm": 2,
                            "mucogingival_defect": true
                        }]
                    }
                }]
            }),
        ),
    )
    .await;
    assert_eq!(post_reply.status, StatusCode::OK, "{}", post_reply.json());

    let (read_reply, _) = send(
        &app,
        get(&format!("/api/charts/{chart_id}/perio"), Some(&hygienist)),
    )
    .await;
    assert_eq!(read_reply.status, StatusCode::OK);
    let exam = read_reply.json();
    let exam_id = exam["id"].as_str().unwrap().to_string();
    let site = &exam["sites"][0];
    assert_eq!(site["tooth"], 3);
    assert_eq!(site["site"], "MB");
    assert_eq!(site["depth_mm"], 5);
    assert_eq!(site["recession_mm"], 2);
    assert_eq!(site["cal_mm"], 7);
    assert_eq!(site["mgj_mm"], 2);
    assert_eq!(site["mucogingival_defect"], true);

    let (bad_reply, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/commands"),
            Some(&hygienist),
            json!({
                "idempotency_key": "mgj-bad",
                "commands": [{
                    "command": "record_perio_readings",
                    "input": {
                        "chart_id": chart_id,
                        "exam_on": "2026-11-12",
                        "entries": [{
                            "teeth": { "first": 3, "last": 3 },
                            "sites": ["B"],
                            "depth_mm": null,
                            "bleeding": null,
                            "mgj_mm": 16
                        }]
                    }
                }]
            }),
        ),
    )
    .await;
    assert_eq!(bad_reply.status, StatusCode::CONFLICT);
    assert_eq!(bad_reply.json()["error"], "mgj_out_of_range");
    assert_eq!(bad_reply.json()["message"], "Enter MGJ from 0 to 15 mm.");

    let (rev_reply, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/commands"),
            Some(&hygienist),
            json!({
                "idempotency_key": "mgj-revise",
                "commands": [{
                    "command": "revise_perio_exam",
                    "exam_id": exam_id,
                    "entries": [{
                        "teeth": { "first": 3, "last": 3 },
                        "sites": ["MB"],
                        "depth_mm": null,
                        "bleeding": null,
                        "mgj_mm": 1,
                        "mucogingival_defect": false
                    }],
                    "reason": "updated mucogingival measurement"
                }]
            }),
        ),
    )
    .await;
    assert_eq!(rev_reply.status, StatusCode::OK, "{}", rev_reply.json());

    let (after_reply, _) = send(
        &app,
        get(&format!("/api/charts/{chart_id}/perio"), Some(&hygienist)),
    )
    .await;
    assert_eq!(after_reply.status, StatusCode::OK);
    let updated = &after_reply.json()["sites"][0];
    assert_eq!(updated["mgj_mm"], 1);
    assert_eq!(updated["mucogingival_defect"], false);
}

#[tokio::test]
async fn perio_exam_export_route_preserves_zero_mm_versus_unavailable_and_enforces_chart_view() {
    let (app, chart_id, patient_id, hygienist, billing) = app_and_chart("ExportTest").await;
    let (post_reply, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/commands"),
            Some(&hygienist),
            json!({
                "idempotency_key": "zero-vs-blank",
                "commands": [{
                    "command": "record_perio_readings",
                    "input": {
                        "chart_id": chart_id,
                        "exam_on": "2026-11-12",
                        "entries": [
                            {
                                "teeth": { "first": 3, "last": 3 },
                                "sites": ["MB"],
                                "depth_mm": 0,
                                "bleeding": false,
                                "mgj_mm": 2,
                                "mucogingival_defect": true
                            },
                            {
                                "teeth": { "first": 3, "last": 3 },
                                "sites": ["DB"],
                                "depth_mm": null,
                                "bleeding": null,
                                "under_threshold": true
                            }
                        ]
                    }
                }]
            }),
        ),
    )
    .await;
    assert_eq!(post_reply.status, StatusCode::OK, "{}", post_reply.json());

    let (exam_reply, _) = send(
        &app,
        get(&format!("/api/charts/{chart_id}/perio"), Some(&hygienist)),
    )
    .await;
    let exam_id = exam_reply.json()["id"].as_str().unwrap().to_string();

    let (denied_real, _) = send(
        &app,
        get(
            &format!("/api/charts/{chart_id}/perio/exams/{exam_id}/export"),
            Some(&billing),
        ),
    )
    .await;
    let (denied_unknown, _) = send(
        &app,
        get(
            "/api/charts/no-such-chart/perio/exams/no-such-exam/export",
            Some(&billing),
        ),
    )
    .await;
    assert_eq!(denied_real.status, StatusCode::FORBIDDEN);
    assert_eq!(denied_unknown.status, StatusCode::FORBIDDEN);

    let (export_reply, _) = send(
        &app,
        get(
            &format!("/api/charts/{chart_id}/perio/exams/{exam_id}/export"),
            Some(&hygienist),
        ),
    )
    .await;
    assert_eq!(export_reply.status, StatusCode::OK);
    let body = export_reply.json();
    assert_eq!(body["exam_id"], exam_id);
    assert_eq!(body["exam_on"], "2026-11-12");
    assert_eq!(body["patient_id"], patient_id);
    assert_eq!(body["margin_convention"], "apical_positive");
    assert_eq!(body["cal_formula"], "PD + GM; apical positive");

    let sites = body["sites"].as_array().unwrap();
    let mb = sites
        .iter()
        .find(|s| s["tooth"] == 3 && s["site"] == "MB")
        .unwrap();
    assert_eq!(mb["depth_mm"], 0);
    assert_eq!(mb["depth_state"], "measured");
    assert_eq!(mb["mgj_mm"], 2);
    assert_eq!(mb["mucogingival_defect"], true);

    let b = sites
        .iter()
        .find(|s| s["tooth"] == 3 && s["site"] == "B")
        .unwrap();
    assert_eq!(b["depth_mm"], Value::Null);
    assert_eq!(b["depth_state"], "unavailable");

    let db = sites
        .iter()
        .find(|s| s["tooth"] == 3 && s["site"] == "DB")
        .unwrap();
    assert_eq!(db["depth_mm"], Value::Null);
    assert_eq!(db["depth_state"], "under_threshold");
}

#[tokio::test]
async fn surface_recession_route_keeps_surface_scope_separate_from_sites_and_enforces_permissions()
{
    let (app, chart_id, _, hygienist, billing) = app_and_chart("SurfaceRecTest").await;
    let (post_reply, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/commands"),
            Some(&hygienist),
            json!({
                "idempotency_key": "pd5-for-surf",
                "commands": [{
                    "command": "record_perio_readings",
                    "input": {
                        "chart_id": chart_id,
                        "exam_on": "2026-11-12",
                        "entries": [{
                            "teeth": { "first": 3, "last": 3 },
                            "sites": ["MB"],
                            "depth_mm": 5,
                            "bleeding": null
                        }]
                    }
                }]
            }),
        ),
    )
    .await;
    assert_eq!(post_reply.status, StatusCode::OK, "{}", post_reply.json());
    let (exam_reply, _) = send(
        &app,
        get(&format!("/api/charts/{chart_id}/perio"), Some(&hygienist)),
    )
    .await;
    let exam_id = exam_reply.json()["id"].as_str().unwrap().to_string();

    let (denied, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/perio/surface-recession"),
            Some(&billing),
            json!({
                "idempotency_key": "surf-denied",
                "exam_id": exam_id,
                "tooth": 3,
                "surface": "facial",
                "max_recession_mm": 2
            }),
        ),
    )
    .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);

    let (unknown_field, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/perio/surface-recession"),
            Some(&hygienist),
            json!({
                "idempotency_key": "surf-stray",
                "exam_id": exam_id,
                "tooth": 3,
                "surface": "facial",
                "max_recession_mm": 2,
                "extra_field": true
            }),
        ),
    )
    .await;
    assert_eq!(unknown_field.status, StatusCode::BAD_REQUEST);

    let payload = json!({
        "idempotency_key": "surf-ok-1",
        "exam_id": exam_id,
        "tooth": 3,
        "surface": "facial",
        "max_recession_mm": 2
    });
    let (ok_reply, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/perio/surface-recession"),
            Some(&hygienist),
            payload.clone(),
        ),
    )
    .await;
    assert_eq!(ok_reply.status, StatusCode::OK, "{}", ok_reply.json());
    assert_eq!(ok_reply.json()["exam_id"], exam_id);

    let (replay_reply, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/perio/surface-recession"),
            Some(&hygienist),
            payload,
        ),
    )
    .await;
    assert_eq!(replay_reply.status, StatusCode::OK);
    assert_eq!(replay_reply.json()["exam_id"], exam_id);

    let (after_reply, _) = send(
        &app,
        get(&format!("/api/charts/{chart_id}/perio"), Some(&hygienist)),
    )
    .await;
    assert_eq!(after_reply.status, StatusCode::OK);
    let exam = after_reply.json();
    assert_eq!(exam["sites"].as_array().unwrap().len(), 1);
    assert_eq!(exam["sites"][0]["tooth"], 3);
    assert_eq!(exam["sites"][0]["site"], "MB");
    assert_eq!(exam["sites"][0]["depth_mm"], 5);
    assert_eq!(exam["sites"][0]["recession_mm"], Value::Null);
    assert_eq!(exam["sites"][0]["cal_mm"], Value::Null);

    assert_eq!(
        exam["teeth"],
        json!([{
            "tooth": 3,
            "mobility": null,
            "surface_observations": {
                "facial_max_recession_mm": 2,
                "lingual_max_recession_mm": null,
                "scope": "surface-level observation"
            }
        }])
    );

    let (bad_rec, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/perio/surface-recession"),
            Some(&hygienist),
            json!({
                "idempotency_key": "surf-bad-rec",
                "exam_id": exam_id,
                "tooth": 3,
                "surface": "lingual",
                "max_recession_mm": 20
            }),
        ),
    )
    .await;
    assert_eq!(bad_rec.status, StatusCode::CONFLICT);
    assert_eq!(bad_rec.json()["error"], "recession_out_of_range");
}
