use api::app::{AppState, Mode, router};
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use chrono::{FixedOffset, TimeZone};
use prakari::db::{Clock, Db};
use prakari::demo::{self, DEMO_MANAGER_USER_ID, DEMO_OFFICE_ID, DEMO_STOCK_FRONT_DESK_USER_ID};
use serde_json::{Value, json};
use tower::ServiceExt;

const TINY_PNG_BASE64: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
const TINY_JPEG_BASE64: &str = "/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAgGBgcGBQgHBwcJCQgKDBQNDAsLDBkSEw8UHRofHh0aHBwgJC4nICIsIxwcKDcpLDAxNDQ0Hyc5PTgyPC4zNDL/wAALCAABAAEBAREA/8QAFAABAAAAAAAAAAAAAAAAAAAACf/EABQQAQAAAAAAAAAAAAAAAAAAAAD/2gAIAQEAAD8AVN//2Q==";
const HTML_BASE64: &str = "PGh0bWw+PGJvZHk+bm90LWEtY2FyZDwvYm9keT48L2h0bWw+";
const DENTIST_A: &str = "01JD0000000000000000000030";
const DENTIST_B: &str = "01JD0000000000000000000039";
const NEW_PATIENT_TYPE: &str = "01JD0000000000000000000054";
const CROWN_TYPE: &str = "01JD0000000000000000000053";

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

async fn sign_in(app: &Router, user_id: &str) -> String {
    let reply = send(
        app,
        post_json("/api/session", None, json!({ "user_id": user_id })),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    reply.session_pair()
}

async fn demo_app_with_share() -> (Router, Store, tempfile::TempDir) {
    let share = tempfile::tempdir().unwrap();
    let now = FixedOffset::west_opt(6 * 3600)
        .unwrap()
        .with_ymd_and_hms(2026, 11, 4, 10, 0, 0)
        .unwrap();
    let mut db = Db::create_prakari_in_memory(Clock::Fixed(now)).unwrap();
    demo::seed_demo_today(&db, &demo::EVERY_WEEKDAY).unwrap();
    db.set_share_root(share.path().to_path_buf());
    let store = Store::spawn(db);
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    (app, store, share)
}

#[tokio::test]
async fn w1_01_web_intake_request_accept_flow_creates_patient_attaches_cards_and_books_exam() {
    let (app, store, _share) = demo_app_with_share().await;
    let front_desk = sign_in(&app, DEMO_STOCK_FRONT_DESK_USER_ID).await;

    let plan_id: String = store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT id FROM insurance_plan WHERE allowed_fee_schedule_id IS NOT NULL ORDER BY id LIMIT 1",
                    [],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap();

    let bad_card = send(
        &app,
        post_json(
            "/api/online-booking/intake-requests",
            Some(&front_desk),
            json!({
                "idempotency_key": "api-bad-card",
                "office_id": DEMO_OFFICE_ID,
                "first_name": "Elena",
                "last_name": "Morales",
                "birth_date": "1989-07-14",
                "requested_appointment_type_id": NEW_PATIENT_TYPE,
                "card_front_base64": HTML_BASE64,
            }),
        ),
    )
    .await;
    assert_eq!(bad_card.status, StatusCode::CONFLICT);
    assert_eq!(bad_card.json()["error"], "unsupported_card_media_type");

    let submitted = send(
        &app,
        post_json(
            "/api/online-booking/intake-requests",
            Some(&front_desk),
            json!({
                "idempotency_key": "api-submit-w1-01",
                "office_id": DEMO_OFFICE_ID,
                "first_name": "Elena",
                "last_name": "Morales",
                "birth_date": "1989-07-14",
                "mobile_phone": "(312) 555-0194",
                "email": "elena.morales@example.test",
                "chief_concern": "Cold sensitivity on upper left",
                "requested_appointment_type_id": NEW_PATIENT_TYPE,
                "requested_provider_id": DENTIST_A,
                "insurance_plan_id": plan_id,
                "member_id": "DL-445566",
                "group_number": "GRP-991",
                "card_front_base64": TINY_PNG_BASE64,
                "card_back_base64": TINY_JPEG_BASE64,
            }),
        ),
    )
    .await;
    assert_eq!(submitted.status, StatusCode::OK);
    let req_json = submitted.json();
    let request_id = req_json["id"].as_str().unwrap().to_string();
    assert_eq!(req_json["status"], "pending");
    assert_eq!(req_json["has_card_front"], true);
    assert_eq!(req_json["has_card_back"], true);
    assert_eq!(req_json["allowed_actions"], json!(["accept", "decline"]));

    let listed = send(
        &app,
        get(
            &format!("/api/online-booking/intake-requests?office_id={DEMO_OFFICE_ID}"),
            Some(&front_desk),
        ),
    )
    .await;
    assert_eq!(listed.status, StatusCode::OK);
    let rows = listed.json();
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["id"], request_id);

    let openings = send(
        &app,
        get(
            &format!(
                "/api/online-booking/intake-requests/{request_id}/openings?from=2026-11-05&through=2026-11-09"
            ),
            Some(&front_desk),
        ),
    )
    .await;
    assert_eq!(openings.status, StatusCode::OK);
    let slots = openings.json();
    let slot = &slots.as_array().unwrap()[0];
    assert_eq!(slot["provider_id"], DENTIST_A);

    let accepted = send(
        &app,
        post_json(
            &format!("/api/online-booking/intake-requests/{request_id}/accept"),
            Some(&front_desk),
            json!({
                "idempotency_key": "api-accept-w1-01",
                "starts_local": slot["starts_local"],
                "minutes": slot["minutes"],
                "operatory_id": slot["operatory_id"],
            }),
        ),
    )
    .await;
    assert_eq!(accepted.status, StatusCode::OK);
    let acc_json = accepted.json();
    let patient_id = acc_json["patient_id"].as_str().unwrap();
    let appointment_id = acc_json["appointment_id"].as_str().unwrap();
    let coverage_id = acc_json["coverage_id"].as_str().unwrap();
    assert_eq!(acc_json["card_document_ids"].as_array().unwrap().len(), 2);

    let reg = send(
        &app,
        get(
            &format!("/api/patients/{patient_id}/registration"),
            Some(&front_desk),
        ),
    )
    .await;
    assert_eq!(reg.status, StatusCode::OK);
    let reg_json = reg.json();
    assert_eq!(reg_json["display_name"], "Elena Morales");
    assert_eq!(reg_json["birth_date"], "1989-07-14");
    assert_eq!(reg_json["mobile_phone"], "3125550194");
    assert_eq!(reg_json["email"], "elena.morales@example.test");
    assert_eq!(
        reg_json["coverage"][0]["card_documents"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    let front_doc_id = reg_json["coverage"][0]["card_documents"][0]["document_id"]
        .as_str()
        .unwrap();
    let card_reply = send(
        &app,
        get(
            &format!("/api/patients/{patient_id}/coverage/{coverage_id}/cards/{front_doc_id}"),
            Some(&front_desk),
        ),
    )
    .await;
    assert_eq!(card_reply.status, StatusCode::OK);

    let book_day = &slot["starts_local"].as_str().unwrap()[..10];
    let day_book = send(
        &app,
        get(
            &format!("/api/day-book?office_id={DEMO_OFFICE_ID}&date={book_day}"),
            Some(&front_desk),
        ),
    )
    .await;
    assert_eq!(day_book.status, StatusCode::OK);
    let booked = day_book.json()["appointments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["appointment_id"] == appointment_id)
        .cloned()
        .expect("accepted appointment must appear on day book");
    assert_eq!(booked["appointment_type"]["id"], NEW_PATIENT_TYPE);
    assert_eq!(booked["provider_segments"][0]["provider_id"], DENTIST_A);

    let second_accept = send(
        &app,
        post_json(
            &format!("/api/online-booking/intake-requests/{request_id}/accept"),
            Some(&front_desk),
            json!({
                "idempotency_key": "api-accept-w1-01-second",
                "starts_local": slot["starts_local"],
                "minutes": slot["minutes"],
                "operatory_id": slot["operatory_id"],
            }),
        ),
    )
    .await;
    assert_eq!(second_accept.status, StatusCode::CONFLICT);
    assert_eq!(second_accept.json()["error"], "request_already_decided");
}

#[tokio::test]
async fn w20_06_online_booking_rules_openings_refusals_and_direct_booking_with_forms() {
    let (app, store, _share) = demo_app_with_share().await;
    let manager = sign_in(&app, DEMO_MANAGER_USER_ID).await;
    let front_desk = sign_in(&app, DEMO_STOCK_FRONT_DESK_USER_ID).await;

    let (plan_id, capable_chair, other_chair): (String, String, String) = store
        .call(|db| {
            let plan_id: String = db
                .conn()
                .query_row(
                    "SELECT id FROM insurance_plan WHERE allowed_fee_schedule_id IS NOT NULL ORDER BY id LIMIT 1",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            let mut stmt = db
                .conn()
                .prepare("SELECT id FROM operatory WHERE office_id = ?1 AND kind = 'chair' ORDER BY id")
                .unwrap();
            let chairs: Vec<String> = stmt
                .query_map([DEMO_OFFICE_ID], |row| row.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect();
            db.conn()
                .execute(
                    "DELETE FROM appointment_type_operatory WHERE appointment_type_id = ?1",
                    [NEW_PATIENT_TYPE],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO appointment_type_operatory (appointment_type_id, operatory_id) VALUES (?1, ?2)",
                    [NEW_PATIENT_TYPE, &chairs[0]],
                )
                .unwrap();
            let practice_id: String = db
                .conn()
                .query_row("SELECT id FROM practice LIMIT 1", [], |row| row.get(0))
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO provider (id, practice_id, name, provider_role) VALUES (?1, ?2, 'Dr. Oon', 'dentist')",
                    [DENTIST_B, &practice_id],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO provider_office (provider_id, office_id, effective_from) VALUES (?1, ?2, '2020-01-01')",
                    [DENTIST_B, DEMO_OFFICE_ID],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO availability_rule (office_id, provider_id, weekday, start_time, end_time, effective_from) \
                     VALUES (?1, ?2, 5, '11:00', '15:00', '2020-01-01')",
                    [DEMO_OFFICE_ID, DENTIST_A],
                )
                .unwrap();
            (plan_id, chairs[0].clone(), chairs[1].clone())
        })
        .await
        .unwrap();

    let oon_reply = send(
        &app,
        post_json(
            "/api/provider-plan-networks",
            Some(&manager),
            json!({
                "idempotency_key": "api-w20-oon",
                "provider_id": DENTIST_B,
                "insurance_plan_id": plan_id,
                "in_network": false,
            }),
        ),
    )
    .await;
    assert_eq!(oon_reply.status, StatusCode::OK);

    let bad_window = send(
        &app,
        post_json(
            "/api/online-booking/rules",
            Some(&manager),
            json!({
                "idempotency_key": "api-bad-window",
                "office_id": DEMO_OFFICE_ID,
                "appointment_type_id": NEW_PATIENT_TYPE,
                "enabled": true,
                "earliest_time": "15:00",
                "latest_time": "09:00",
                "require_in_network": true,
                "require_pre_arrival_forms": true,
            }),
        ),
    )
    .await;
    assert_eq!(bad_window.status, StatusCode::CONFLICT);
    assert_eq!(bad_window.json()["error"], "invalid_time_window");

    let saved_rule = send(
        &app,
        post_json(
            "/api/online-booking/rules",
            Some(&manager),
            json!({
                "idempotency_key": "api-rule-np",
                "office_id": DEMO_OFFICE_ID,
                "appointment_type_id": NEW_PATIENT_TYPE,
                "enabled": true,
                "earliest_time": "09:00",
                "latest_time": "15:00",
                "require_in_network": true,
                "require_pre_arrival_forms": true,
            }),
        ),
    )
    .await;
    assert_eq!(saved_rule.status, StatusCode::OK);
    assert_eq!(saved_rule.json()["appointment_type_id"], NEW_PATIENT_TYPE);

    let denied_rules = send(
        &app,
        get(
            &format!("/api/online-booking/rules?office_id={DEMO_OFFICE_ID}"),
            Some(&front_desk),
        ),
    )
    .await;
    assert_eq!(denied_rules.status, StatusCode::FORBIDDEN);

    let openings = send(
        &app,
        get(
            &format!(
                "/api/online-booking/openings?office_id={DEMO_OFFICE_ID}&from=2026-11-06&through=2026-11-06&insurance_plan_id={plan_id}"
            ),
            Some(&front_desk),
        ),
    )
    .await;
    assert_eq!(openings.status, StatusCode::OK);
    let open_json = openings.json();
    assert_eq!(open_json["released_types"].as_array().unwrap().len(), 1);
    let slots = open_json["slots"].as_array().unwrap();
    assert!(!slots.is_empty());
    for slot in slots {
        assert_eq!(slot["appointment_type_id"], NEW_PATIENT_TYPE);
        assert_eq!(slot["operatory_id"], capable_chair);
        assert_ne!(slot["provider_id"], DENTIST_B);
        assert_eq!(slot["in_network"], true);
        let hhmm = &slot["starts_local"].as_str().unwrap()[11..16];
        assert!(hhmm >= "11:00");
        assert!(hhmm <= "14:00");
    }
    assert!(
        slots
            .iter()
            .any(|slot| &slot["starts_local"].as_str().unwrap()[11..16] == "11:00")
    );
    let chosen = &slots[0];

    let all_forms = json!([
        { "form_type": "hipaa_acknowledgment", "signer_name": "Priya Nair" },
        { "form_type": "financial_policy", "signer_name": "Priya Nair" },
        { "form_type": "treatment_consent", "signer_name": "Priya Nair" }
    ]);

    let unreleased = send(
        &app,
        post_json(
            "/api/online-booking/appointments",
            Some(&front_desk),
            json!({
                "idempotency_key": "api-w20-unreleased",
                "office_id": DEMO_OFFICE_ID,
                "appointment_type_id": CROWN_TYPE,
                "starts_local": chosen["starts_local"],
                "minutes": 60,
                "provider_id": chosen["provider_id"],
                "operatory_id": capable_chair,
                "first_name": "Priya",
                "last_name": "Nair",
                "birth_date": "1992-08-19",
                "completed_forms": all_forms,
            }),
        ),
    )
    .await;
    assert_eq!(unreleased.status, StatusCode::CONFLICT);
    assert_eq!(unreleased.json()["error"], "appointment_type_not_released");

    let too_early = send(
        &app,
        post_json(
            "/api/online-booking/appointments",
            Some(&front_desk),
            json!({
                "idempotency_key": "api-w20-early",
                "office_id": DEMO_OFFICE_ID,
                "appointment_type_id": NEW_PATIENT_TYPE,
                "starts_local": "2026-11-06T08:00:00",
                "minutes": 60,
                "provider_id": chosen["provider_id"],
                "operatory_id": capable_chair,
                "first_name": "Priya",
                "last_name": "Nair",
                "birth_date": "1992-08-19",
                "completed_forms": all_forms,
            }),
        ),
    )
    .await;
    assert_eq!(too_early.status, StatusCode::CONFLICT);
    assert_eq!(too_early.json()["error"], "time_not_released");

    let outside_provider_hours = send(
        &app,
        post_json(
            "/api/online-booking/appointments",
            Some(&front_desk),
            json!({
                "idempotency_key": "api-w20-provider-unavail",
                "office_id": DEMO_OFFICE_ID,
                "appointment_type_id": NEW_PATIENT_TYPE,
                "starts_local": "2026-11-06T09:00:00",
                "minutes": 60,
                "provider_id": DENTIST_A,
                "operatory_id": capable_chair,
                "first_name": "Priya",
                "last_name": "Nair",
                "birth_date": "1992-08-19",
                "completed_forms": all_forms,
            }),
        ),
    )
    .await;
    assert_eq!(outside_provider_hours.status, StatusCode::CONFLICT);
    assert_eq!(
        outside_provider_hours.json()["error"],
        "provider_unavailable"
    );

    let wrong_chair = send(
        &app,
        post_json(
            "/api/online-booking/appointments",
            Some(&front_desk),
            json!({
                "idempotency_key": "api-w20-chair",
                "office_id": DEMO_OFFICE_ID,
                "appointment_type_id": NEW_PATIENT_TYPE,
                "starts_local": chosen["starts_local"],
                "minutes": 60,
                "provider_id": chosen["provider_id"],
                "operatory_id": other_chair,
                "first_name": "Priya",
                "last_name": "Nair",
                "birth_date": "1992-08-19",
                "completed_forms": all_forms,
            }),
        ),
    )
    .await;
    assert_eq!(wrong_chair.status, StatusCode::CONFLICT);
    assert_eq!(wrong_chair.json()["error"], "operatory_not_capable");

    let oon_booking = send(
        &app,
        post_json(
            "/api/online-booking/appointments",
            Some(&front_desk),
            json!({
                "idempotency_key": "api-w20-oon-book",
                "office_id": DEMO_OFFICE_ID,
                "appointment_type_id": NEW_PATIENT_TYPE,
                "starts_local": chosen["starts_local"],
                "minutes": 60,
                "provider_id": DENTIST_B,
                "operatory_id": capable_chair,
                "first_name": "Priya",
                "last_name": "Nair",
                "birth_date": "1992-08-19",
                "insurance_plan_id": plan_id,
                "completed_forms": all_forms,
            }),
        ),
    )
    .await;
    assert_eq!(oon_booking.status, StatusCode::CONFLICT);
    assert_eq!(oon_booking.json()["error"], "provider_out_of_network");

    let missing_forms = send(
        &app,
        post_json(
            "/api/online-booking/appointments",
            Some(&front_desk),
            json!({
                "idempotency_key": "api-w20-no-forms",
                "office_id": DEMO_OFFICE_ID,
                "appointment_type_id": NEW_PATIENT_TYPE,
                "starts_local": chosen["starts_local"],
                "minutes": 60,
                "provider_id": chosen["provider_id"],
                "operatory_id": capable_chair,
                "first_name": "Priya",
                "last_name": "Nair",
                "birth_date": "1992-08-19",
                "insurance_plan_id": plan_id,
                "completed_forms": [],
            }),
        ),
    )
    .await;
    assert_eq!(missing_forms.status, StatusCode::CONFLICT);
    assert_eq!(missing_forms.json()["error"], "required_forms_incomplete");

    let unknown_nested = send(
        &app,
        post_json(
            "/api/online-booking/appointments",
            Some(&front_desk),
            json!({
                "idempotency_key": "api-w20-stray",
                "office_id": DEMO_OFFICE_ID,
                "appointment_type_id": NEW_PATIENT_TYPE,
                "starts_local": chosen["starts_local"],
                "minutes": 60,
                "provider_id": chosen["provider_id"],
                "operatory_id": capable_chair,
                "first_name": "Priya",
                "last_name": "Nair",
                "birth_date": "1992-08-19",
                "completed_forms": [{
                    "form_type": "hipaa_acknowledgment",
                    "signer_name": "Priya Nair",
                    "extra_stray": true
                }],
            }),
        ),
    )
    .await;
    assert_eq!(unknown_nested.status, StatusCode::BAD_REQUEST);

    let created = send(
        &app,
        post_json(
            "/api/online-booking/appointments",
            Some(&front_desk),
            json!({
                "idempotency_key": "api-w20-ok",
                "office_id": DEMO_OFFICE_ID,
                "appointment_type_id": NEW_PATIENT_TYPE,
                "starts_local": chosen["starts_local"],
                "minutes": 60,
                "provider_id": chosen["provider_id"],
                "operatory_id": capable_chair,
                "first_name": "Priya",
                "last_name": "Nair",
                "birth_date": "1992-08-19",
                "mobile_phone": "3125550199",
                "email": "priya.nair@example.test",
                "insurance_plan_id": plan_id,
                "completed_forms": all_forms,
            }),
        ),
    )
    .await;
    assert_eq!(created.status, StatusCode::OK);
    let created_json = created.json();
    assert_eq!(created_json["missing_forms_count"], 0);
    assert_eq!(
        created_json["form_signature_ids"].as_array().unwrap().len(),
        3
    );
    let appointment_id = created_json["appointment_id"].as_str().unwrap();

    let day_book = send(
        &app,
        get(
            &format!("/api/day-book?office_id={DEMO_OFFICE_ID}&date=2026-11-06"),
            Some(&front_desk),
        ),
    )
    .await;
    assert_eq!(day_book.status, StatusCode::OK);
    let visit = day_book.json()["appointments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["appointment_id"] == appointment_id)
        .cloned()
        .expect("online booked appointment must appear on practice schedule immediately");
    assert_eq!(visit["patient_name"], "Priya Nair");
    assert_eq!(visit["missing_forms_count"], 0);

    let other_chair_for_conflict = other_chair.clone();
    store
        .call(move |db| {
            db.conn()
                .execute(
                    "INSERT INTO appointment_type_operatory (appointment_type_id, operatory_id) VALUES (?1, ?2)",
                    [NEW_PATIENT_TYPE, &other_chair_for_conflict],
                )
                .unwrap();
        })
        .await
        .unwrap();

    let provider_conflict = send(
        &app,
        post_json(
            "/api/online-booking/appointments",
            Some(&front_desk),
            json!({
                "idempotency_key": "api-w20-provider-conflict",
                "office_id": DEMO_OFFICE_ID,
                "appointment_type_id": NEW_PATIENT_TYPE,
                "starts_local": chosen["starts_local"],
                "minutes": 60,
                "provider_id": DENTIST_A,
                "operatory_id": other_chair,
                "first_name": "Second",
                "last_name": "Patient",
                "birth_date": "1991-03-04",
                "insurance_plan_id": plan_id,
                "completed_forms": all_forms,
            }),
        ),
    )
    .await;
    assert_eq!(provider_conflict.status, StatusCode::CONFLICT);
    let conflict_json = provider_conflict.json();
    assert_eq!(conflict_json["error"], "resource_already_reserved");
    assert_eq!(conflict_json["role"], "dentist");
    assert_eq!(conflict_json["override_allowed"], false);
}
