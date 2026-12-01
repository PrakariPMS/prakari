use api::app::{AppState, Mode, router};
use api::startup;
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use prakari::demo::{
    DEMO_BILLING_USER_ID, DEMO_MANAGER_USER_ID, DEMO_OFFICE_ID, DEMO_STOCK_FRONT_DESK_USER_ID,
    DEMO_USER_ID,
};
use serde_json::{Value, json};
use tower::ServiceExt;

const UNKNOWN: &str = "01JD00000000000000000099ZZ";
const DHMO_SCHEDULE: &str = "01JD0000000000000000000087";
const PROPHY_CODE: &str = "01JD0000000000000000000068";
const COMPOSITE_CODE: &str = "01JD0000000000000000000076";
const DENTIST_PROVIDER: &str = "01JD0000000000000000000030";
const CLINICIAN_USER: &str = "01JD0000000000000000000012";

struct Reply {
    status: StatusCode,
    cookie: Option<String>,
    body: Vec<u8>,
}

async fn send(app: &Router, request: Request<Body>) -> Reply {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let cookie = response
        .headers()
        .get(header::SET_COOKIE)
        .map(|value| value.to_str().unwrap().to_string());
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec();
    Reply {
        status,
        cookie,
        body,
    }
}

fn demo() -> (Router, Store) {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    (app, store)
}

async fn cookie_for(app: &Router, user_id: &str) -> String {
    let sent = send(
        app,
        Request::builder()
            .method(Method::POST)
            .uri("/api/session")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(format!(r#"{{"user_id":"{user_id}"}}"#)))
            .unwrap(),
    )
    .await;
    assert_eq!(sent.status, StatusCode::OK);
    sent.cookie.unwrap().split(';').next().unwrap().to_string()
}

fn get(path: &str, cookie: &str) -> Request<Body> {
    Request::builder()
        .method(Method::GET)
        .uri(path)
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap()
}

fn post_json(path: &str, cookie: &str, body: Value) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::COOKIE, cookie)
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn post_anon(path: &str, body: Value) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn parse_json(bytes: &[u8]) -> Value {
    serde_json::from_slice(bytes).unwrap()
}

#[tokio::test]
async fn post_dhmo_plan_requires_authentication_and_setup_catalog_without_existence_leaks() {
    let (app, store) = demo();
    let front_desk = cookie_for(&app, DEMO_STOCK_FRONT_DESK_USER_ID).await;
    let manager = cookie_for(&app, DEMO_MANAGER_USER_ID).await;

    let anon = send(
        &app,
        post_anon(
            "/api/dhmo-plans",
            json!({
                "idempotency_key": "dhmo-anon",
                "carrier_name": "Cigna",
                "name": "DHMO Care",
                "monthly_capitation_cents": 2000,
                "fee_schedule_id": DHMO_SCHEDULE,
            }),
        ),
    )
    .await;
    assert_eq!(anon.status, StatusCode::UNAUTHORIZED);

    let denied_before: i64 = store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT COUNT(*) FROM audit_event \
                     WHERE user_id = ?1 AND action = 'create_dhmo_plan' AND outcome = 'denied'",
                    [DEMO_STOCK_FRONT_DESK_USER_ID],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap();

    let denied_real = send(
        &app,
        post_json(
            "/api/dhmo-plans",
            &front_desk,
            json!({
                "idempotency_key": "dhmo-fd-real",
                "carrier_name": "Cigna",
                "name": "DHMO Care",
                "monthly_capitation_cents": 2000,
                "fee_schedule_id": DHMO_SCHEDULE,
            }),
        ),
    )
    .await;
    let denied_after_real: i64 = store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT COUNT(*) FROM audit_event \
                     WHERE user_id = ?1 AND action = 'create_dhmo_plan' AND outcome = 'denied'",
                    [DEMO_STOCK_FRONT_DESK_USER_ID],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(denied_after_real - denied_before, 1);

    let denied_missing = send(
        &app,
        post_json(
            "/api/dhmo-plans",
            &front_desk,
            json!({
                "idempotency_key": "dhmo-fd-missing",
                "carrier_name": "Cigna",
                "name": "DHMO Care",
                "monthly_capitation_cents": 2000,
                "fee_schedule_id": UNKNOWN,
            }),
        ),
    )
    .await;
    let denied_after_missing: i64 = store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT COUNT(*) FROM audit_event \
                     WHERE user_id = ?1 AND action = 'create_dhmo_plan' AND outcome = 'denied'",
                    [DEMO_STOCK_FRONT_DESK_USER_ID],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(denied_after_missing - denied_after_real, 1);

    assert_eq!(denied_real.status, StatusCode::FORBIDDEN);
    assert_eq!(denied_missing.status, StatusCode::FORBIDDEN);
    assert_eq!(
        parse_json(&denied_real.body),
        parse_json(&denied_missing.body)
    );

    let unknown_field = send(
        &app,
        post_json(
            "/api/dhmo-plans",
            &manager,
            json!({
                "idempotency_key": "dhmo-extra",
                "carrier_name": "Cigna",
                "name": "DHMO Care",
                "monthly_capitation_cents": 2000,
                "fee_schedule_id": DHMO_SCHEDULE,
                "extra": true,
            }),
        ),
    )
    .await;
    assert_eq!(unknown_field.status, StatusCode::BAD_REQUEST);

    let empty_key = send(
        &app,
        post_json(
            "/api/dhmo-plans",
            &manager,
            json!({
                "idempotency_key": "",
                "carrier_name": "Cigna",
                "name": "DHMO Care",
                "monthly_capitation_cents": 2000,
                "fee_schedule_id": DHMO_SCHEDULE,
            }),
        ),
    )
    .await;
    assert_eq!(empty_key.status, StatusCode::BAD_REQUEST);

    let blank_carrier = send(
        &app,
        post_json(
            "/api/dhmo-plans",
            &manager,
            json!({
                "idempotency_key": "dhmo-blank-carrier",
                "carrier_name": "  ",
                "name": "DHMO Care",
                "monthly_capitation_cents": 2000,
                "fee_schedule_id": DHMO_SCHEDULE,
            }),
        ),
    )
    .await;
    assert_eq!(blank_carrier.status, StatusCode::CONFLICT);
    assert_eq!(
        parse_json(&blank_carrier.body)["error"],
        "carrier_name_required"
    );

    let neg_cap = send(
        &app,
        post_json(
            "/api/dhmo-plans",
            &manager,
            json!({
                "idempotency_key": "dhmo-neg-cap",
                "carrier_name": "Cigna",
                "name": "DHMO Care",
                "monthly_capitation_cents": -100,
                "fee_schedule_id": DHMO_SCHEDULE,
            }),
        ),
    )
    .await;
    assert_eq!(neg_cap.status, StatusCode::CONFLICT);
    assert_eq!(parse_json(&neg_cap.body)["error"], "negative_capitation");

    let missing_sched = send(
        &app,
        post_json(
            "/api/dhmo-plans",
            &manager,
            json!({
                "idempotency_key": "dhmo-missing-sched",
                "carrier_name": "Cigna",
                "name": "DHMO Care",
                "monthly_capitation_cents": 2000,
                "fee_schedule_id": UNKNOWN,
            }),
        ),
    )
    .await;
    assert_eq!(missing_sched.status, StatusCode::NOT_FOUND);
    assert_eq!(
        parse_json(&missing_sched.body)["error"],
        "unknown_fee_schedule"
    );

    let create_body = json!({
        "idempotency_key": "dhmo-create-1",
        "carrier_name": "Cigna",
        "name": "DHMO Care",
        "monthly_capitation_cents": 2150,
        "fee_schedule_id": DHMO_SCHEDULE,
    });
    let created = send(
        &app,
        post_json("/api/dhmo-plans", &manager, create_body.clone()),
    )
    .await;
    assert_eq!(created.status, StatusCode::OK);
    let created_json = parse_json(&created.body);
    assert_eq!(created_json["carrier_name"], "Cigna");
    assert_eq!(created_json["name"], "DHMO Care");
    assert_eq!(created_json["plan_kind"], "dhmo");
    assert_eq!(created_json["monthly_capitation_cents"], 2150);

    let replayed = send(&app, post_json("/api/dhmo-plans", &manager, create_body)).await;
    assert_eq!(replayed.status, StatusCode::OK);
    assert_eq!(parse_json(&replayed.body), created_json);

    let plans_reply = send(&app, get("/api/insurance-plans", &front_desk)).await;
    assert_eq!(plans_reply.status, StatusCode::OK);
    let plans = parse_json(&plans_reply.body);
    assert!(plans.as_array().unwrap().iter().any(|plan| {
        plan["insurance_plan_id"] == created_json["insurance_plan_id"]
            && plan["plan_kind"] == "dhmo"
            && plan["monthly_capitation_cents"] == 2150
    }));
}

#[tokio::test]
async fn dhmo_http_workflow_estimates_zero_patient_portion_posts_zero_balance_and_creates_capitation_encounter_claim()
 {
    let (app, _store) = demo();
    let desk = cookie_for(&app, DEMO_USER_ID).await;
    let clinician = cookie_for(&app, CLINICIAN_USER).await;
    let billing = cookie_for(&app, DEMO_BILLING_USER_ID).await;

    let plans_reply = send(&app, get("/api/insurance-plans", &desk)).await;
    assert_eq!(plans_reply.status, StatusCode::OK);
    let plans = parse_json(&plans_reply.body);
    let dhmo_plan = plans
        .as_array()
        .unwrap()
        .iter()
        .find(|plan| plan["carrier_name"] == "DeltaCare USA" && plan["name"] == "DHMO")
        .unwrap();
    let dhmo_plan_id = dhmo_plan["insurance_plan_id"].as_str().unwrap();

    let registered = send(
        &app,
        post_json(
            "/api/patients",
            &desk,
            json!({
                "idempotency_key": "dhmo-reg-patient",
                "home_office_id": DEMO_OFFICE_ID,
                "person": {
                    "first_name": "Elena",
                    "last_name": "Ramos",
                    "birth_date": "1988-04-12",
                    "mobile_phone": "3125550191",
                },
                "responsible_person_id": null,
            }),
        ),
    )
    .await;
    assert_eq!(registered.status, StatusCode::CREATED);
    let registered_json = parse_json(&registered.body);
    let patient_id = registered_json["patient_id"].as_str().unwrap();
    let person_id = registered_json["person_id"].as_str().unwrap();
    let chart_id = registered_json["chart_id"].as_str().unwrap();

    let enrolled = send(
        &app,
        post_json(
            &format!("/api/patients/{patient_id}/coverage"),
            &desk,
            json!({
                "idempotency_key": "dhmo-enroll",
                "insurance_plan_id": dhmo_plan_id,
                "subscriber_person_id": person_id,
                "subscriber_relationship": "self",
                "member_id": "DC-88412",
                "ordinal": "primary",
                "effective_from": "2020-01-01",
            }),
        ),
    )
    .await;
    assert_eq!(enrolled.status, StatusCode::OK);
    let coverage_id = parse_json(&enrolled.body)["coverage_id"]
        .as_str()
        .unwrap()
        .to_string();

    let registration_reply = send(
        &app,
        get(&format!("/api/patients/{patient_id}/registration"), &desk),
    )
    .await;
    assert_eq!(registration_reply.status, StatusCode::OK);
    let registration_json = parse_json(&registration_reply.body);
    assert_eq!(registration_json["coverage"][0]["plan_kind"], "dhmo");
    assert_eq!(
        registration_json["coverage"][0]["monthly_capitation_cents"],
        1850
    );

    let planned = send(
        &app,
        post_json(
            &format!("/api/charts/{chart_id}/commands"),
            &clinician,
            json!({
                "idempotency_key": "dhmo-plan",
                "commands": [
                    {
                        "command": "plan_items",
                        "items": [
                            {
                                "procedure_code_id": PROPHY_CODE,
                                "phase": 1,
                                "target": {
                                    "numbering_system": null,
                                    "tooth": null,
                                    "surfaces": null,
                                    "region_kind": "whole_mouth",
                                    "region": null
                                },
                                "material": null,
                                "alloy": null
                            },
                            {
                                "procedure_code_id": COMPOSITE_CODE,
                                "phase": 1,
                                "target": {
                                    "numbering_system": "universal",
                                    "tooth": "14",
                                    "surfaces": "MO",
                                    "region_kind": null,
                                    "region": null
                                },
                                "material": null,
                                "alloy": null
                            }
                        ]
                    }
                ]
            }),
        ),
    )
    .await;
    assert_eq!(planned.status, StatusCode::OK);

    let estimate_reply = send(
        &app,
        get(&format!("/api/charts/{chart_id}/estimate"), &clinician),
    )
    .await;
    assert_eq!(estimate_reply.status, StatusCode::OK);
    let estimate = parse_json(&estimate_reply.body);
    assert_eq!(estimate["coverages"][0]["plan_kind"], "dhmo");
    assert_eq!(estimate["coverages"][0]["monthly_capitation_cents"], 1850);
    assert_eq!(estimate["totals"]["insurer_cents"], 0);
    assert_eq!(estimate["totals"]["patient_cents"], 0);
    assert_eq!(
        estimate["totals"]["writeoff_cents"],
        estimate["totals"]["fee_cents"]
    );
    let est_lines = estimate["lines"].as_array().unwrap();
    assert_eq!(est_lines.len(), 2);
    for line in est_lines {
        assert_eq!(line["allowed_cents"], 0);
        assert_eq!(line["insurer_cents"], 0);
        assert_eq!(line["patient_cents"], 0);
        assert_eq!(line["writeoff_cents"], line["fee_cents"]);
        assert_eq!(line["basis"]["kind"], "dhmo");
    }

    let service_date = estimate["calculated_at"].as_str().unwrap()[..10].to_string();

    let completed = send(
        &app,
        post_json(
            &format!("/api/charts/{chart_id}/commands"),
            &clinician,
            json!({
                "idempotency_key": "dhmo-complete-both",
                "commands": [
                    {
                        "command": "complete_procedure",
                        "input": {
                            "chart_id": chart_id,
                            "procedure_code_id": PROPHY_CODE,
                            "office_id": DEMO_OFFICE_ID,
                            "provider_id": DENTIST_PROVIDER,
                            "service_date": service_date,
                            "target": {
                                "numbering_system": null,
                                "tooth": null,
                                "surfaces": null,
                                "region_kind": "whole_mouth",
                                "region": null
                            },
                            "plan_item_id": null,
                            "material": null,
                            "alloy": null
                        }
                    },
                    {
                        "command": "complete_procedure",
                        "input": {
                            "chart_id": chart_id,
                            "procedure_code_id": COMPOSITE_CODE,
                            "office_id": DEMO_OFFICE_ID,
                            "provider_id": DENTIST_PROVIDER,
                            "service_date": service_date,
                            "target": {
                                "numbering_system": "universal",
                                "tooth": "14",
                                "surfaces": "MO",
                                "region_kind": null,
                                "region": null
                            },
                            "plan_item_id": null,
                            "material": null,
                            "alloy": null
                        }
                    }
                ]
            }),
        ),
    )
    .await;
    assert_eq!(completed.status, StatusCode::OK);
    let ledger_before = send(
        &app,
        get(&format!("/api/patients/{patient_id}/ledger"), &billing),
    )
    .await;
    assert_eq!(ledger_before.status, StatusCode::OK);
    let completed_ids = parse_json(&ledger_before.body)["uncharged"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["procedure_id"].as_str().unwrap().to_string())
        .collect::<Vec<_>>();
    assert_eq!(completed_ids.len(), 2);
    let prophy_proc_id = completed_ids[0].clone();
    let composite_proc_id = completed_ids[1].clone();

    let charged = send(
        &app,
        post_json(
            &format!("/api/patients/{patient_id}/charges"),
            &billing,
            json!({
                "idempotency_key": "dhmo-post-charges",
                "procedure_ids": [prophy_proc_id, composite_proc_id],
            }),
        ),
    )
    .await;
    assert_eq!(charged.status, StatusCode::OK);

    let ledger_reply = send(
        &app,
        get(&format!("/api/patients/{patient_id}/ledger"), &billing),
    )
    .await;
    assert_eq!(ledger_reply.status, StatusCode::OK);
    let ledger = parse_json(&ledger_reply.body);
    assert_eq!(ledger["balance_cents"], 0);
    assert_eq!(ledger["patient_due_cents"], 0);
    assert_eq!(ledger["insurance_pending_cents"], 0);
    assert_eq!(ledger["write_off_pending_cents"], 0);

    let claims_before = send(
        &app,
        get(&format!("/api/patients/{patient_id}/claims"), &billing),
    )
    .await;
    assert_eq!(claims_before.status, StatusCode::OK);
    let claims_before_json = parse_json(&claims_before.body);
    assert_eq!(claims_before_json["coverages"][0]["plan_kind"], "dhmo");
    assert_eq!(
        claims_before_json["unclaimed"][0]["procedures"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    let created_claim = send(
        &app,
        post_json(
            &format!("/api/patients/{patient_id}/claims"),
            &billing,
            json!({
                "idempotency_key": "dhmo-new-claim",
                "coverage_id": coverage_id,
                "procedure_ids": [prophy_proc_id, composite_proc_id],
            }),
        ),
    )
    .await;
    assert_eq!(created_claim.status, StatusCode::OK);
    let claim_id = parse_json(&created_claim.body)["claim_id"]
        .as_str()
        .unwrap()
        .to_string();

    let claims_after = send(
        &app,
        get(&format!("/api/patients/{patient_id}/claims"), &billing),
    )
    .await;
    assert_eq!(claims_after.status, StatusCode::OK);
    let claim = &parse_json(&claims_after.body)["claims"][0];
    assert_eq!(claim["claim_id"], claim_id);
    assert_eq!(claim["claim_kind"], "encounter");
    assert_eq!(claim["allowed_cents"], 0);
    for line in claim["lines"].as_array().unwrap() {
        assert_eq!(line["expected_cents"], 0);
        assert_eq!(line["expected_basis"]["kind"], "dhmo");
        assert_eq!(line["in_network"], true);
    }

    let submitted = send(
        &app,
        post_json(
            &format!("/api/claims/{claim_id}/submit"),
            &billing,
            json!({ "idempotency_key": "dhmo-submit-claim" }),
        ),
    )
    .await;
    assert_eq!(submitted.status, StatusCode::OK);

    let closed = send(
        &app,
        post_json(
            &format!("/api/claims/{claim_id}/close"),
            &billing,
            json!({ "idempotency_key": "dhmo-close-claim" }),
        ),
    )
    .await;
    assert_eq!(closed.status, StatusCode::OK);

    let claims_closed = send(
        &app,
        get(&format!("/api/patients/{patient_id}/claims"), &billing),
    )
    .await;
    assert_eq!(claims_closed.status, StatusCode::OK);
    let closed_claim = &parse_json(&claims_closed.body)["claims"][0];
    assert_eq!(closed_claim["status"], "closed");
    assert_eq!(closed_claim["claim_kind"], "encounter");
}
