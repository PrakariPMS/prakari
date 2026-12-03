use api::app::{AppState, Mode, router};
use api::startup;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use prakari::demo::{DEMO_BILLING_USER_ID, DEMO_OFFICE_ID, DEMO_STOCK_FRONT_DESK_USER_ID};
use serde_json::{Value, json};
use tower::ServiceExt;

const DENTIST_USER_ID: &str = "01JD0000000000000000000012";
const HYGIENIST_USER_ID: &str = "01JD0000000000000000000017";
const DENTIST_PROVIDER_ID: &str = "01JD0000000000000000000030";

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

async fn register_covered_patient(
    app: &Router,
    front_desk: &str,
    effective_from: &str,
) -> (String, String, String) {
    let (reg, _) = send(
        app,
        post(
            "/api/patients",
            Some(front_desk),
            json!({
                "idempotency_key": "perio-clinical-reg",
                "home_office_id": DEMO_OFFICE_ID,
                "person": {
                    "first_name": "Elena",
                    "last_name": "Ramos",
                    "birth_date": "1982-05-11",
                    "mobile_phone": "5552109988"
                },
                "responsible_person_id": null
            }),
        ),
    )
    .await;
    assert_eq!(reg.status, StatusCode::CREATED, "{}", reg.json());
    let body = reg.json();
    let patient_id = body["patient_id"].as_str().unwrap().to_string();
    let chart_id = body["chart_id"].as_str().unwrap().to_string();
    let person_id = body["person_id"].as_str().unwrap().to_string();

    let (plans, _) = send(app, get("/api/insurance-plans", Some(front_desk))).await;
    assert_eq!(plans.status, StatusCode::OK);
    let plan_id = plans
        .json()
        .as_array()
        .unwrap()
        .iter()
        .find(|plan| plan["carrier_name"] == "Delta" && plan["name"] == "PPO")
        .unwrap()["insurance_plan_id"]
        .as_str()
        .unwrap()
        .to_string();

    let (cov, _) = send(
        app,
        post(
            &format!("/api/patients/{patient_id}/coverage"),
            Some(front_desk),
            json!({
                "idempotency_key": "perio-clinical-cov",
                "insurance_plan_id": plan_id,
                "subscriber_person_id": person_id,
                "subscriber_relationship": "self",
                "member_id": "DL-PERIO-01",
                "group_number": null,
                "ordinal": "primary",
                "effective_from": effective_from,
                "demote_existing_primary": false
            }),
        ),
    )
    .await;
    assert_eq!(cov.status, StatusCode::OK, "{}", cov.json());
    let coverage_id = cov.json()["coverage_id"].as_str().unwrap().to_string();
    (patient_id, chart_id, coverage_id)
}

#[tokio::test]
async fn srp_recommendations_route_accepts_overrides_and_refuses_hygienist_and_invalid_states() {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    let front_desk = sign_in(&app, DEMO_STOCK_FRONT_DESK_USER_ID).await;
    let hygienist = sign_in(&app, HYGIENIST_USER_ID).await;
    let dentist = sign_in(&app, DENTIST_USER_ID).await;

    let (_, chart_id, _) = register_covered_patient(&app, &front_desk, "2026-01-01").await;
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
            Some(&hygienist),
            json!({
                "idempotency_key": "api-srp-perio",
                "commands": [{
                    "command": "record_perio_readings",
                    "input": {
                        "chart_id": chart_id,
                        "exam_on": today,
                        "entries": [
                            { "teeth": { "first": 1, "last": 4 }, "sites": ["B"], "depth_mm": 4, "recession_mm": 1 },
                            { "teeth": { "first": 9, "last": 12 }, "sites": ["B"], "depth_mm": 5, "recession_mm": 0 },
                            { "teeth": { "first": 17, "last": 19 }, "sites": ["B"], "depth_mm": 5, "recession_mm": 1 }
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
    assert_eq!(current.status, StatusCode::OK);
    let exam_id = current.json()["id"].as_str().unwrap().to_string();
    assert_eq!(current.json()["srp_recommendations"], json!([]));

    let (unfinalized, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/perio/exams/{exam_id}/srp-decisions"),
            Some(&dentist),
            json!({
                "idempotency_key": "api-srp-before-finish",
                "quadrant": "UR",
                "decision": "accepted"
            }),
        ),
    )
    .await;
    assert_eq!(unfinalized.status, StatusCode::CONFLICT);
    assert_eq!(unfinalized.json()["error"], "perio_exam_not_finished");

    let (finished, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/commands"),
            Some(&hygienist),
            json!({
                "idempotency_key": "api-srp-finish",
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

    let (after_finish, _) = send(
        &app,
        get(&format!("/api/charts/{chart_id}/perio"), Some(&dentist)),
    )
    .await;
    assert_eq!(after_finish.status, StatusCode::OK);
    let recs = after_finish.json()["srp_recommendations"].clone();
    assert_eq!(recs.as_array().unwrap().len(), 2);
    assert_eq!(recs[0]["quadrant"], "UR");
    assert_eq!(recs[0]["code"], "D4341");
    assert_eq!(recs[0]["qualifying_tooth_count"], 4);
    assert_eq!(recs[1]["quadrant"], "UL");

    let (hyg_forbidden, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/perio/exams/{exam_id}/srp-decisions"),
            Some(&hygienist),
            json!({
                "idempotency_key": "api-srp-hyg-forbid",
                "quadrant": "UR",
                "decision": "accepted"
            }),
        ),
    )
    .await;
    assert_eq!(hyg_forbidden.status, StatusCode::FORBIDDEN);

    let (stray, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/perio/exams/{exam_id}/srp-decisions"),
            Some(&dentist),
            json!({
                "idempotency_key": "api-srp-stray",
                "quadrant": "UR",
                "decision": "accepted",
                "extra": true
            }),
        ),
    )
    .await;
    assert_eq!(stray.status, StatusCode::BAD_REQUEST);

    let (accepted, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/perio/exams/{exam_id}/srp-decisions"),
            Some(&dentist),
            json!({
                "idempotency_key": "api-srp-accept-ur",
                "quadrant": "UR",
                "decision": "accepted"
            }),
        ),
    )
    .await;
    assert_eq!(accepted.status, StatusCode::OK, "{}", accepted.json());
    assert!(accepted.json()["plan_item_id"].as_str().is_some());

    let (overridden, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/perio/exams/{exam_id}/srp-decisions"),
            Some(&dentist),
            json!({
                "idempotency_key": "api-srp-override-ul",
                "quadrant": "UL",
                "decision": "overridden",
                "override_reason": "Monitor after oral hygiene reinforcement"
            }),
        ),
    )
    .await;
    assert_eq!(overridden.status, StatusCode::OK, "{}", overridden.json());
    assert_eq!(overridden.json()["plan_item_id"], Value::Null);

    let (summary, _) = send(
        &app,
        get(&format!("/api/charts/{chart_id}/summary"), Some(&dentist)),
    )
    .await;
    assert_eq!(summary.status, StatusCode::OK);
    assert_eq!(summary.json()["plan"]["items"].as_array().unwrap().len(), 1);
    assert_eq!(summary.json()["plan"]["items"][0]["code"], "D4341");
    assert_eq!(summary.json()["plan"]["items"][0]["target"], "upper_right");
}

#[tokio::test]
async fn api_proves_d4341_auto_attachment_d4910_interval_warning_on_claim_and_stage_on_referral() {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    let front_desk = sign_in(&app, DEMO_STOCK_FRONT_DESK_USER_ID).await;
    let hygienist = sign_in(&app, HYGIENIST_USER_ID).await;
    let dentist = sign_in(&app, DENTIST_USER_ID).await;
    let billing = sign_in(&app, DEMO_BILLING_USER_ID).await;

    let (today, five_weeks_ago): (String, String) = store
        .call(|db| {
            let today = prakari::local_time::local_today(db, DEMO_OFFICE_ID).unwrap();
            let five_weeks = today - chrono::Duration::days(35);
            (
                prakari::dates::date_text(today),
                prakari::dates::date_text(five_weeks),
            )
        })
        .await
        .unwrap();

    let (patient_id, chart_id, coverage_id) =
        register_covered_patient(&app, &front_desk, "2026-01-01").await;

    let (codes_reply, _) = send(
        &app,
        get(
            &format!("/api/charts/{chart_id}/procedure-codes"),
            Some(&dentist),
        ),
    )
    .await;
    assert_eq!(codes_reply.status, StatusCode::OK);
    let codes = codes_reply.json()["codes"].as_array().unwrap().clone();
    let find_code = |code: &str| {
        codes.iter().find(|entry| entry["code"] == code).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let d4341_id = find_code("D4341");
    let d4910_id = find_code("D4910");
    let prophy_id = find_code("DEMO-PROPHY");

    let (perio_post, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/commands"),
            Some(&hygienist),
            json!({
                "idempotency_key": "api-w13-perio",
                "commands": [{
                    "command": "record_perio_readings",
                    "input": {
                        "chart_id": chart_id,
                        "exam_on": five_weeks_ago,
                        "entries": [
                            { "teeth": { "first": 1, "last": 4 }, "sites": ["B"], "depth_mm": 5, "recession_mm": 1 }
                        ]
                    }
                }]
            }),
        ),
    )
    .await;
    assert_eq!(perio_post.status, StatusCode::OK, "{}", perio_post.json());
    let (exam_reply, _) = send(
        &app,
        get(&format!("/api/charts/{chart_id}/perio"), Some(&dentist)),
    )
    .await;
    let exam_id = exam_reply.json()["id"].as_str().unwrap().to_string();

    let (staged, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/commands"),
            Some(&dentist),
            json!({
                "idempotency_key": "api-w13-stage",
                "commands": [{
                    "command": "stage_perio_exam",
                    "exam_id": exam_id,
                    "stage": 3,
                    "grade": "B"
                }]
            }),
        ),
    )
    .await;
    assert_eq!(staged.status, StatusCode::OK, "{}", staged.json());

    let (srp_post, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/commands"),
            Some(&dentist),
            json!({
                "idempotency_key": "api-w13-srp",
                "commands": [{
                    "command": "complete_procedure",
                    "input": {
                        "chart_id": chart_id,
                        "procedure_code_id": d4341_id,
                        "service_date": five_weeks_ago,
                        "provider_id": DENTIST_PROVIDER_ID,
                        "office_id": DEMO_OFFICE_ID,
                        "target": { "numbering_system": "universal", "region_kind": "quadrant", "region": "upper_right" },
                        "plan_item_id": null,
                        "material": null,
                        "alloy": null
                    }
                }]
            }),
        ),
    )
    .await;
    assert_eq!(srp_post.status, StatusCode::OK, "{}", srp_post.json());

    let (claims_before, _) = send(
        &app,
        get(
            &format!("/api/patients/{patient_id}/claims"),
            Some(&billing),
        ),
    )
    .await;
    let srp_proc_id = claims_before.json()["unclaimed"][0]["procedures"][0]["procedure_id"]
        .as_str()
        .unwrap()
        .to_string();

    let (srp_claim, _) = send(
        &app,
        post(
            &format!("/api/patients/{patient_id}/claims"),
            Some(&billing),
            json!({
                "idempotency_key": "api-w13-srp-claim",
                "coverage_id": coverage_id,
                "procedure_ids": [srp_proc_id],
                "document_ids": []
            }),
        ),
    )
    .await;
    assert_eq!(srp_claim.status, StatusCode::OK, "{}", srp_claim.json());
    let srp_claim_id = srp_claim.json()["claim_id"].as_str().unwrap().to_string();

    let (srp_submit, _) = send(
        &app,
        post(
            &format!("/api/claims/{srp_claim_id}/submit"),
            Some(&billing),
            json!({ "idempotency_key": "api-w13-srp-submit" }),
        ),
    )
    .await;
    assert_eq!(srp_submit.status, StatusCode::OK, "{}", srp_submit.json());

    let (claims_after_srp, _) = send(
        &app,
        get(
            &format!("/api/patients/{patient_id}/claims"),
            Some(&billing),
        ),
    )
    .await;
    let submitted_srp = claims_after_srp.json()["claims"]
        .as_array()
        .unwrap()
        .iter()
        .find(|claim| claim["claim_id"] == srp_claim_id)
        .unwrap()
        .clone();
    assert_eq!(submitted_srp["attachments"].as_array().unwrap().len(), 1);
    assert_eq!(submitted_srp["attachments"][0]["kind"], "perio_chart");
    assert_eq!(
        submitted_srp["attachments"][0]["acquired_on"],
        five_weeks_ago
    );
    assert_eq!(submitted_srp["attachments"][0]["sent"], true);

    let (prophy_warn, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/commands"),
            Some(&hygienist),
            json!({
                "idempotency_key": "api-w13-prophy-warn",
                "commands": [{
                    "command": "complete_procedure",
                    "input": {
                        "chart_id": chart_id,
                        "procedure_code_id": prophy_id,
                        "service_date": today,
                        "provider_id": DENTIST_PROVIDER_ID,
                        "office_id": DEMO_OFFICE_ID,
                        "target": { "region_kind": "whole_mouth" },
                        "plan_item_id": null,
                        "material": null,
                        "alloy": null
                    }
                }]
            }),
        ),
    )
    .await;
    assert_eq!(prophy_warn.status, StatusCode::OK, "{}", prophy_warn.json());
    assert!(
        prophy_warn.json()["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|warning| {
                warning["kind"] == "clinical"
                    && warning["message"].as_str().unwrap().contains("D4910")
            })
    );

    let (early_d4910, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/commands"),
            Some(&hygienist),
            json!({
                "idempotency_key": "api-w13-early-d4910",
                "commands": [{
                    "command": "complete_procedure",
                    "input": {
                        "chart_id": chart_id,
                        "procedure_code_id": d4910_id,
                        "service_date": today,
                        "provider_id": DENTIST_PROVIDER_ID,
                        "office_id": DEMO_OFFICE_ID,
                        "target": { "region_kind": "whole_mouth" },
                        "plan_item_id": null,
                        "material": null,
                        "alloy": null
                    }
                }]
            }),
        ),
    )
    .await;
    assert_eq!(early_d4910.status, StatusCode::OK, "{}", early_d4910.json());
    let interval_msg = early_d4910.json()["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|warning| warning["kind"] == "clinical")
        .unwrap()["message"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(interval_msg.contains("8 weeks"));
    assert!(interval_msg.contains("payable on"));

    let (unclaimed_reply, _) = send(
        &app,
        get(
            &format!("/api/patients/{patient_id}/claims"),
            Some(&billing),
        ),
    )
    .await;
    let d4910_proc_id = unclaimed_reply.json()["unclaimed"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|day| day["procedures"].as_array().unwrap())
        .find(|proc_row| proc_row["code"] == "D4910")
        .unwrap()["procedure_id"]
        .as_str()
        .unwrap()
        .to_string();

    let (d4910_claim, _) = send(
        &app,
        post(
            &format!("/api/patients/{patient_id}/claims"),
            Some(&billing),
            json!({
                "idempotency_key": "api-w13-d4910-claim",
                "coverage_id": coverage_id,
                "procedure_ids": [d4910_proc_id],
                "document_ids": []
            }),
        ),
    )
    .await;
    assert_eq!(d4910_claim.status, StatusCode::OK, "{}", d4910_claim.json());
    let d4910_claim_id = d4910_claim.json()["claim_id"].as_str().unwrap().to_string();

    let (claims_final, _) = send(
        &app,
        get(
            &format!("/api/patients/{patient_id}/claims"),
            Some(&billing),
        ),
    )
    .await;
    let claims_final_json = claims_final.json();
    let d4910_card = claims_final_json["claims"]
        .as_array()
        .unwrap()
        .iter()
        .find(|claim| claim["claim_id"] == d4910_claim_id)
        .unwrap();
    assert_eq!(
        d4910_card["lines"][0]["clinical_warning"].as_str(),
        Some(interval_msg.as_str())
    );

    let (providers_reply, _) = send(&app, get("/api/referral-providers", Some(&dentist))).await;
    let recipient_id = providers_reply.json()[0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (ref_reply, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/referrals"),
            Some(&dentist),
            json!({
                "idempotency_key": "api-w13-referral",
                "recipient_provider_id": recipient_id,
                "referring_provider_id": DENTIST_PROVIDER_ID,
                "tooth": "3",
                "reason": "Periodontal consultation",
                "urgency": "soon"
            }),
        ),
    )
    .await;
    assert_eq!(
        ref_reply.status,
        StatusCode::CREATED,
        "{}",
        ref_reply.json()
    );

    let (refs_list, _) = send(
        &app,
        get(&format!("/api/charts/{chart_id}/referrals"), Some(&dentist)),
    )
    .await;
    assert_eq!(refs_list.status, StatusCode::OK);
    assert_eq!(
        refs_list.json()[0]["perio_diagnosis_summary"].as_str(),
        Some(format!("Periodontitis Stage III Grade B · diagnosed {five_weeks_ago}").as_str())
    );
}

#[tokio::test]
async fn practice_perio_thresholds_persist_validate_and_audit() {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    let manager = sign_in(&app, prakari::demo::DEMO_MANAGER_USER_ID).await;
    let dentist = sign_in(&app, DENTIST_USER_ID).await;

    let (initial, _) = send(&app, get("/api/practice/perio-thresholds", Some(&dentist))).await;
    assert_eq!(initial.status, StatusCode::OK);
    assert_eq!(
        initial.json(),
        json!({ "perio_warn_mm": 4, "perio_alert_mm": 6 })
    );

    let (forbidden, _) = send(
        &app,
        post(
            "/api/practice/perio-thresholds",
            Some(&dentist),
            json!({ "idempotency_key": "pt-denied", "perio_warn_mm": 3, "perio_alert_mm": 5 }),
        ),
    )
    .await;
    assert_eq!(forbidden.status, StatusCode::FORBIDDEN);

    let (invalid_order, _) = send(
        &app,
        post(
            "/api/practice/perio-thresholds",
            Some(&manager),
            json!({ "idempotency_key": "pt-bad-order", "perio_warn_mm": 5, "perio_alert_mm": 5 }),
        ),
    )
    .await;
    assert_eq!(invalid_order.status, StatusCode::BAD_REQUEST);
    assert_eq!(
        invalid_order.json()["error"],
        json!("invalid_perio_thresholds")
    );

    let (invalid_range, _) = send(
        &app,
        post(
            "/api/practice/perio-thresholds",
            Some(&manager),
            json!({ "idempotency_key": "pt-bad-range", "perio_warn_mm": 3, "perio_alert_mm": 16 }),
        ),
    )
    .await;
    assert_eq!(invalid_range.status, StatusCode::BAD_REQUEST);

    let (unknown_field, _) = send(
        &app,
        post(
            "/api/practice/perio-thresholds",
            Some(&manager),
            json!({ "idempotency_key": "pt-extra", "perio_warn_mm": 3, "perio_alert_mm": 5, "bogus": 1 }),
        ),
    )
    .await;
    assert_eq!(unknown_field.status, StatusCode::BAD_REQUEST);

    let (saved, _) = send(
        &app,
        post(
            "/api/practice/perio-thresholds",
            Some(&manager),
            json!({ "idempotency_key": "pt-save-1", "perio_warn_mm": 3, "perio_alert_mm": 5 }),
        ),
    )
    .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.json());
    assert_eq!(
        saved.json(),
        json!({ "perio_warn_mm": 3, "perio_alert_mm": 5 })
    );

    let (reloaded, _) = send(&app, get("/api/practice/perio-thresholds", Some(&dentist))).await;
    assert_eq!(reloaded.status, StatusCode::OK);
    assert_eq!(
        reloaded.json(),
        json!({ "perio_warn_mm": 3, "perio_alert_mm": 5 })
    );

    let audited: i64 = store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT COUNT(*) FROM audit_event WHERE action = 'set_perio_thresholds' AND outcome = 'success'",
                    [],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(audited, 1);
}

#[tokio::test]
async fn perio_plaque_calculus_indices_revisions_and_cal_comparison_work_end_to_end() {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    let front_desk = sign_in(&app, DEMO_STOCK_FRONT_DESK_USER_ID).await;
    let dentist = sign_in(&app, DENTIST_USER_ID).await;
    let (_patient_id, chart_id, _plan_id) =
        register_covered_patient(&app, &front_desk, "2026-01-01").await;

    let (prior_res, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/commands"),
            Some(&dentist),
            json!({
                "idempotency_key": "plq-prior-1",
                "commands": [{
                    "command": "record_perio_readings",
                    "input": {
                        "chart_id": chart_id,
                        "exam_on": "2026-06-01",
                        "entries": [
                            { "teeth": { "first": 3, "last": 3 }, "sites": ["DB"], "depth_mm": 3, "recession_mm": 1, "bleeding": false, "plaque": false, "calculus": false },
                            { "teeth": { "first": 3, "last": 3 }, "sites": ["B"], "depth_mm": 4, "recession_mm": 1, "bleeding": false, "plaque": true, "calculus": false }
                        ]
                    }
                }]
            }),
        ),
    )
    .await;
    assert_eq!(prior_res.status, StatusCode::OK, "{}", prior_res.json());

    let (curr_res, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/commands"),
            Some(&dentist),
            json!({
                "idempotency_key": "plq-curr-1",
                "commands": [{
                    "command": "record_perio_readings",
                    "input": {
                        "chart_id": chart_id,
                        "exam_on": "2026-07-01",
                        "entries": [
                            { "teeth": { "first": 3, "last": 3 }, "sites": ["DB"], "depth_mm": 5, "recession_mm": 2, "bleeding": true, "plaque": true, "calculus": true },
                            { "teeth": { "first": 3, "last": 3 }, "sites": ["B"], "depth_mm": 4, "recession_mm": 1, "bleeding": false, "plaque": false, "calculus": false }
                        ]
                    }
                }]
            }),
        ),
    )
    .await;
    assert_eq!(curr_res.status, StatusCode::OK, "{}", curr_res.json());

    let (perio_res, _) = send(
        &app,
        get(&format!("/api/charts/{chart_id}/perio"), Some(&dentist)),
    )
    .await;
    assert_eq!(perio_res.status, StatusCode::OK);
    let exam = perio_res.json();
    let exam_id = exam["id"].as_str().unwrap().to_string();
    assert_eq!(exam["plaque_sites"], json!(1));
    assert_eq!(exam["plaque_pct_tenths"], json!(500));
    assert_eq!(exam["calculus_sites"], json!(1));
    assert_eq!(exam["calculus_pct_tenths"], json!(500));

    let (summary_res, _) = send(
        &app,
        get(&format!("/api/charts/{chart_id}/summary"), Some(&dentist)),
    )
    .await;
    assert_eq!(summary_res.status, StatusCode::OK);
    let latest_summary = &summary_res.json()["perio_exams"][0];
    assert_eq!(latest_summary["plaque_sites"], json!(1));
    assert_eq!(latest_summary["plaque_pct_tenths"], json!(500));
    assert_eq!(latest_summary["calculus_sites"], json!(1));
    assert_eq!(latest_summary["calculus_pct_tenths"], json!(500));

    let (cmp_res, _) = send(
        &app,
        get(
            &format!("/api/charts/{chart_id}/perio/exams/{exam_id}/comparison"),
            Some(&dentist),
        ),
    )
    .await;
    assert_eq!(cmp_res.status, StatusCode::OK);
    let db_site = cmp_res.json()["sites"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["tooth"] == json!(3) && s["site"] == json!("DB"))
        .cloned()
        .unwrap();
    assert_eq!(db_site["cal_mm"], json!(7));
    assert_eq!(db_site["previous_cal_mm"], json!(4));
    assert_eq!(db_site["cal_change_mm"], json!(3));

    let (finish_res, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/commands"),
            Some(&dentist),
            json!({
                "idempotency_key": "plq-finish-1",
                "commands": [{
                    "command": "finish_perio_exam",
                    "exam_id": exam_id,
                    "acknowledge_incomplete": true
                }]
            }),
        ),
    )
    .await;
    assert_eq!(finish_res.status, StatusCode::OK, "{}", finish_res.json());

    let (revise_res, _) = send(
        &app,
        post(
            &format!("/api/charts/{chart_id}/commands"),
            Some(&dentist),
            json!({
                "idempotency_key": "plq-revise-1",
                "commands": [{
                    "command": "revise_perio_exam",
                    "exam_id": exam_id,
                    "reason": "Corrected plaque and calculus on #3 B",
                    "entries": [
                        { "teeth": { "first": 3, "last": 3 }, "sites": ["B"], "depth_mm": null, "bleeding": null, "plaque": true, "calculus": true }
                    ]
                }]
            }),
        ),
    )
    .await;
    assert_eq!(revise_res.status, StatusCode::OK, "{}", revise_res.json());

    let (versions_res, _) = send(
        &app,
        get(
            &format!("/api/charts/{chart_id}/perio/exams/{exam_id}/versions"),
            Some(&dentist),
        ),
    )
    .await;
    assert_eq!(versions_res.status, StatusCode::OK);
    let changes = versions_res.json()["revisions"][0]["changes"]
        .as_array()
        .unwrap()
        .clone();
    assert!(changes.iter().any(|c| c["field"] == json!("plaque")));
    assert!(changes.iter().any(|c| c["field"] == json!("calculus")));
}
