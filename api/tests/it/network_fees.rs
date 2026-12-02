use api::app::{AppState, Mode, router};
use api::startup;
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use prakari::demo::{DEMO_MANAGER_USER_ID, DEMO_STOCK_FRONT_DESK_USER_ID};
use prakari::permissions::Permission;
use serde_json::{Value, json};
use tower::ServiceExt;

const UNKNOWN: &str = "01JD00000000000000000099ZZ";
const MALFORMED: &str = "not-a-valid-id";
const DEMO_OFFICE: &str = "01JD0000000000000000000003";
const DENTIST: &str = "01JD0000000000000000000030";
const HYGIENIST: &str = "01JD0000000000000000000031";
const CLINICIAN_USER: &str = "01JD0000000000000000000012";
const SCHEDULE_ONLY_USER: &str = "01JD0000000000000000009001";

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

fn get_anon(path: &str) -> Request<Body> {
    Request::builder()
        .method(Method::GET)
        .uri(path)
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

async fn insert_schedule_only_user(store: &Store) {
    store
        .call(|db| {
            db.conn()
                .execute(
                    "INSERT INTO user (id, name) VALUES (?1, 'Schedule Only')",
                    [SCHEDULE_ONLY_USER],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO role (id, name) VALUES ('schedule-only-api', 'Schedule Only')",
                    [],
                )
                .unwrap();
            for perm in [Permission::ScheduleView, Permission::ScheduleBook] {
                db.conn()
                    .execute(
                        "INSERT INTO role_permission (role_id, permission) VALUES ('schedule-only-api', ?1)",
                        [perm.as_str()],
                    )
                    .unwrap();
            }
            db.conn()
                .execute(
                    "INSERT INTO user_role (id, user_id, role_id, effective_from) \
                     VALUES ('01JD0000000000000000009002', ?1, 'schedule-only-api', '2020-01-01')",
                    [SCHEDULE_ONLY_USER],
                )
                .unwrap();
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn provider_plan_networks_endpoints_enforce_permissions_and_do_not_leak_existence() {
    let (app, _store) = demo();
    let front_desk = cookie_for(&app, DEMO_STOCK_FRONT_DESK_USER_ID).await;
    let manager = cookie_for(&app, DEMO_MANAGER_USER_ID).await;

    let unauth_get = send(&app, get_anon("/api/provider-plan-networks")).await;
    assert_eq!(unauth_get.status, StatusCode::UNAUTHORIZED);

    let unauth_post = send(
        &app,
        post_anon(
            "/api/provider-plan-networks",
            json!({
                "idempotency_key": "unauth-net",
                "provider_id": DENTIST,
                "insurance_plan_id": UNKNOWN,
                "in_network": false,
            }),
        ),
    )
    .await;
    assert_eq!(unauth_post.status, StatusCode::UNAUTHORIZED);

    let denied_get = send(&app, get("/api/provider-plan-networks", &front_desk)).await;
    assert_eq!(denied_get.status, StatusCode::FORBIDDEN);
    assert_eq!(
        parse_json(&denied_get.body),
        json!({ "error": "forbidden" })
    );

    let initial = send(&app, get("/api/provider-plan-networks", &manager)).await;
    assert_eq!(initial.status, StatusCode::OK);
    let catalog = parse_json(&initial.body);
    let delta_ppo_id = catalog["plans"]
        .as_array()
        .unwrap()
        .iter()
        .find(|plan| plan["carrier_name"] == "Delta" && plan["plan_name"] == "PPO")
        .unwrap()["insurance_plan_id"]
        .as_str()
        .unwrap()
        .to_string();

    for (key, provider_id, plan_id) in [
        ("deny-real", DENTIST, delta_ppo_id.as_str()),
        ("deny-missing", UNKNOWN, UNKNOWN),
        ("deny-malformed", MALFORMED, MALFORMED),
    ] {
        let denied = send(
            &app,
            post_json(
                "/api/provider-plan-networks",
                &front_desk,
                json!({
                    "idempotency_key": key,
                    "provider_id": provider_id,
                    "insurance_plan_id": plan_id,
                    "in_network": false,
                }),
            ),
        )
        .await;
        assert_eq!(denied.status, StatusCode::FORBIDDEN);
        assert_eq!(parse_json(&denied.body), json!({ "error": "forbidden" }));
    }

    let bad_provider = send(
        &app,
        post_json(
            "/api/provider-plan-networks",
            &manager,
            json!({
                "idempotency_key": "bad-prov",
                "provider_id": UNKNOWN,
                "insurance_plan_id": delta_ppo_id,
                "in_network": false,
            }),
        ),
    )
    .await;
    assert_eq!(bad_provider.status, StatusCode::NOT_FOUND);
    assert_eq!(
        parse_json(&bad_provider.body)["error"],
        json!("unknown_provider")
    );

    let bad_plan = send(
        &app,
        post_json(
            "/api/provider-plan-networks",
            &manager,
            json!({
                "idempotency_key": "bad-plan",
                "provider_id": DENTIST,
                "insurance_plan_id": UNKNOWN,
                "in_network": false,
            }),
        ),
    )
    .await;
    assert_eq!(bad_plan.status, StatusCode::NOT_FOUND);
    assert_eq!(
        parse_json(&bad_plan.body)["error"],
        json!("unknown_insurance_plan")
    );

    let body = json!({
        "idempotency_key": "set-dentist-delta-oon",
        "provider_id": DENTIST,
        "insurance_plan_id": delta_ppo_id,
        "in_network": false,
    });
    let updated = send(
        &app,
        post_json("/api/provider-plan-networks", &manager, body.clone()),
    )
    .await;
    assert_eq!(updated.status, StatusCode::OK);
    assert_eq!(
        parse_json(&updated.body),
        json!({
            "provider_id": DENTIST,
            "insurance_plan_id": delta_ppo_id,
            "in_network": false,
        })
    );

    let replayed = send(
        &app,
        post_json("/api/provider-plan-networks", &manager, body),
    )
    .await;
    assert_eq!(replayed.status, StatusCode::OK);
    assert_eq!(parse_json(&replayed.body), parse_json(&updated.body));

    let reloaded = send(&app, get("/api/provider-plan-networks", &manager)).await;
    assert_eq!(reloaded.status, StatusCode::OK);
    let statuses = parse_json(&reloaded.body)["statuses"]
        .as_array()
        .unwrap()
        .clone();
    let status = statuses
        .iter()
        .find(|row| row["provider_id"] == DENTIST && row["insurance_plan_id"] == delta_ppo_id)
        .unwrap();
    assert_eq!(status["in_network"], json!(false));
}

#[tokio::test]
async fn chart_estimate_provider_id_query_and_booking_day_book_visibility() {
    let (app, store) = demo();
    insert_schedule_only_user(&store).await;
    let manager = cookie_for(&app, DEMO_MANAGER_USER_ID).await;
    let clinician = cookie_for(&app, CLINICIAN_USER).await;
    let schedule_only = cookie_for(&app, SCHEDULE_ONLY_USER).await;

    let (felix_patient_id, felix_chart_id, felix_plan_id, felix_plan_label, restorative_type_id, today) =
        store
            .call(|db| {
                let (patient_id, chart_id, plan_id, carrier_name, plan_name): (
                    String,
                    String,
                    String,
                    String,
                    String,
                ) = db
                    .conn()
                    .query_row(
                        "SELECT patient.id, chart.id, plan.id, carrier.name, plan.name \
                         FROM patient \
                         JOIN person ON person.id = patient.person_id \
                         JOIN chart ON chart.patient_id = patient.id AND chart.role = 'office' \
                         JOIN coverage ON coverage.chart_id = chart.id AND coverage.ordinal = 'primary' \
                         JOIN insurance_plan plan ON plan.id = coverage.insurance_plan_id \
                         JOIN carrier ON carrier.id = plan.carrier_id \
                         WHERE carrier.name = 'Delta' AND plan.name = 'PPO' \
                           AND coverage.effective_to IS NULL \
                         ORDER BY patient.id LIMIT 1",
                        [],
                        |row| {
                            Ok((
                                row.get(0)?,
                                row.get(1)?,
                                row.get(2)?,
                                row.get(3)?,
                                row.get(4)?,
                            ))
                        },
                    )
                    .unwrap();
                let plan_label = if plan_name.starts_with(&carrier_name) {
                    plan_name
                } else {
                    format!("{carrier_name} {plan_name}")
                };
                let appt_type_id: String = db
                    .conn()
                    .query_row(
                        "SELECT id FROM appointment_type WHERE provider_role = 'dentist' LIMIT 1",
                        [],
                        |row| row.get(0),
                    )
                    .unwrap();
                let today = prakari::local_time::local_today(db, DEMO_OFFICE)
                    .unwrap()
                    .to_string();
                db.conn()
                    .execute(
                        "UPDATE insurance_plan \
                         SET deductible_kind = 'amount', deductible_cents = 0, \
                             coinsurance_kind = 'percent', coinsurance_percent = 50, \
                             annual_max_kind = 'unlimited', annual_max_cents = NULL \
                         WHERE id = ?1",
                        [plan_id.as_str()],
                    )
                    .unwrap();
                (
                    patient_id,
                    chart_id,
                    plan_id,
                    plan_label,
                    appt_type_id,
                    today,
                )
            })
            .await
            .unwrap();

    let crown_code_id = "01JD0000000000000000000069";
    let plan_crown = send(
        &app,
        post_json(
            &format!("/api/charts/{felix_chart_id}/commands"),
            &clinician,
            json!({
                "idempotency_key": "plan-felix-crown",
                "commands": [{
                    "command": "plan_items",
                    "items": [{
                        "procedure_code_id": crown_code_id,
                        "target": {
                            "numbering_system": "universal",
                            "tooth": "14",
                            "surfaces": null,
                            "region_kind": null,
                            "region": null,
                        },
                        "phase": 1,
                        "material": null,
                        "alloy": null,
                    }],
                }],
            }),
        ),
    )
    .await;
    assert_eq!(plan_crown.status, StatusCode::OK);

    let toggle = send(
        &app,
        post_json(
            "/api/provider-plan-networks",
            &manager,
            json!({
                "idempotency_key": "dentist-oon-delta",
                "provider_id": DENTIST,
                "insurance_plan_id": felix_plan_id,
                "in_network": false,
            }),
        ),
    )
    .await;
    assert_eq!(toggle.status, StatusCode::OK);

    let empty_provider = send(
        &app,
        get(
            &format!("/api/charts/{felix_chart_id}/estimate?provider_id="),
            &clinician,
        ),
    )
    .await;
    assert_eq!(empty_provider.status, StatusCode::BAD_REQUEST);

    let forbidden_estimate = send(
        &app,
        get(
            &format!("/api/charts/{felix_chart_id}/estimate?provider_id={UNKNOWN}"),
            &schedule_only,
        ),
    )
    .await;
    assert_eq!(forbidden_estimate.status, StatusCode::FORBIDDEN);
    assert_eq!(
        parse_json(&forbidden_estimate.body),
        json!({ "error": "forbidden" })
    );

    let unknown_provider = send(
        &app,
        get(
            &format!("/api/charts/{felix_chart_id}/estimate?provider_id={UNKNOWN}"),
            &clinician,
        ),
    )
    .await;
    assert_eq!(unknown_provider.status, StatusCode::NOT_FOUND);

    let crown_line = |body: &Value| {
        body["lines"]
            .as_array()
            .unwrap()
            .iter()
            .find(|line| line["code"] == "DEMO-CRN" && line["target"] == "14")
            .unwrap()
            .clone()
    };

    let oon_estimate = send(
        &app,
        get(
            &format!("/api/charts/{felix_chart_id}/estimate?provider_id={DENTIST}"),
            &clinician,
        ),
    )
    .await;
    assert_eq!(oon_estimate.status, StatusCode::OK);
    let oon_json = parse_json(&oon_estimate.body);
    assert_eq!(oon_json["coverages"][0]["in_network"], json!(false));
    assert_eq!(crown_line(&oon_json)["writeoff_cents"], json!(0));

    let in_estimate = send(
        &app,
        get(
            &format!("/api/charts/{felix_chart_id}/estimate?provider_id={HYGIENIST}"),
            &clinician,
        ),
    )
    .await;
    assert_eq!(in_estimate.status, StatusCode::OK);
    let in_json = parse_json(&in_estimate.body);
    assert_eq!(in_json["coverages"][0]["in_network"], json!(true));
    assert!(crown_line(&in_json)["writeoff_cents"].as_i64().unwrap() > 0);

    let providers_path = format!(
        "/api/booking-providers?office_id={DEMO_OFFICE}&date={today}&appointment_type_id={restorative_type_id}&patient_id={felix_patient_id}"
    );
    let visible_providers = send(&app, get(&providers_path, &manager)).await;
    assert_eq!(visible_providers.status, StatusCode::OK);
    let visible_json = parse_json(&visible_providers.body);
    let dentist_row = visible_json["providers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == DENTIST)
        .unwrap();
    assert_eq!(dentist_row["out_of_network_plan"], json!(felix_plan_label));

    let hidden_providers = send(&app, get(&providers_path, &schedule_only)).await;
    assert_eq!(hidden_providers.status, StatusCode::OK);
    let hidden_json = parse_json(&hidden_providers.body);
    let hidden_dentist_row = hidden_json["providers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == DENTIST)
        .unwrap();
    assert_eq!(hidden_dentist_row["out_of_network_plan"], Value::Null);

    let day_path = format!("/api/day-book?office_id={DEMO_OFFICE}&date={today}");
    let visible_day = send(&app, get(&day_path, &manager)).await;
    assert_eq!(visible_day.status, StatusCode::OK);
    let felix_card = parse_json(&visible_day.body)["appointments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|card| card["patient_id"] == felix_patient_id)
        .cloned();
    if let Some(card) = felix_card {
        assert_eq!(card["out_of_network_plan"], json!(felix_plan_label));
    }

    let hidden_day = send(&app, get(&day_path, &schedule_only)).await;
    assert_eq!(hidden_day.status, StatusCode::OK);
    for card in parse_json(&hidden_day.body)["appointments"]
        .as_array()
        .unwrap()
    {
        assert_eq!(card["out_of_network_plan"], Value::Null);
    }
}
