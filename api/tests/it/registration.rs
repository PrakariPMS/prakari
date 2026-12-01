use api::app::{AppState, Mode, router};
use api::startup;
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use prakari::db::{Clock, Db};
use prakari::demo::{self, DEMO_OFFICE_ID, DEMO_USER_ID};
use serde_json::{Value, json};
use tower::ServiceExt;

const TECHNICIAN: &str = "01JD0000000000000000009997";
const MISSING: &str = "01JD00000000000000000099ZZ";
const ADULT_BIRTH: &str = "1991-04-12";
const MINOR_BIRTH: &str = "2020-01-01";

struct Reply {
    status: StatusCode,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }
}

struct Desk {
    app: Router,
    store: Store,
    cookie: String,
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

async fn sign_in(app: &Router, user_id: &str) -> String {
    let (reply, cookie) = send(
        app,
        post_json("/api/session", None, json!({ "user_id": user_id })),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    cookie.unwrap()
}

async fn desk() -> Desk {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    let cookie = sign_in(&app, DEMO_USER_ID).await;
    Desk { app, store, cookie }
}

impl Desk {
    async fn get(&self, path: &str) -> Reply {
        send(&self.app, get(path, Some(&self.cookie))).await.0
    }

    async fn post(&self, path: &str, body: Value) -> Reply {
        send(&self.app, post_json(path, Some(&self.cookie), body))
            .await
            .0
    }

    async fn register(&self, key: &str, person: Value) -> Reply {
        self.post(
            "/api/patients",
            json!({
                "idempotency_key": key,
                "home_office_id": DEMO_OFFICE_ID,
                "person": person,
            }),
        )
        .await
    }

    async fn scalar(&self, sql: &'static str, id: String) -> Option<String> {
        self.store
            .call(move |db| db.conn().query_row(sql, [&id], |row| row.get(0)).unwrap())
            .await
            .unwrap()
    }
}

fn okafor(first_name: &str, birth_date: &str) -> Value {
    json!({
        "first_name": first_name,
        "last_name": "Okafor",
        "birth_date": birth_date,
        "mobile_phone": "(555) 014-2000",
        "email": "Ada.Okafor@Example.com",
    })
}

async fn registered(desk: &Desk, key: &str, first_name: &str) -> Value {
    let reply = desk.register(key, okafor(first_name, ADULT_BIRTH)).await;
    assert_eq!(reply.status, StatusCode::CREATED);
    reply.json()
}

async fn some_plan(desk: &Desk) -> String {
    let reply = desk.get("/api/insurance-plans").await;
    reply.json()[0]["insurance_plan_id"]
        .as_str()
        .unwrap()
        .to_string()
}

#[tokio::test]
async fn post_patients_registers_a_new_person_and_answers_201_with_the_three_ids() {
    let desk = desk().await;
    let reply = desk.register("register", okafor("Ada", ADULT_BIRTH)).await;
    assert_eq!(reply.status, StatusCode::CREATED);
    let body = reply.json();
    assert_eq!(body.as_object().unwrap().len(), 3);
    let patient_id = body["patient_id"].as_str().unwrap().to_string();
    assert_eq!(
        desk.scalar(
            "SELECT person.mobile_phone FROM patient JOIN person ON person.id = patient.person_id \
             WHERE patient.id = ?1",
            patient_id.clone()
        )
        .await,
        Some("5550142000".to_string())
    );
    assert_eq!(
        desk.scalar(
            "SELECT id FROM chart WHERE patient_id = ?1",
            patient_id.clone()
        )
        .await,
        Some(body["chart_id"].as_str().unwrap().to_string())
    );
    assert_eq!(
        desk.scalar(
            "SELECT person_id FROM responsible_party WHERE patient_id = ?1",
            patient_id
        )
        .await,
        Some(body["person_id"].as_str().unwrap().to_string())
    );
}

#[tokio::test]
async fn post_patients_repeated_with_the_same_key_returns_the_same_patient() {
    let desk = desk().await;
    let first = registered(&desk, "register", "Ada").await;
    let repeated = registered(&desk, "register", "Ada").await;
    assert_eq!(repeated, first);
}

#[tokio::test]
async fn a_duplicate_registration_answers_409_duplicate_patient_with_the_candidates() {
    let desk = desk().await;
    let first = registered(&desk, "first", "Ada").await;
    desk.store
        .call(|db| {
            db.conn()
                .execute(
                    "INSERT INTO external_identifier (source, entity_type, raw_value, target_id) \
                     SELECT 'demo', 'chart_number', 'C-4242', id FROM patient \
                     ORDER BY id DESC LIMIT 1",
                    [],
                )
                .unwrap();
        })
        .await
        .unwrap();
    let reply = desk.register("second", okafor("Adaeze", ADULT_BIRTH)).await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(
        reply.json(),
        json!({
            "error": "duplicate_patient",
            "message": "Someone with the same name and birth date, or the same mobile phone, is already on file.",
            "candidates": [{
                "person_id": first["person_id"],
                "patient_id": first["patient_id"],
                "display_name": "Ada Okafor",
                "birth_date": ADULT_BIRTH,
                "mobile_phone": "5550142000",
                "chart_number": "C-4242",
            }],
        })
    );
}

#[tokio::test]
async fn a_duplicate_registration_with_a_reason_answers_201() {
    let desk = desk().await;
    registered(&desk, "first", "Ada").await;
    let reply = desk
        .post(
            "/api/patients",
            json!({
                "idempotency_key": "second",
                "home_office_id": DEMO_OFFICE_ID,
                "person": okafor("Adaeze", ADULT_BIRTH),
                "duplicate_override": "Twin sister",
            }),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED);
    let patient_id = reply.json()["patient_id"].as_str().unwrap().to_string();
    assert_eq!(
        desk.scalar(
            "SELECT duplicate_override_reason FROM patient WHERE id = ?1",
            patient_id
        )
        .await,
        Some("Twin sister".to_string())
    );
}

#[tokio::test]
async fn a_blank_override_reason_answers_409_override_reason_required() {
    let desk = desk().await;
    registered(&desk, "first", "Ada").await;
    let reply = desk
        .post(
            "/api/patients",
            json!({
                "idempotency_key": "second",
                "home_office_id": DEMO_OFFICE_ID,
                "person": okafor("Adaeze", ADULT_BIRTH),
                "duplicate_override": "  ",
            }),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(
        reply.json(),
        json!({
            "error": "override_reason_required",
            "message": "A reason is required to register anyway.",
        })
    );
}

#[tokio::test]
async fn a_minor_without_a_guardian_answers_409_guardian_required() {
    let desk = desk().await;
    let reply = desk.register("child", okafor("Kit", MINOR_BIRTH)).await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(
        reply.json(),
        json!({
            "error": "guardian_required",
            "message": "Under 18 needs a guardian.",
        })
    );
}

#[tokio::test]
async fn a_minor_registers_with_a_guardian_found_by_person_search() {
    let desk = desk().await;
    let parent = registered(&desk, "parent", "Ada").await;
    let reply = desk
        .post(
            "/api/patients",
            json!({
                "idempotency_key": "child",
                "home_office_id": DEMO_OFFICE_ID,
                "person": {
                    "first_name": "Kit",
                    "last_name": "Okafor",
                    "birth_date": MINOR_BIRTH,
                },
                "responsible_person_id": parent["person_id"],
            }),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED);
    let patient_id = reply.json()["patient_id"].as_str().unwrap().to_string();
    let card = desk
        .get(&format!("/api/patients/{patient_id}/registration"))
        .await
        .json();
    assert_eq!(
        card["responsible_party"],
        json!({
            "person_id": parent["person_id"],
            "display_name": "Ada Okafor",
            "mobile_phone": "5550142000",
            "is_self": false,
            "is_guardian": true,
        })
    );
}

#[tokio::test]
async fn an_existing_person_becomes_a_patient_through_person_id() {
    let desk = desk().await;
    let created = desk
        .post(
            "/api/people",
            json!({
                "idempotency_key": "guarantor",
                "first_name": "Hal",
                "last_name": "Okafor",
                "birth_date": ADULT_BIRTH,
                "mobile_phone": "555-014-9999",
                "email": "hal@example.com",
            }),
        )
        .await;
    assert_eq!(created.status, StatusCode::OK);
    let person_id = created.json()["person_id"].as_str().unwrap().to_string();
    assert_eq!(created.json().as_object().unwrap().len(), 1);
    let reply = desk
        .post(
            "/api/patients",
            json!({
                "idempotency_key": "promote",
                "home_office_id": DEMO_OFFICE_ID,
                "person_id": person_id,
            }),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED);
    assert_eq!(reply.json()["person_id"], json!(person_id));
}

#[tokio::test]
async fn registering_an_existing_patient_by_person_id_answers_409_already_a_patient() {
    let desk = desk().await;
    let patient = registered(&desk, "first", "Ada").await;
    let reply = desk
        .post(
            "/api/patients",
            json!({
                "idempotency_key": "again",
                "home_office_id": DEMO_OFFICE_ID,
                "person_id": patient["person_id"],
            }),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(
        reply.json(),
        json!({
            "error": "already_a_patient",
            "message": "This person is already a patient.",
        })
    );
}

#[tokio::test]
async fn post_patients_needs_exactly_one_of_person_and_person_id() {
    let desk = desk().await;
    let neither = desk
        .post(
            "/api/patients",
            json!({ "idempotency_key": "none", "home_office_id": DEMO_OFFICE_ID }),
        )
        .await;
    let both = desk
        .post(
            "/api/patients",
            json!({
                "idempotency_key": "both",
                "home_office_id": DEMO_OFFICE_ID,
                "person": okafor("Ada", ADULT_BIRTH),
                "person_id": MISSING,
            }),
        )
        .await;
    for reply in [neither, both] {
        assert_eq!(reply.status, StatusCode::BAD_REQUEST);
        assert_eq!(reply.json()["error"], "malformed_body");
    }
}

#[tokio::test]
async fn post_patients_rejects_a_bad_birth_date_an_empty_key_and_an_unknown_office() {
    let desk = desk().await;
    let date = desk.register("date", okafor("Ada", "12/04/1991")).await;
    assert_eq!(date.status, StatusCode::BAD_REQUEST);
    assert_eq!(date.json()["error"], "invalid_date");
    let key = desk.register("", okafor("Ada", ADULT_BIRTH)).await;
    assert_eq!(key.status, StatusCode::BAD_REQUEST);
    assert_eq!(key.json()["error"], "empty_idempotency_key");
    let office = desk
        .post(
            "/api/patients",
            json!({
                "idempotency_key": "office",
                "home_office_id": MISSING,
                "person": okafor("Ada", ADULT_BIRTH),
            }),
        )
        .await;
    assert_eq!(office.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn post_coverage_adds_a_row_that_the_registration_card_lists_with_its_dates() {
    let desk = desk().await;
    let patient = registered(&desk, "ada", "Ada").await;
    let patient_id = patient["patient_id"].as_str().unwrap();
    let plan = some_plan(&desk).await;
    let path = format!("/api/patients/{patient_id}/coverage");
    let first = desk
        .post(
            &path,
            json!({
                "idempotency_key": "first",
                "insurance_plan_id": plan,
                "subscriber_person_id": patient["person_id"],
                "subscriber_relationship": "self",
                "member_id": "M-100",
                "group_number": "G-7",
                "ordinal": "primary",
                "effective_from": "2026-01-01",
            }),
        )
        .await;
    assert_eq!(first.status, StatusCode::OK);
    let first_id = first.json()["coverage_id"].as_str().unwrap().to_string();
    let second = desk
        .post(
            &path,
            json!({
                "idempotency_key": "second",
                "insurance_plan_id": plan,
                "subscriber_person_id": patient["person_id"],
                "subscriber_relationship": "self",
                "ordinal": "primary",
                "effective_from": "2026-06-01",
            }),
        )
        .await;
    assert_eq!(second.status, StatusCode::OK);
    let card = desk
        .get(&format!("/api/patients/{patient_id}/registration"))
        .await
        .json();
    let rows = card["coverage"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["coverage_id"], json!(first_id));
    assert_eq!(rows[0]["member_id"], "M-100");
    assert_eq!(rows[0]["group_number"], "G-7");
    assert_eq!(rows[0]["subscriber_relationship"], "self");
    assert_eq!(rows[0]["subscriber_name"], "Ada Okafor");
    assert_eq!(rows[0]["ordinal"], "primary");
    assert_eq!(rows[0]["effective_from"], "2026-01-01");
    assert_eq!(rows[0]["effective_to"], "2026-06-01");
    assert_eq!(rows[1]["effective_from"], "2026-06-01");
    assert_eq!(rows[1]["effective_to"], Value::Null);
    assert_eq!(rows[1]["member_id"], Value::Null);
}

#[tokio::test]
async fn post_coverage_with_self_for_another_subscriber_answers_409() {
    let desk = desk().await;
    let patient = registered(&desk, "ada", "Ada").await;
    let spouse = desk
        .post(
            "/api/people",
            json!({ "idempotency_key": "spouse", "first_name": "Sam", "last_name": "Okafor" }),
        )
        .await
        .json();
    let plan = some_plan(&desk).await;
    let reply = desk
        .post(
            &format!(
                "/api/patients/{}/coverage",
                patient["patient_id"].as_str().unwrap()
            ),
            json!({
                "idempotency_key": "cover",
                "insurance_plan_id": plan,
                "subscriber_person_id": spouse["person_id"],
                "subscriber_relationship": "self",
                "ordinal": "primary",
                "effective_from": "2026-01-01",
            }),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(
        reply.json(),
        json!({
            "error": "self_subscriber_must_be_the_patient",
            "message": "Only the patient can be a subscriber of relationship self.",
        })
    );
}

#[tokio::test]
async fn post_coverage_rejects_a_bad_date_an_unknown_relationship_and_an_unknown_plan() {
    let desk = desk().await;
    let patient = registered(&desk, "ada", "Ada").await;
    let path = format!(
        "/api/patients/{}/coverage",
        patient["patient_id"].as_str().unwrap()
    );
    let plan = some_plan(&desk).await;
    let body = |plan: &str, relationship: &str, from: &str| {
        json!({
            "idempotency_key": format!("cover-{relationship}-{from}"),
            "insurance_plan_id": plan,
            "subscriber_person_id": patient["person_id"],
            "subscriber_relationship": relationship,
            "ordinal": "primary",
            "effective_from": from,
        })
    };
    let date = desk.post(&path, body(&plan, "self", "June 1")).await;
    assert_eq!(date.status, StatusCode::BAD_REQUEST);
    assert_eq!(date.json()["error"], "invalid_date");
    let relationship = desk.post(&path, body(&plan, "cousin", "2026-01-01")).await;
    assert_eq!(relationship.status, StatusCode::BAD_REQUEST);
    assert_eq!(relationship.json()["error"], "malformed_body");
    let unknown = desk.post(&path, body(MISSING, "self", "2026-01-01")).await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn get_persons_finds_patients_and_people_who_are_not_patients() {
    let desk = desk().await;
    let patient = registered(&desk, "ada", "Ada").await;
    let guarantor = desk
        .post(
            "/api/people",
            json!({ "idempotency_key": "hal", "first_name": "Hal", "last_name": "Okafor" }),
        )
        .await
        .json();
    let reply = desk.get("/api/persons?q=okafor").await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        reply.json(),
        json!([
            {
                "person_id": patient["person_id"],
                "display_name": "Ada Okafor",
                "birth_date": ADULT_BIRTH,
                "patient_id": patient["patient_id"],
            },
            {
                "person_id": guarantor["person_id"],
                "display_name": "Hal Okafor",
                "birth_date": Value::Null,
                "patient_id": Value::Null,
            },
        ])
    );
}

#[tokio::test]
async fn post_coverage_starting_where_the_open_row_starts_answers_409_coverage_overlaps() {
    let desk = desk().await;
    let patient = registered(&desk, "ada", "Ada").await;
    let plan = some_plan(&desk).await;
    let path = format!(
        "/api/patients/{}/coverage",
        patient["patient_id"].as_str().unwrap()
    );
    let body = |key: &str| {
        json!({
            "idempotency_key": key,
            "insurance_plan_id": plan,
            "subscriber_person_id": patient["person_id"],
            "subscriber_relationship": "self",
            "ordinal": "primary",
            "effective_from": "2026-01-01",
        })
    };
    assert_eq!(desk.post(&path, body("first")).await.status, StatusCode::OK);
    let reply = desk.post(&path, body("second")).await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(
        reply.json(),
        json!({
            "error": "coverage_overlaps",
            "message": "That coverage overlaps another row of the same order.",
        })
    );
}

#[tokio::test]
async fn get_persons_without_a_query_is_invalid() {
    let desk = desk().await;
    let reply = desk.get("/api/persons").await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert_eq!(reply.json()["error"], "invalid_query");
}

#[tokio::test]
async fn get_insurance_plans_lists_the_demo_carriers_with_their_plans() {
    let desk = desk().await;
    let reply = desk.get("/api/insurance-plans").await;
    assert_eq!(reply.status, StatusCode::OK);
    let plans = reply.json();
    let listed: Vec<String> = plans
        .as_array()
        .unwrap()
        .iter()
        .map(|plan| {
            format!(
                "{} {}",
                plan["carrier_name"].as_str().unwrap(),
                plan["name"].as_str().unwrap()
            )
        })
        .collect();
    assert_eq!(
        listed,
        [
            "Aetna HMO",
            "Aetna PPO",
            "Cigna HMO",
            "Cigna PPO",
            "Delta HMO",
            "Delta PPO",
            "Delta PPO 50",
            "Delta PPO 80 Max",
            "Delta PPO composite",
            "DeltaCare USA DHMO",
            "Guardian HMO",
            "Guardian PPO",
            "Illinois Medicaid Dental",
            "MetLife HMO",
            "MetLife PPO",
        ]
    );
    assert!(plans[0]["insurance_plan_id"].is_string());
    assert!(plans[0]["carrier_id"].is_string());
    assert_eq!(plans[0]["is_medicaid"], false);
    assert_eq!(plans[9]["plan_kind"], "dhmo");
    assert_eq!(plans[9]["monthly_capitation_cents"], 1_850);
    assert_eq!(plans[12]["is_medicaid"], true);
}

#[tokio::test]
async fn get_registration_returns_the_card_and_404_for_an_unknown_patient() {
    let desk = desk().await;
    let patient = registered(&desk, "ada", "Ada").await;
    let patient_id = patient["patient_id"].as_str().unwrap();
    let reply = desk
        .get(&format!("/api/patients/{patient_id}/registration"))
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        reply.json(),
        json!({
            "patient_id": patient["patient_id"],
            "person_id": patient["person_id"],
            "display_name": "Ada Okafor",
            "birth_date": ADULT_BIRTH,
            "mobile_phone": "5550142000",
            "email": "Ada.Okafor@Example.com",
            "chart_number": Value::Null,
            "home_office_id": DEMO_OFFICE_ID,
            "preferred_name": Value::Null,
            "sex": Value::Null,
            "language": Value::Null,
            "interpreter_needed": false,
            "provider_of_record": Value::Null,
            "responsible_party": {
                "person_id": patient["person_id"],
                "display_name": "Ada Okafor",
                "mobile_phone": "5550142000",
                "is_self": true,
                "is_guardian": false,
            },
            "coverage": [],
            "recall_plan": {
                "interval_months": Value::Null,
                "kind": "prophy",
                "from": Value::Null,
            },
            "referral": Value::Null,
            "incoming_referrals": [],
            "outreach_stop": Value::Null,
            "communication_preference": Value::Null,
            "marketing_consent": Value::Null,
            "allowed_actions": [],
            "merged_into": Value::Null,
        })
    );
    let missing = desk
        .get(&format!("/api/patients/{MISSING}/registration"))
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn every_registration_route_answers_401_without_a_session_and_403_without_the_permission() {
    let desk = desk().await;
    desk.store
        .call(|db| {
            db.conn()
                .execute(
                    "INSERT INTO user (id, name) VALUES (?1, 'Technical Support')",
                    [TECHNICIAN],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO user_role (id, user_id, role_id, effective_from) \
                     SELECT '01JA' || hex(randomblob(11)), ?1, id, '2020-01-01' \
                     FROM role WHERE template_key = 'it'",
                    [TECHNICIAN],
                )
                .unwrap();
        })
        .await
        .unwrap();
    let technician = sign_in(&desk.app, TECHNICIAN).await;
    let patient = registered(&desk, "ada", "Ada").await;
    let patient_id = patient["patient_id"].as_str().unwrap();
    let requests = |cookie: Option<&str>| {
        vec![
            post_json(
                "/api/patients",
                cookie,
                json!({
                    "idempotency_key": "k",
                    "home_office_id": DEMO_OFFICE_ID,
                    "person": okafor("Zed", "1980-01-01"),
                }),
            ),
            post_json(
                "/api/people",
                cookie,
                json!({ "idempotency_key": "k", "first_name": "Z", "last_name": "Z" }),
            ),
            post_json(
                &format!("/api/patients/{patient_id}/coverage"),
                cookie,
                json!({
                    "idempotency_key": "k",
                    "insurance_plan_id": MISSING,
                    "subscriber_person_id": MISSING,
                    "subscriber_relationship": "other",
                    "ordinal": "primary",
                    "effective_from": "2026-01-01",
                }),
            ),
            post_json(
                &format!("/api/patients/{patient_id}/coverage/{MISSING}/verifications"),
                cookie,
                json!({
                    "idempotency_key": "k",
                    "outcome": "benefits_confirmed",
                    "verified_on": "2026-01-01",
                    "source": "phone",
                }),
            ),
            post_json(
                &format!("/api/patients/{patient_id}/details"),
                cookie,
                json!({ "idempotency_key": "k", "interpreter_needed": false }),
            ),
            post_json(
                &format!("/api/patients/{patient_id}/provider-of-record"),
                cookie,
                json!({ "idempotency_key": "k", "provider_id": null }),
            ),
            post_json(
                &format!("/api/patients/{patient_id}/referral"),
                cookie,
                json!({ "idempotency_key": "k", "referral_source_id": null }),
            ),
            post_json(
                "/api/referral-sources",
                cookie,
                json!({ "idempotency_key": "k", "id": MISSING, "name": "Yelp", "retired": false }),
            ),
            get("/api/referral-sources", cookie),
            get("/api/persons?q=ada", cookie),
            get("/api/insurance-plans", cookie),
            get(
                &format!("/api/providers?office_id={DEMO_OFFICE_ID}"),
                cookie,
            ),
            get(&format!("/api/patients/{patient_id}/registration"), cookie),
        ]
    };
    for request in requests(None) {
        let path = request.uri().to_string();
        let (reply, _) = send(&desk.app, request).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{path}");
    }
    for request in requests(Some(&technician)) {
        let path = request.uri().to_string();
        let (reply, _) = send(&desk.app, request).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{path}");
        assert_eq!(reply.json()["error"], "forbidden", "{path}");
    }
}

async fn demo_providers(desk: &Desk) -> Vec<Value> {
    let reply = desk
        .get(&format!("/api/providers?office_id={DEMO_OFFICE_ID}"))
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    reply.json().as_array().unwrap().clone()
}

fn details_path(patient: &Value) -> String {
    format!(
        "/api/patients/{}/details",
        patient["patient_id"].as_str().unwrap()
    )
}

fn provider_path(patient: &Value) -> String {
    format!(
        "/api/patients/{}/provider-of-record",
        patient["patient_id"].as_str().unwrap()
    )
}

async fn registration_of(desk: &Desk, patient: &Value) -> Value {
    desk.get(&format!(
        "/api/patients/{}/registration",
        patient["patient_id"].as_str().unwrap()
    ))
    .await
    .json()
}

#[tokio::test]
async fn get_providers_lists_the_dentist_first_then_the_hygienists_by_name() {
    let desk = desk().await;
    let providers = demo_providers(&desk).await;
    let roles: Vec<&str> = providers
        .iter()
        .map(|provider| provider["provider_role"].as_str().unwrap())
        .collect();
    assert_eq!(
        roles,
        vec!["dentist", "hygienist", "hygienist", "hygienist"]
    );
    assert_eq!(providers[0]["name"], "Dr. Naomi Abernathy");
    assert!(providers[0]["id"].is_string());
    let hygienists: Vec<&str> = providers[1..]
        .iter()
        .map(|provider| provider["name"].as_str().unwrap())
        .collect();
    let mut sorted = hygienists.clone();
    sorted.sort();
    assert_eq!(hygienists, sorted);
}

#[tokio::test]
async fn get_providers_answers_404_for_an_unknown_office_and_400_without_one() {
    let desk = desk().await;
    let unknown = desk
        .get(&format!("/api/providers?office_id={MISSING}"))
        .await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
    let without = desk.get("/api/providers").await;
    assert_eq!(without.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn post_details_stores_the_four_fields_and_the_registration_card_reads_them_back() {
    let desk = desk().await;
    let patient = registered(&desk, "ada", "Ada").await;
    let reply = desk
        .post(
            &details_path(&patient),
            json!({
                "idempotency_key": "details",
                "preferred_name": "Countess",
                "sex": "other",
                "language": "hmn",
                "interpreter_needed": true,
            }),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.json(), json!({ "person_id": patient["person_id"] }));
    let card = registration_of(&desk, &patient).await;
    assert_eq!(card["preferred_name"], "Countess");
    assert_eq!(card["sex"], "other");
    assert_eq!(card["language"], "hmn");
    assert_eq!(card["interpreter_needed"], true);
}

#[tokio::test]
async fn every_sex_on_the_wire_is_stored_as_that_sex() {
    let desk = desk().await;
    let patient = registered(&desk, "ada", "Ada").await;
    for sex in ["male", "other", "female"] {
        let reply = desk
            .post(
                &details_path(&patient),
                json!({ "idempotency_key": sex, "sex": sex, "interpreter_needed": false }),
            )
            .await;
        assert_eq!(reply.status, StatusCode::OK, "{sex}");
        assert_eq!(registration_of(&desk, &patient).await["sex"], sex);
    }
}

#[tokio::test]
async fn post_details_replaces_every_field_so_a_missing_key_clears_it() {
    let desk = desk().await;
    let patient = registered(&desk, "ada", "Ada").await;
    desk.post(
        &details_path(&patient),
        json!({
            "idempotency_key": "full",
            "preferred_name": "Countess",
            "sex": "female",
            "language": "fr",
            "interpreter_needed": true,
        }),
    )
    .await;
    let reply = desk
        .post(
            &details_path(&patient),
            json!({ "idempotency_key": "empty", "interpreter_needed": false }),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    let card = registration_of(&desk, &patient).await;
    assert_eq!(card["preferred_name"], Value::Null);
    assert_eq!(card["sex"], Value::Null);
    assert_eq!(card["language"], Value::Null);
    assert_eq!(card["interpreter_needed"], false);
}

#[tokio::test]
async fn post_details_with_an_unknown_sex_or_a_missing_interpreter_flag_answers_400() {
    let desk = desk().await;
    let patient = registered(&desk, "ada", "Ada").await;
    for (key, body) in [
        (
            "sex",
            json!({ "idempotency_key": "sex", "sex": "unknown", "interpreter_needed": false }),
        ),
        ("flag", json!({ "idempotency_key": "flag" })),
        (
            "extra",
            json!({ "idempotency_key": "extra", "interpreter_needed": false, "age": 4 }),
        ),
    ] {
        let reply = desk.post(&details_path(&patient), body).await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{key}");
        assert_eq!(reply.json()["error"], "malformed_body", "{key}");
    }
    let empty_key = desk
        .post(
            &details_path(&patient),
            json!({ "idempotency_key": "", "interpreter_needed": false }),
        )
        .await;
    assert_eq!(empty_key.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn post_details_for_an_unknown_patient_answers_404() {
    let desk = desk().await;
    let reply = desk
        .post(
            &format!("/api/patients/{MISSING}/details"),
            json!({ "idempotency_key": "ghost", "interpreter_needed": false }),
        )
        .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn every_person_refusal_returns_its_code_and_staff_sentence() {
    let desk = desk().await;
    let patient = registered(&desk, "ada", "Ada").await;
    let erroneous = desk
        .register(
            "zed",
            json!({ "first_name": "Zed", "last_name": "Pell", "birth_date": "1975-02-02" }),
        )
        .await
        .json();
    let providers = demo_providers(&desk).await;
    let left = providers[1]["id"].as_str().unwrap().to_string();
    let erroneous_id = erroneous["patient_id"].as_str().unwrap().to_string();
    desk.store
        .call(move |db| {
            db.conn()
                .execute(
                    "UPDATE provider SET terminated_on = '2020-01-01' WHERE id = ?1",
                    [&left],
                )
                .unwrap();
            db.conn()
                .execute(
                    "UPDATE patient SET record_state = 'entered_in_error' WHERE id = ?1",
                    [&erroneous_id],
                )
                .unwrap();
        })
        .await
        .unwrap();
    let cases = [
        (
            "language_code_invalid",
            desk.post(
                &details_path(&patient),
                json!({ "idempotency_key": "a", "language": "Spanish", "interpreter_needed": false }),
            )
            .await,
            "Enter the language as a two- or three-letter ISO 639 code.",
        ),
        (
            "interpreter_needs_language",
            desk.post(
                &details_path(&patient),
                json!({ "idempotency_key": "b", "interpreter_needed": true }),
            )
            .await,
            "Name the language before marking an interpreter needed.",
        ),
        (
            "patient_not_active",
            desk.post(
                &details_path(&erroneous),
                json!({ "idempotency_key": "c", "interpreter_needed": false }),
            )
            .await,
            "This patient record was entered in error.",
        ),
        (
            "provider_not_in_practice",
            desk.post(
                &provider_path(&patient),
                json!({ "idempotency_key": "d", "provider_id": MISSING }),
            )
            .await,
            "That provider is not in this practice.",
        ),
        (
            "provider_terminated",
            desk.post(
                &provider_path(&patient),
                json!({ "idempotency_key": "e", "provider_id": providers[1]["id"] }),
            )
            .await,
            "That provider has left the practice.",
        ),
    ];
    for (code, reply, message) in cases {
        assert_eq!(reply.status, StatusCode::CONFLICT, "{code}");
        assert_eq!(reply.json(), json!({ "error": code, "message": message }));
    }
}

#[tokio::test]
async fn post_provider_of_record_sets_and_clears_the_provider_shown_on_the_card() {
    let desk = desk().await;
    let patient = registered(&desk, "ada", "Ada").await;
    let providers = demo_providers(&desk).await;
    let dentist = &providers[0];
    let reply = desk
        .post(
            &provider_path(&patient),
            json!({ "idempotency_key": "set", "provider_id": dentist["id"] }),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.json(), json!({ "patient_id": patient["patient_id"] }));
    assert_eq!(
        registration_of(&desk, &patient).await["provider_of_record"],
        json!({ "id": dentist["id"], "name": "Dr. Naomi Abernathy" })
    );
    let cleared = desk
        .post(
            &provider_path(&patient),
            json!({ "idempotency_key": "clear", "provider_id": null }),
        )
        .await;
    assert_eq!(cleared.status, StatusCode::OK);
    assert_eq!(
        registration_of(&desk, &patient).await["provider_of_record"],
        Value::Null
    );
    let omitted = desk
        .post(
            &provider_path(&patient),
            json!({ "idempotency_key": "omit" }),
        )
        .await;
    assert_eq!(omitted.status, StatusCode::OK);
}

#[tokio::test]
async fn post_provider_of_record_for_an_unknown_patient_answers_404() {
    let desk = desk().await;
    let reply = desk
        .post(
            &format!("/api/patients/{MISSING}/provider-of-record"),
            json!({ "idempotency_key": "ghost" }),
        )
        .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
}

async fn desk_on_november_tenth() -> Desk {
    let clock = Clock::Fixed("2026-11-10T12:00:00-07:00".parse().unwrap());
    let today = clock.now().date_naive();
    let db = Db::create_prakari_in_memory(clock).unwrap();
    demo::seed_demo(&db, today, &demo::EVERY_WEEKDAY).unwrap();
    let store = Store::spawn(db);
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    let cookie = sign_in(&app, DEMO_USER_ID).await;
    Desk { app, store, cookie }
}

fn verification_body(
    key: &str,
    outcome: &str,
    verified_on: &str,
    terminated_on: Option<&str>,
    source: &str,
    reference: Option<&str>,
) -> Value {
    json!({
        "idempotency_key": key,
        "outcome": outcome,
        "verified_on": verified_on,
        "terminated_on": terminated_on,
        "source": source,
        "reference": reference,
    })
}

#[tokio::test]
async fn posting_a_verification_returns_its_id_and_the_registration_read_lists_it_on_its_coverage()
{
    let desk = desk_on_november_tenth().await;
    let patient = registered(&desk, "ada", "Ada").await;
    let patient_id = patient["patient_id"].as_str().unwrap();
    let plan = some_plan(&desk).await;
    let added = desk
        .post(
            &format!("/api/patients/{patient_id}/coverage"),
            json!({
                "idempotency_key": "cover",
                "insurance_plan_id": plan,
                "subscriber_person_id": patient["person_id"],
                "subscriber_relationship": "self",
                "member_id": "M-100",
                "group_number": "G-7",
                "ordinal": "primary",
                "effective_from": "2026-01-01",
            }),
        )
        .await;
    assert_eq!(added.status, StatusCode::OK);
    let coverage_id = added.json()["coverage_id"].as_str().unwrap().to_string();
    let path = format!("/api/patients/{patient_id}/coverage/{coverage_id}/verifications");
    let prior = desk
        .post(
            &path,
            verification_body(
                "prior",
                "benefits_confirmed",
                "2026-05-01",
                None,
                "phone",
                Some("prior-call"),
            ),
        )
        .await;
    assert_eq!(prior.status, StatusCode::OK);
    let prior_id = prior.json()["verification_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(prior.json().as_object().unwrap().len(), 1);
    let current = desk
        .post(
            &path,
            verification_body(
                "current",
                "benefits_not_confirmed",
                "2026-11-10",
                None,
                "portal",
                Some("current-call"),
            ),
        )
        .await;
    assert_eq!(current.status, StatusCode::OK);
    let current_id = current.json()["verification_id"]
        .as_str()
        .unwrap()
        .to_string();
    let card = desk
        .get(&format!("/api/patients/{patient_id}/registration"))
        .await
        .json();
    assert_eq!(
        card["coverage"][0]["verifications"],
        json!([
            {
                "verification_id": current_id,
                "outcome": "benefits_not_confirmed",
                "verified_on": "2026-11-10",
                "terminated_on": null,
                "source": "portal",
                "reference": "current-call",
                "annual_max_remaining_cents": null,
                "deductible_remaining_cents": null,
                "recorded_at": "2026-11-10T19:00:00.000Z",
            },
            {
                "verification_id": prior_id,
                "outcome": "benefits_confirmed",
                "verified_on": "2026-05-01",
                "terminated_on": null,
                "source": "phone",
                "reference": "prior-call",
                "annual_max_remaining_cents": null,
                "deductible_remaining_cents": null,
                "recorded_at": "2026-11-10T19:00:00.000Z",
            },
        ])
    );
}

#[tokio::test]
async fn each_verification_refusal_answers_its_code_and_sentence() {
    let desk = desk_on_november_tenth().await;
    let patient = registered(&desk, "ada", "Ada").await;
    let patient_id = patient["patient_id"].as_str().unwrap();
    let plan = some_plan(&desk).await;
    let added = desk
        .post(
            &format!("/api/patients/{patient_id}/coverage"),
            json!({
                "idempotency_key": "cover",
                "insurance_plan_id": plan,
                "subscriber_person_id": patient["person_id"],
                "subscriber_relationship": "self",
                "ordinal": "primary",
                "effective_from": "2026-06-01",
            }),
        )
        .await;
    assert_eq!(added.status, StatusCode::OK);
    let coverage_id = added.json()["coverage_id"].as_str().unwrap().to_string();
    let path = format!("/api/patients/{patient_id}/coverage/{coverage_id}/verifications");
    let cases = [
        (
            verification_body(
                "future",
                "benefits_confirmed",
                "2026-11-11",
                None,
                "phone",
                None,
            ),
            StatusCode::CONFLICT,
            json!({
                "error": "verification_dated_after_today",
                "message": "A verification cannot be dated after today.",
            }),
        ),
        (
            verification_body(
                "early",
                "benefits_confirmed",
                "2026-03-10",
                None,
                "phone",
                None,
            ),
            StatusCode::CONFLICT,
            json!({
                "error": "coverage_not_in_force",
                "message": "That coverage is not in force. Choose another coverage or check its dates.",
            }),
        ),
        (
            verification_body("no-date", "terminated", "2026-11-10", None, "phone", None),
            StatusCode::CONFLICT,
            json!({
                "error": "termination_date_required",
                "message": "Enter the date the plan ended.",
            }),
        ),
        (
            verification_body(
                "extra-date",
                "benefits_confirmed",
                "2026-11-10",
                Some("2026-09-30"),
                "portal",
                None,
            ),
            StatusCode::CONFLICT,
            json!({
                "error": "termination_date_not_allowed",
                "message": "Only a terminated plan takes an end date.",
            }),
        ),
        (
            verification_body(
                "before-start",
                "terminated",
                "2026-11-10",
                Some("2026-05-31"),
                "phone",
                None,
            ),
            StatusCode::CONFLICT,
            json!({
                "error": "terminated_before_start",
                "message": "The plan cannot end before this coverage began.",
            }),
        ),
    ];
    for (body, status, expected) in cases {
        let reply = desk.post(&path, body).await;
        assert_eq!(reply.status, status);
        assert_eq!(reply.json(), expected);
    }
    let unknown_coverage = desk
        .post(
            &format!("/api/patients/{patient_id}/coverage/{MISSING}/verifications"),
            verification_body(
                "missing-coverage",
                "benefits_confirmed",
                "2026-11-10",
                None,
                "phone",
                None,
            ),
        )
        .await;
    assert_eq!(unknown_coverage.status, StatusCode::NOT_FOUND);
    assert_eq!(
        unknown_coverage.json(),
        json!({ "error": "unknown_coverage" })
    );
    let unknown_patient = desk
        .post(
            &format!("/api/patients/{MISSING}/coverage/{coverage_id}/verifications"),
            verification_body(
                "missing-patient",
                "benefits_confirmed",
                "2026-11-10",
                None,
                "phone",
                None,
            ),
        )
        .await;
    assert_eq!(unknown_patient.status, StatusCode::NOT_FOUND);
    assert_eq!(unknown_patient.json(), json!({ "error": "not_found" }));
    let malformed = desk
        .post(
            &path,
            json!({
                "idempotency_key": "bad-outcome",
                "outcome": "verified",
                "verified_on": "2026-11-10",
                "source": "phone",
            }),
        )
        .await;
    assert_eq!(malformed.status, StatusCode::BAD_REQUEST);
    assert_eq!(malformed.json()["error"], "malformed_body");
    let rows: i64 = desk
        .store
        .call(|db| {
            db.conn()
                .query_row("SELECT COUNT(*) FROM coverage_verification", [], |row| {
                    row.get(0)
                })
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(rows, 0);
    assert_eq!(
        desk.scalar(
            "SELECT effective_to FROM coverage WHERE id = ?1",
            coverage_id
        )
        .await,
        None
    );
}

#[tokio::test]
async fn coverage_order_suggestion_applies_birthday_rule_and_medicaid_last_and_demotes_existing_primary()
 {
    let desk = desk().await;
    let plans = desk.get("/api/insurance-plans").await.json();
    let plan_named = |carrier: &str, name: &str| {
        plans
            .as_array()
            .unwrap()
            .iter()
            .find(|plan| plan["carrier_name"] == carrier && plan["name"] == name)
            .unwrap()["insurance_plan_id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let aetna = plan_named("Aetna", "PPO");
    let delta = plan_named("Delta", "PPO");
    let medicaid = plan_named("Illinois Medicaid", "Dental");

    let mother = desk
        .post(
            "/api/people",
            json!({
                "idempotency_key": "cob-mother",
                "first_name": "Elena",
                "last_name": "Vargas",
                "birth_date": "1985-03-14",
            }),
        )
        .await;
    assert_eq!(mother.status, StatusCode::OK);
    let mother_id = mother.json()["person_id"].as_str().unwrap().to_string();

    let father = desk
        .post(
            "/api/people",
            json!({
                "idempotency_key": "cob-father",
                "first_name": "Marco",
                "last_name": "Vargas",
                "birth_date": "1979-08-02",
            }),
        )
        .await;
    assert_eq!(father.status, StatusCode::OK);
    let father_id = father.json()["person_id"].as_str().unwrap().to_string();

    let child = desk
        .post(
            "/api/patients",
            json!({
                "idempotency_key": "cob-child",
                "home_office_id": DEMO_OFFICE_ID,
                "person": {
                    "first_name": "Mateo",
                    "last_name": "Vargas",
                    "birth_date": "2018-04-12",
                },
                "responsible_person_id": mother_id,
            }),
        )
        .await;
    assert_eq!(child.status, StatusCode::CREATED);
    let child_id = child.json()["patient_id"].as_str().unwrap().to_string();

    let no_primary_refusal = desk
        .post(
            &format!("/api/patients/{child_id}/coverage"),
            json!({
                "idempotency_key": "demote-none",
                "insurance_plan_id": delta,
                "subscriber_person_id": mother_id,
                "subscriber_relationship": "child",
                "ordinal": "primary",
                "effective_from": "2026-01-01",
                "demote_existing_primary": true,
            }),
        )
        .await;
    assert_eq!(no_primary_refusal.status, StatusCode::CONFLICT);
    assert_eq!(
        no_primary_refusal.json(),
        json!({
            "error": "no_primary_to_demote",
            "message": "There is no active primary coverage on that date to move to secondary.",
        })
    );

    let father_cov = desk
        .post(
            &format!("/api/patients/{child_id}/coverage"),
            json!({
                "idempotency_key": "father-first",
                "insurance_plan_id": aetna,
                "subscriber_person_id": father_id,
                "subscriber_relationship": "child",
                "ordinal": "primary",
                "effective_from": "2026-01-01",
            }),
        )
        .await;
    assert_eq!(father_cov.status, StatusCode::OK);

    let birthday = desk
        .get(&format!(
            "/api/patients/{child_id}/coverage-order-suggestion?insurance_plan_id={delta}&subscriber_person_id={mother_id}&subscriber_relationship=child&effective_from=2026-01-01"
        ))
        .await;
    assert_eq!(birthday.status, StatusCode::OK);
    assert_eq!(
        birthday.json(),
        json!({
            "suggested_ordinal": "primary",
            "reason": "birthday_rule",
            "swap_existing_primary_plan_name": "Aetna · PPO",
        })
    );

    let medicaid_reply = desk
        .get(&format!(
            "/api/patients/{child_id}/coverage-order-suggestion?insurance_plan_id={medicaid}&subscriber_person_id={mother_id}&subscriber_relationship=child&effective_from=2026-01-01"
        ))
        .await;
    assert_eq!(medicaid_reply.status, StatusCode::OK);
    assert_eq!(
        medicaid_reply.json(),
        json!({
            "suggested_ordinal": "secondary",
            "reason": "medicaid_last",
            "swap_existing_primary_plan_name": null,
        })
    );

    let bad_demote = desk
        .post(
            &format!("/api/patients/{child_id}/coverage"),
            json!({
                "idempotency_key": "demote-secondary",
                "insurance_plan_id": delta,
                "subscriber_person_id": mother_id,
                "subscriber_relationship": "child",
                "ordinal": "secondary",
                "effective_from": "2026-01-01",
                "demote_existing_primary": true,
            }),
        )
        .await;
    assert_eq!(bad_demote.status, StatusCode::CONFLICT);
    assert_eq!(
        bad_demote.json(),
        json!({
            "error": "cannot_demote_primary",
            "message": "Only a new primary coverage can move the current primary to secondary.",
        })
    );

    let mother_cov = desk
        .post(
            &format!("/api/patients/{child_id}/coverage"),
            json!({
                "idempotency_key": "mother-demote",
                "insurance_plan_id": delta,
                "subscriber_person_id": mother_id,
                "subscriber_relationship": "child",
                "ordinal": "primary",
                "effective_from": "2026-01-01",
                "demote_existing_primary": true,
            }),
        )
        .await;
    assert_eq!(mother_cov.status, StatusCode::OK);

    let registration = desk
        .get(&format!("/api/patients/{child_id}/registration"))
        .await
        .json();
    let summary: Vec<(&str, &str)> = registration["coverage"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["ordinal"].as_str().unwrap(),
                row["carrier_name"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(summary, vec![("primary", "Delta"), ("secondary", "Aetna")]);
}
