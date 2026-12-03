use api::app::{AppState, Mode, router};
use api::startup;
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use chrono::NaiveDate;
use prakari::clinical::AnatomicalTargetInput;
use prakari::commands::CommandRequest;
use prakari::demo::{DEMO_OFFICE_ID, DEMO_PRACTICE_ID, DEMO_USER_ID};
use prakari::lab_cases;
use prakari::plans::{self, PlanTarget, PlanVersion, PlannedItem};
use prakari::predeterminations::{self, NewPredetermination};
use serde_json::{Value, json};
use tower::ServiceExt;

const TECHNICIAN: &str = "01JD0000000000000000009997";
const HYGIENE_TYPE: &str = "01JD0000000000000000000051";
const CROWN_TYPE: &str = "01JD0000000000000000000053";
const EMERGENCY_TYPE: &str = "01JD0000000000000000000055";
const OTHER_PERSON: &str = "01JD00000000000000000000A2";
const OTHER_PATIENT: &str = "01JD00000000000000000000A3";
const OTHER_CHART: &str = "01JD00000000000000000000A4";
const OTHER_TYPE: &str = "01JD00000000000000000000A5";
const MISSING_CHAIR: &str = "01JD00000000000000000000F1";
const HIDDEN_TYPE: &str = "01JD0000000000000000000059";
const DENTIST: &str = "01JD0000000000000000000030";
const HYGIENIST: &str = "01JD0000000000000000000031";
const HYGIENIST_LUIS: &str = "01JD0000000000000000000032";
const HYGIENIST_MEI: &str = "01JD0000000000000000000033";
const CHAIR: &str = "01JD0000000000000000000041";
const CHAIR_THREE: &str = "01JD0000000000000000000043";
const CHAIR_FOUR: &str = "01JD0000000000000000000044";
const OPEN_DAY: &str = "2027-01-04";
const NEXT_OPEN_DAY: &str = "2027-01-05";
const VISIT_MINUTES: i64 = 60;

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

fn sign_in_request(user_id: &str) -> Request<Body> {
    post_json("/api/session", None, json!({ "user_id": user_id }))
}

fn demo_app() -> (Router, Store) {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    (app, store)
}

async fn sign_in(app: &Router, user_id: &str) -> String {
    let reply = send(app, sign_in_request(user_id)).await;
    assert_eq!(reply.status, StatusCode::OK);
    reply.session_pair()
}

async fn prepare_booking_catalog(store: &Store) {
    store
        .call(|db| {
            db.conn()
                .execute(
                    "UPDATE provider SET provider_role = 'dentist' WHERE id = ?1",
                    [DENTIST],
                )
                .unwrap();
            db.conn()
                .execute(
                    "UPDATE provider SET provider_role = 'hygienist' WHERE id = ?1",
                    [HYGIENIST],
                )
                .unwrap();
            db.conn()
                .execute(
                    "UPDATE appointment_type \
                     SET provider_role = 'hygienist', default_minutes = 60, exam_minutes = 15 \
                     WHERE id = ?1",
                    [HYGIENE_TYPE],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO appointment_type \
                     (id, practice_id, name, color, is_hidden, provider_role, default_minutes) \
                     VALUES (?1, ?2, 'Retired recall', '#111111', 1, 'hygienist', 30)",
                    [HIDDEN_TYPE, DEMO_PRACTICE_ID],
                )
                .unwrap();
        })
        .await
        .unwrap();
}

async fn prepared_booking() -> (Router, Store, String, String) {
    let (app, store) = demo_app();
    prepare_booking_catalog(&store).await;
    let patient_id = store
        .call(|db| {
            db.conn()
                .query_row("SELECT id FROM patient ORDER BY id LIMIT 1", [], |row| {
                    row.get::<_, String>(0)
                })
                .unwrap()
        })
        .await
        .unwrap();
    let cookie = sign_in(&app, DEMO_USER_ID).await;
    (app, store, cookie, patient_id)
}

fn types_path(office_id: &str) -> String {
    format!("/api/appointment-types?office_id={office_id}")
}

fn providers_path(patient_id: &str) -> String {
    format!(
        "/api/booking-providers?office_id={DEMO_OFFICE_ID}&date={OPEN_DAY}\
         &appointment_type_id={HYGIENE_TYPE}&patient_id={patient_id}"
    )
}

fn openings_path(patient_id: &str) -> String {
    format!(
        "/api/booking-openings?office_id={DEMO_OFFICE_ID}&appointment_type_id={HYGIENE_TYPE}\
         &patient_id={patient_id}&minutes={VISIT_MINUTES}&from={OPEN_DAY}&through={OPEN_DAY}\
         &provider=first_available&exam_dentist=none"
    )
}

fn book_body(patient_id: &str, key: &str, minutes: i64, starts_local: &str) -> Value {
    json!({
        "idempotency_key": key,
        "patient_id": patient_id,
        "office_id": DEMO_OFFICE_ID,
        "appointment_type_id": HYGIENE_TYPE,
        "starts_local": starts_local,
        "minutes": minutes,
        "operatory_id": CHAIR,
        "provider_id": HYGIENIST,
        "exam_dentist_id": null,
    })
}

fn openings_query(patient_id: &str, minutes: i64, provider: &str, exam_dentist: &str) -> String {
    format!(
        "/api/booking-openings?office_id={DEMO_OFFICE_ID}&appointment_type_id={HYGIENE_TYPE}\
         &patient_id={patient_id}&minutes={minutes}&from={OPEN_DAY}&through={OPEN_DAY}\
         &provider={provider}&exam_dentist={exam_dentist}"
    )
}

fn post(path: &str, cookie: &str) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri(path)
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap()
}

fn assert_refusal(reply: &Reply, code: &str, message: &str) {
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.json());
    let body = reply.json();
    assert_eq!(body["error"], code);
    assert_eq!(body["message"], message);
}

async fn post_book(app: &Router, cookie: &str, body: Value) -> Reply {
    send(app, post_json("/api/appointments", Some(cookie), body)).await
}

async fn appointment_count(store: &Store) -> i64 {
    store
        .call(|db| {
            db.conn()
                .query_row("SELECT COUNT(*) FROM appointment", [], |row| row.get(0))
                .unwrap()
        })
        .await
        .unwrap()
}

async fn technician(store: &Store) {
    store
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
                 SELECT '01JA' || hex(randomblob(11)), ?1, id, '2020-01-01' FROM role WHERE template_key = 'it'",
                    [TECHNICIAN],
                )
                .unwrap();
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn booking_routes_without_schedule_permission_are_forbidden() {
    let (app, store) = demo_app();
    technician(&store).await;
    let cookie = sign_in(&app, TECHNICIAN).await;
    let patient_id: String = store
        .call(|db| {
            db.conn()
                .query_row("SELECT id FROM patient ORDER BY id LIMIT 1", [], |row| {
                    row.get(0)
                })
                .unwrap()
        })
        .await
        .unwrap();
    let gets = [
        types_path(DEMO_OFFICE_ID),
        providers_path(&patient_id),
        openings_path(&patient_id),
    ];
    for path in gets {
        let reply = send(&app, get(&path, Some(&cookie))).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{path}");
        assert_eq!(reply.json()["error"], "forbidden");
    }
    let reply = send(
        &app,
        post_json(
            "/api/appointments",
            Some(&cookie),
            book_body(
                &patient_id,
                "book-denied",
                VISIT_MINUTES,
                "2027-01-04T08:00:00",
            ),
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.json()["error"], "forbidden");
}

#[tokio::test]
async fn appointment_types_list_booking_fields_and_omit_hidden_types() {
    let (app, _store, cookie, _patient) = prepared_booking().await;
    let reply = send(&app, get(&types_path(DEMO_OFFICE_ID), Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::OK);
    let types = reply.json();
    let listed = types.as_array().unwrap();
    assert!(listed.iter().all(|kind| kind["id"] != HIDDEN_TYPE));
    assert!(listed.iter().all(|kind| kind["name"] != "Retired recall"));
    let hygiene = listed
        .iter()
        .find(|kind| kind["id"] == HYGIENE_TYPE)
        .unwrap();
    assert_eq!(hygiene["name"], "Hygiene / recall");
    assert_eq!(hygiene["color"], "#e6f4f1");
    assert_eq!(hygiene["provider_role"], "hygienist");
    assert_eq!(hygiene["default_minutes"], VISIT_MINUTES);
    assert_eq!(hygiene["exam_minutes"], 15);
}

#[tokio::test]
async fn appointment_types_list_says_which_types_are_emergencies() {
    let (app, _store, cookie, _patient) = prepared_booking().await;
    let reply = send(&app, get(&types_path(DEMO_OFFICE_ID), Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::OK);
    let types = reply.json();
    let flags: Vec<(String, bool)> = types
        .as_array()
        .unwrap()
        .iter()
        .map(|kind| {
            (
                kind["name"].as_str().unwrap().to_string(),
                kind["is_emergency"].as_bool().unwrap(),
            )
        })
        .collect();
    let emergencies: Vec<&str> = flags
        .iter()
        .filter(|(_, flagged)| *flagged)
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(emergencies, vec!["Emergency"]);
    assert!(flags.len() > 1);
    let emergency = types
        .as_array()
        .unwrap()
        .iter()
        .find(|kind| kind["name"] == "Emergency")
        .unwrap();
    assert_eq!(emergency["default_minutes"], 30);
    assert!(emergency["provider_role"].is_null());
}

#[tokio::test]
async fn booking_providers_lists_the_qualifying_role_and_audits_the_patient() {
    let (app, store, cookie, patient_id) = prepared_booking().await;
    let reply = send(&app, get(&providers_path(&patient_id), Some(&cookie))).await;
    assert_eq!(reply.status, StatusCode::OK);
    let listed = reply.json();
    let provider_ids: Vec<&str> = listed["providers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|provider| provider["id"].as_str().unwrap())
        .collect();
    assert_eq!(provider_ids, vec![HYGIENIST, HYGIENIST_LUIS, HYGIENIST_MEI]);
    assert_eq!(listed["dentists"].as_array().unwrap().len(), 1);
    assert_eq!(listed["dentists"][0]["id"], DENTIST);
    let patient_id = patient_id.clone();
    let audit: (String, String, String, Option<String>, String) = store
        .call(move |db| {
            db.conn()
                .query_row(
                    "SELECT action, target_table, target_id, patient_id, outcome \
                     FROM audit_event \
                     WHERE user_id = ?1 AND action = 'booking_providers' \
                     ORDER BY position DESC LIMIT 1",
                    [DEMO_USER_ID],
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
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(
        audit,
        (
            "booking_providers".to_string(),
            "patient".to_string(),
            patient_id.clone(),
            Some(patient_id),
            "success".to_string(),
        )
    );
}

#[tokio::test]
async fn a_chart_opens_and_a_booking_commits_while_a_file_backed_report_holds_its_snapshot() {
    use prakari::db::{Clock, Db};
    use std::time::Duration;
    use tokio::sync::oneshot;

    let path = super::common::unique_temp_dir("report-while-booking").file("office.sqlite");
    let clock = Clock::Fixed("2026-11-03T12:00:00-07:00".parse().unwrap());
    let db = Db::create_prakari_file(&path, clock).unwrap();
    prakari::demo::seed_demo(&db, clock.now().date_naive(), &prakari::demo::EVERY_WEEKDAY).unwrap();
    drop(db);
    let store = startup::database_store(&path, clock, prakari::migrations::STEPS, None).unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    prepare_booking_catalog(&store).await;
    let cookie = sign_in(&app, DEMO_USER_ID).await;
    let (patient, chart): (String, String) = store
        .call(|db| {
            db.conn().query_row(
            "SELECT patient_id, id FROM chart WHERE role = 'office' ORDER BY patient_id LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        ).unwrap()
        })
        .await
        .unwrap();
    let count = |db: &Db| {
        db.conn()
            .query_row("SELECT COUNT(*) FROM appointment", [], |row| {
                row.get::<_, i64>(0)
            })
    };
    let (opened, snapshot) = oneshot::channel();
    let (release, held) = std::sync::mpsc::channel();
    let reports = store.clone();
    let report = tokio::spawn(async move {
        reports
            .report(move |db| {
                let before = count(db)?;
                opened.send(before).unwrap();
                held.recv().unwrap();
                count(db)
            })
            .await
            .unwrap()
            .unwrap()
    });
    let limit = Duration::from_secs(10);
    let before = tokio::time::timeout(limit, snapshot)
        .await
        .unwrap()
        .unwrap();
    tokio::time::timeout(limit, async {
        let summary = send(
            &app,
            get(&format!("/api/charts/{chart}/summary"), Some(&cookie)),
        )
        .await;
        assert_eq!(summary.status, StatusCode::OK, "{}", summary.json());
        let booking = book_body(
            &patient,
            "book-during-report",
            VISIT_MINUTES,
            "2027-01-04T08:00:00",
        );
        let booked = post_book(&app, &cookie, booking).await;
        assert_eq!(booked.status, StatusCode::OK, "{}", booked.json());
    })
    .await
    .expect("chart and booking must finish before the open report is released");
    release.send(()).unwrap();
    assert_eq!(
        tokio::time::timeout(limit, report).await.unwrap().unwrap(),
        before
    );
    assert_eq!(store.report(count).await.unwrap().unwrap(), before + 1);
}

#[tokio::test]
async fn booking_an_opening_and_replaying_the_key_returns_the_stored_appointment() {
    let (app, store, cookie, patient_id) = prepared_booking().await;
    let before = appointment_count(&store).await;
    let openings = send(&app, get(&openings_path(&patient_id), Some(&cookie))).await;
    assert_eq!(openings.status, StatusCode::OK);
    let openings = openings.json();
    assert_eq!(openings["truncated"], json!(true));
    let slot = &openings["slots"][0];
    assert_eq!(slot["starts_local"], "2027-01-04T08:00:00");
    assert_eq!(slot["provider_id"], HYGIENIST);
    assert_eq!(slot["operatory_id"], CHAIR_FOUR);
    assert!(slot["exam_dentist_id"].is_null());
    assert_eq!(slot["in_matching_zone"], json!(true));
    let starts_local = slot["starts_local"].as_str().unwrap().to_string();
    let mut body = book_body(
        &patient_id,
        "book-open-monday",
        VISIT_MINUTES,
        &starts_local,
    );
    body["operatory_id"] = json!(CHAIR_FOUR);
    let booked = send(
        &app,
        post_json("/api/appointments", Some(&cookie), body.clone()),
    )
    .await;
    assert_eq!(booked.status, StatusCode::OK, "{}", booked.json());
    let booked = booked.json();
    assert!(!booked["appointment_id"].as_str().unwrap().is_empty());
    assert_eq!(booked["event_id"].as_str().unwrap().len(), 26);
    assert_eq!(booked["warnings"], json!([]));
    let replay = send(&app, post_json("/api/appointments", Some(&cookie), body)).await;
    assert_eq!(replay.status, StatusCode::OK);
    assert_eq!(replay.json(), booked);
    assert_eq!(appointment_count(&store).await, before + 1);
}

#[tokio::test]
async fn booking_with_an_empty_idempotency_key_is_rejected() {
    let (app, store, cookie, patient_id) = prepared_booking().await;
    let before = appointment_count(&store).await;
    let reply = send(
        &app,
        post_json(
            "/api/appointments",
            Some(&cookie),
            book_body(&patient_id, "", VISIT_MINUTES, "2027-01-04T08:00:00"),
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert_eq!(reply.json()["error"], "empty_idempotency_key");
    assert_eq!(appointment_count(&store).await, before);
}

#[tokio::test]
async fn reusing_a_booking_key_with_a_different_body_is_rejected() {
    let (app, store, cookie, patient_id) = prepared_booking().await;
    let first = book_body(
        &patient_id,
        "book-once",
        VISIT_MINUTES,
        "2027-01-04T08:00:00",
    );
    let booked = send(&app, post_json("/api/appointments", Some(&cookie), first)).await;
    assert_eq!(booked.status, StatusCode::OK, "{}", booked.json());
    let before = appointment_count(&store).await;
    let changed = book_body(&patient_id, "book-once", 30, "2027-01-04T08:00:00");
    let reply = send(&app, post_json("/api/appointments", Some(&cookie), changed)).await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "idempotency_key_reused");
    assert!(reply.json().get("message").is_none());
    assert_eq!(appointment_count(&store).await, before);
}

const EXAM_DOES_NOT_FIT: &str = "The dentist exam does not fit in this visit.";

#[tokio::test]
async fn a_hygiene_visit_shorter_than_its_exam_says_the_exam_does_not_fit() {
    let (app, store, cookie, patient_id) = prepared_booking().await;
    let before = appointment_count(&store).await;
    let openings = send(
        &app,
        get(
            &openings_query(&patient_id, 10, HYGIENIST, DENTIST),
            Some(&cookie),
        ),
    )
    .await;
    assert_refusal(&openings, "exam_does_not_fit", EXAM_DOES_NOT_FIT);
    let mut body = book_body(&patient_id, "exam-too-long", 10, "2027-01-04T08:00:00");
    body["exam_dentist_id"] = json!(DENTIST);
    let booked = post_book(&app, &cookie, body).await;
    assert_refusal(&booked, "exam_does_not_fit", EXAM_DOES_NOT_FIT);
    assert_eq!(appointment_count(&store).await, before);
}

#[tokio::test]
async fn a_provider_without_the_visit_role_does_not_qualify() {
    let (app, store, cookie, patient_id) = prepared_booking().await;
    let before = appointment_count(&store).await;
    let mut body = book_body(
        &patient_id,
        "dentist-for-hygiene",
        VISIT_MINUTES,
        "2027-01-04T08:00:00",
    );
    body["provider_id"] = json!(DENTIST);
    let reply = post_book(&app, &cookie, body).await;
    assert_refusal(
        &reply,
        "provider_does_not_qualify",
        "That provider does not have the role this visit needs.",
    );
    assert_eq!(appointment_count(&store).await, before);
}

#[tokio::test]
async fn a_visit_length_of_zero_minutes_is_too_short() {
    let (app, store, cookie, patient_id) = prepared_booking().await;
    let before = appointment_count(&store).await;
    let message = "The visit length has to be longer than zero minutes.";
    let openings = send(
        &app,
        get(
            &openings_query(&patient_id, 0, "first_available", "none"),
            Some(&cookie),
        ),
    )
    .await;
    assert_refusal(&openings, "visit_too_short", message);
    let reply = post_book(
        &app,
        &cookie,
        book_body(&patient_id, "zero-minutes", 0, "2027-01-04T08:00:00"),
    )
    .await;
    assert_refusal(&reply, "visit_too_short", message);
    assert_eq!(appointment_count(&store).await, before);
}

#[tokio::test]
async fn a_visit_before_the_office_opens_is_outside_availability() {
    let (app, store, cookie, patient_id) = prepared_booking().await;
    let before = appointment_count(&store).await;
    let reply = post_book(
        &app,
        &cookie,
        book_body(
            &patient_id,
            "before-open",
            VISIT_MINUTES,
            "2027-01-04T06:00:00",
        ),
    )
    .await;
    assert_refusal(
        &reply,
        "outside_availability",
        "That time is outside availability.",
    );
    assert_eq!(appointment_count(&store).await, before);
}

#[tokio::test]
async fn a_dentist_exam_on_a_visit_type_without_one_is_refused() {
    let (app, store, cookie, patient_id) = prepared_booking().await;
    let before = appointment_count(&store).await;
    let mut body = book_body(&patient_id, "crown-exam", 75, "2027-01-04T08:00:00");
    body["appointment_type_id"] = json!(CROWN_TYPE);
    body["provider_id"] = json!(DENTIST);
    body["exam_dentist_id"] = json!(DENTIST);
    let reply = post_book(&app, &cookie, body).await;
    assert_refusal(
        &reply,
        "exam_not_offered",
        "This visit type does not include a dentist exam.",
    );
    assert_eq!(appointment_count(&store).await, before);
}

#[tokio::test]
async fn an_operatory_that_is_not_at_the_office_is_refused() {
    let (app, store, cookie, patient_id) = prepared_booking().await;
    let before = appointment_count(&store).await;
    let mut body = book_body(
        &patient_id,
        "missing-chair",
        VISIT_MINUTES,
        "2027-01-04T08:00:00",
    );
    body["operatory_id"] = json!(MISSING_CHAIR);
    let reply = post_book(&app, &cookie, body).await;
    assert_refusal(
        &reply,
        "operatory_not_at_office",
        "That operatory is not at this office.",
    );
    assert_eq!(appointment_count(&store).await, before);
}

#[tokio::test]
async fn booking_a_resource_that_is_already_reserved_is_refused() {
    let (app, store, cookie, patient_id) = prepared_booking().await;
    let before = appointment_count(&store).await;
    let first = post_book(
        &app,
        &cookie,
        book_body(
            &patient_id,
            "held-once",
            VISIT_MINUTES,
            "2027-01-04T08:00:00",
        ),
    )
    .await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.json());
    let second = post_book(
        &app,
        &cookie,
        book_body(
            &patient_id,
            "held-twice",
            VISIT_MINUTES,
            "2027-01-04T08:00:00",
        ),
    )
    .await;
    assert_refusal(
        &second,
        "resource_already_reserved",
        "This patient already has a visit at that time.",
    );
    assert_eq!(appointment_count(&store).await, before + 1);
}

async fn other_practice() -> Store {
    let store = startup::every_day_demo_store().unwrap();
    store
        .call(|db| {
            db.conn()
                .execute(
                    "INSERT INTO person (id, first_name, last_name) VALUES (?1, 'Other', 'Patient')",
                    [OTHER_PERSON],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO patient (id, person_id, practice_id, home_office_id) \
                     VALUES (?1, ?2, ?3, ?4)",
                    [OTHER_PATIENT, OTHER_PERSON, DEMO_PRACTICE_ID, DEMO_OFFICE_ID],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO chart (id, patient_id, role, document_folder) \
                     VALUES (?1, ?2, 'office', 'other')",
                    [OTHER_CHART, OTHER_PATIENT],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO appointment_type (id, practice_id, name, color) \
                     VALUES (?1, ?2, 'Elsewhere', '#222222')",
                    [OTHER_TYPE, DEMO_PRACTICE_ID],
                )
                .unwrap();
        })
        .await
        .unwrap();
    store
}

#[tokio::test]
async fn an_unknown_foreign_patient_cannot_be_booked_here() {
    let (app, store, cookie, _patient_id) = prepared_booking().await;
    let _other_store = other_practice().await;
    let before = appointment_count(&store).await;
    let reply = post_book(
        &app,
        &cookie,
        book_body(
            OTHER_PATIENT,
            "other-patient",
            VISIT_MINUTES,
            "2027-01-04T08:00:00",
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(reply.json(), json!({ "error": "not_found" }));
    assert_eq!(appointment_count(&store).await, before);
}

#[tokio::test]
async fn an_unknown_foreign_appointment_type_cannot_be_booked() {
    let (app, store, cookie, patient_id) = prepared_booking().await;
    let _other_store = other_practice().await;
    let before = appointment_count(&store).await;
    let mut body = book_body(
        &patient_id,
        "other-type",
        VISIT_MINUTES,
        "2027-01-04T08:00:00",
    );
    body["appointment_type_id"] = json!(OTHER_TYPE);
    let reply = post_book(&app, &cookie, body).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(reply.json(), json!({ "error": "not_found" }));
    assert_eq!(appointment_count(&store).await, before);
}

#[tokio::test]
async fn arriving_a_visit_booked_on_another_day_is_refused() {
    let (app, store, cookie, patient_id) = prepared_booking().await;
    let booked = post_book(
        &app,
        &cookie,
        book_body(
            &patient_id,
            "future-visit",
            VISIT_MINUTES,
            "2027-01-04T08:00:00",
        ),
    )
    .await;
    assert_eq!(booked.status, StatusCode::OK, "{}", booked.json());
    let appointment_id = booked.json()["appointment_id"]
        .as_str()
        .unwrap()
        .to_string();
    let arrived = send(
        &app,
        post(
            &format!("/api/appointments/{appointment_id}/arrive"),
            &cookie,
        ),
    )
    .await;
    assert_refusal(
        &arrived,
        "appointment_not_today",
        "That visit is not today.",
    );
    let status: String = store
        .call(move |db| {
            db.conn()
                .query_row(
                    "SELECT status FROM appointment WHERE id = ?1",
                    [appointment_id],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(status, "scheduled");
}

#[tokio::test]
async fn undoing_a_cancel_names_the_replacement_that_is_still_booked() {
    let (app, store, cookie, patient_id) = prepared_booking().await;
    let original = post_book(
        &app,
        &cookie,
        book_body(
            &patient_id,
            "replaced-visit",
            VISIT_MINUTES,
            "2027-01-04T08:00:00",
        ),
    )
    .await;
    assert_eq!(original.status, StatusCode::OK, "{}", original.json());
    let original_id = original.json()["appointment_id"]
        .as_str()
        .unwrap()
        .to_string();
    let replacement = post_book(
        &app,
        &cookie,
        book_body(
            &patient_id,
            "replacement-visit",
            VISIT_MINUTES,
            "2027-01-04T09:00:00",
        ),
    )
    .await;
    assert_eq!(replacement.status, StatusCode::OK, "{}", replacement.json());
    let replacement_id = replacement.json()["appointment_id"]
        .as_str()
        .unwrap()
        .to_string();
    let cancelled = send(
        &app,
        post(&format!("/api/appointments/{original_id}/cancel"), &cookie),
    )
    .await;
    assert_eq!(cancelled.status, StatusCode::OK, "{}", cancelled.json());
    let cancelled_event = cancelled.json()["event_id"].as_str().unwrap().to_string();
    let original_id_for_link = original_id.clone();
    let replacement_id_for_link = replacement_id.clone();
    store
        .call(move |db| {
            db.conn()
                .execute(
                    "UPDATE appointment SET replaces_appointment_id = ?1 WHERE id = ?2",
                    [original_id_for_link, replacement_id_for_link],
                )
                .unwrap();
        })
        .await
        .unwrap();
    let refused = send(
        &app,
        post_json(
            &format!("/api/appointments/{original_id}/undo"),
            Some(&cookie),
            json!({ "event_id": cancelled_event }),
        ),
    )
    .await;
    assert_eq!(refused.status, StatusCode::CONFLICT, "{}", refused.json());
    let body = refused.json();
    assert_eq!(body["error"], "replacement_still_booked");
    assert_eq!(body["message"], "The replacement visit is still booked.");
    assert_eq!(body["date"], "2027-01-04");
    assert_eq!(body["starts_local"], "2027-01-04T09:00:00");
    assert_eq!(body["ends_local"], "2027-01-04T10:00:00");
    let message = body["message"].as_str().unwrap();
    assert!(!message.contains("2027-01-04"));
    assert!(!message.contains(&replacement_id));
    let status: String = store
        .call(move |db| {
            db.conn()
                .query_row(
                    "SELECT status FROM appointment WHERE id = ?1",
                    [original_id],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(status, "cancelled");
}

fn reschedule_body(key: &str, starts_local: &str) -> Value {
    json!({
        "idempotency_key": key,
        "starts_local": starts_local,
        "minutes": VISIT_MINUTES,
        "operatory_id": CHAIR,
        "provider_id": HYGIENIST,
        "exam_dentist_id": null,
    })
}

#[tokio::test]
async fn rescheduling_moves_the_visit_and_returns_the_rescheduled_event() {
    let (app, store, cookie, patient_id) = prepared_booking().await;
    let booked = send(
        &app,
        post_json(
            "/api/appointments",
            Some(&cookie),
            book_body(
                &patient_id,
                "book-then-move",
                VISIT_MINUTES,
                "2027-01-04T08:00:00",
            ),
        ),
    )
    .await;
    assert_eq!(booked.status, StatusCode::OK, "{}", booked.json());
    let appointment_id = booked.json()["appointment_id"]
        .as_str()
        .unwrap()
        .to_string();
    let reply = send(
        &app,
        post_json(
            &format!("/api/appointments/{appointment_id}/reschedule"),
            Some(&cookie),
            reschedule_body("move-open-monday", "2027-01-04T10:00:00"),
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
    let body = reply.json();
    assert_eq!(body["appointment_id"], appointment_id);
    assert_eq!(body["event_id"].as_str().unwrap().len(), 26);
    assert_ne!(body["event_id"], booked.json()["event_id"]);
    assert!(!body["warnings"].as_array().unwrap().is_empty());
    let stored = store
        .call({
            let appointment_id = appointment_id.clone();
            move |db| {
                let starts: String = db
                    .conn()
                    .query_row(
                        "SELECT starts_local FROM appointment WHERE id = ?1",
                        [appointment_id.clone()],
                        |row| row.get(0),
                    )
                    .unwrap();
                let event: String = db
                    .conn()
                    .query_row(
                        "SELECT type FROM appointment_event WHERE appointment_id = ?1 ORDER BY position DESC LIMIT 1",
                        [appointment_id],
                        |row| row.get(0),
                    )
                    .unwrap();
                (starts, event)
            }
        })
        .await
        .unwrap();
    assert_eq!(stored.0, "2027-01-04T10:00:00");
    assert_eq!(stored.1, "rescheduled");
}

#[tokio::test]
async fn rescheduling_a_cancelled_visit_is_refused() {
    let (app, _store, cookie, patient_id) = prepared_booking().await;
    let booked = send(
        &app,
        post_json(
            "/api/appointments",
            Some(&cookie),
            book_body(
                &patient_id,
                "book-then-cancel",
                VISIT_MINUTES,
                "2027-01-04T08:00:00",
            ),
        ),
    )
    .await;
    assert_eq!(booked.status, StatusCode::OK, "{}", booked.json());
    let appointment_id = booked.json()["appointment_id"]
        .as_str()
        .unwrap()
        .to_string();
    let cancelled = send(
        &app,
        post_json(
            &format!("/api/appointments/{appointment_id}/cancel"),
            Some(&cookie),
            json!({}),
        ),
    )
    .await;
    assert_eq!(cancelled.status, StatusCode::OK, "{}", cancelled.json());
    let reply = send(
        &app,
        post_json(
            &format!("/api/appointments/{appointment_id}/reschedule"),
            Some(&cookie),
            reschedule_body("move-cancelled", "2027-01-04T10:00:00"),
        ),
    )
    .await;
    assert_refusal(
        &reply,
        "appointment_not_scheduled",
        "That visit is not on the schedule.",
    );
}

#[tokio::test]
async fn rescheduling_without_schedule_book_is_forbidden() {
    let (app, store) = demo_app();
    technician(&store).await;
    let cookie = sign_in(&app, TECHNICIAN).await;
    let appointment_id: String = store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT id FROM appointment ORDER BY id LIMIT 1",
                    [],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap();
    let reply = send(
        &app,
        post_json(
            &format!("/api/appointments/{appointment_id}/reschedule"),
            Some(&cookie),
            reschedule_body("move-denied", "2027-01-04T10:00:00"),
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.json(), json!({ "error": "forbidden" }));
}

fn move_check_path(appointment_id: &str, starts_local: &str) -> String {
    format!(
        "/api/appointments/{appointment_id}/move-check?starts_local={starts_local}\
         &minutes={VISIT_MINUTES}&operatory_id={CHAIR}&provider_id={HYGIENIST}"
    )
}

async fn booked_at(app: &Router, cookie: &str, patient_id: &str, key: &str, at: &str) -> String {
    let booked = post_book(app, cookie, book_body(patient_id, key, VISIT_MINUTES, at)).await;
    assert_eq!(booked.status, StatusCode::OK, "{}", booked.json());
    booked.json()["appointment_id"]
        .as_str()
        .unwrap()
        .to_string()
}

#[tokio::test]
async fn move_check_reports_a_free_slot_even_when_it_overlaps_the_visit_itself() {
    let (app, store, cookie, patient_id) = prepared_booking().await;
    let appointment_id = booked_at(
        &app,
        &cookie,
        &patient_id,
        "check-own",
        "2027-01-04T10:00:00",
    )
    .await;
    let before = appointment_count(&store).await;
    let reply = send(
        &app,
        get(
            &move_check_path(&appointment_id, "2027-01-04T10:30:00"),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
    assert_eq!(reply.json(), json!({ "free": true }));
    assert_eq!(appointment_count(&store).await, before);
}

#[tokio::test]
async fn move_check_refuses_a_slot_another_visit_holds_with_the_booking_refusal() {
    let (app, _store, cookie, patient_id) = prepared_booking().await;
    booked_at(
        &app,
        &cookie,
        &patient_id,
        "check-holder",
        "2027-01-04T08:00:00",
    )
    .await;
    let mover = booked_at(
        &app,
        &cookie,
        &patient_id,
        "check-mover",
        "2027-01-04T10:00:00",
    )
    .await;
    let reply = send(
        &app,
        get(
            &move_check_path(&mover, "2027-01-04T08:30:00"),
            Some(&cookie),
        ),
    )
    .await;
    assert_refusal(
        &reply,
        "resource_already_reserved",
        "This patient already has a visit at that time.",
    );
}

async fn first_visit(app: &Router, cookie: &str, patient_id: &str) -> String {
    let booked = send(
        app,
        post_json(
            "/api/appointments",
            Some(cookie),
            book_body(
                patient_id,
                "own-visit",
                VISIT_MINUTES,
                "2027-01-04T08:00:00",
            ),
        ),
    )
    .await;
    assert_eq!(booked.status, StatusCode::OK, "{}", booked.json());
    booked.json()["appointment_id"]
        .as_str()
        .unwrap()
        .to_string()
}

fn slot_starts(reply: &Reply) -> Vec<String> {
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
    reply.json()["slots"]
        .as_array()
        .unwrap()
        .iter()
        .map(|slot| slot["starts_local"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn booking_openings_skip_the_patients_own_visit_but_not_another_patients() {
    let (app, store, cookie, patient_id) = prepared_booking().await;
    let other_patient: String = store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT id FROM patient ORDER BY id LIMIT 1 OFFSET 1",
                    [],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap();
    first_visit(&app, &cookie, &patient_id).await;
    let own = send(&app, get(&openings_path(&patient_id), Some(&cookie))).await;
    let starts = slot_starts(&own);
    assert_eq!(
        starts.first().map(String::as_str),
        Some("2027-01-04T09:00:00")
    );
    let other = send(&app, get(&openings_path(&other_patient), Some(&cookie))).await;
    let others = slot_starts(&other);
    assert!(
        others
            .iter()
            .any(|start| start.as_str() < "2027-01-04T09:00:00")
    );
}

#[tokio::test]
async fn reschedule_openings_with_the_appointment_id_may_overlap_the_moved_visit() {
    let (app, _store, cookie, patient_id) = prepared_booking().await;
    let appointment_id = first_visit(&app, &cookie, &patient_id).await;
    let path = format!(
        "{}&appointment_id={appointment_id}",
        openings_path(&patient_id)
    );
    let moved = send(&app, get(&path, Some(&cookie))).await;
    let starts = slot_starts(&moved);
    assert!(
        starts
            .iter()
            .any(|start| start.as_str() < "2027-01-04T09:00:00")
    );
}

#[tokio::test]
async fn move_check_without_schedule_book_is_forbidden() {
    let (app, store) = demo_app();
    technician(&store).await;
    let cookie = sign_in(&app, TECHNICIAN).await;
    let appointment_id: String = store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT id FROM appointment ORDER BY id LIMIT 1",
                    [],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap();
    let reply = send(
        &app,
        get(
            &move_check_path(&appointment_id, "2027-01-04T10:00:00"),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.json(), json!({ "error": "forbidden" }));
}

async fn double_booking_case(role: &'static str) -> (Router, Store, String, Value) {
    let (app, store, cookie, patient_id) = prepared_booking().await;
    let blocked_patient = patient_id.clone();
    store.call(move |db| {
        db.conn().execute("UPDATE appointment_type SET provider_role = 'dentist' WHERE id = ?1", [CROWN_TYPE]).unwrap();
        db.conn().execute("UPDATE provider SET name = 'Current dentist' WHERE id = ?1", [DENTIST]).unwrap();
        db.conn().execute("UPDATE provider SET name = 'Current hygienist' WHERE id = ?1", [HYGIENIST]).unwrap();
        db.conn().execute("UPDATE operatory SET name = 'Current chair' WHERE id = ?1", [CHAIR]).unwrap();
        let (chair, provider, patient) = match role {
            "operatory" => (Some(CHAIR), None, None),
            "patient" => (None, None, Some(blocked_patient.as_str())),
            "hygienist" => (None, Some(HYGIENIST), None),
            _ => (None, Some(DENTIST), None),
        };
        db.conn().execute(
            "INSERT INTO resource_reservation (office_id, role, operatory_id, provider_id, patient_id, starts_at, ends_at, created_command_id) VALUES (?1, ?2, ?3, ?4, ?5, '2027-01-04T14:00:00.000Z', '2027-01-04T15:00:00.000Z', '01JD0000000000000000000011')",
            [Some(DEMO_OFFICE_ID), Some(role), chair, provider, patient],
        ).unwrap();
    }).await.unwrap();
    let mut body = book_body(&patient_id, "conflict", 60, "2027-01-04T08:00:00");
    body["appointment_type_id"] = json!(CROWN_TYPE);
    body["provider_id"] = json!(DENTIST);
    if role == "hygienist" {
        body["appointment_type_id"] = json!(HYGIENE_TYPE);
        body["provider_id"] = json!(HYGIENIST);
    }
    (app, store, cookie, body)
}

fn expected_resource_conflict(role: &str) -> Value {
    let message = match role {
        "dentist" => "Current dentist is already committed.",
        "hygienist" => "Current hygienist is already committed.",
        "operatory" => "Current chair is already booked.",
        "patient" => "This patient already has a visit at that time.",
        _ => unreachable!(),
    };
    json!({"error": "resource_already_reserved", "message": message, "role": role,
        "override_allowed": role == "dentist" || role == "hygienist", "conflicts": [{"role": role, "appointment_id": null}]})
}

#[tokio::test]
async fn provider_conflict_names_the_dentist_and_allows_override() {
    let (app, _store, cookie, body) = double_booking_case("dentist").await;
    let reply = post_book(&app, &cookie, body).await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json(), expected_resource_conflict("dentist"));
}

#[tokio::test]
async fn chair_conflict_names_the_operatory_and_disallows_override() {
    let (app, _store, cookie, mut body) = double_booking_case("operatory").await;
    body["double_booking_override"] = json!("Chair override refused");
    let reply = post_book(&app, &cookie, body).await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json(), expected_resource_conflict("operatory"));
}

#[tokio::test]
async fn patient_conflict_uses_the_patient_message_and_disallows_override() {
    let (app, _store, cookie, mut body) = double_booking_case("patient").await;
    body["double_booking_override"] = json!("Patient override refused");
    let reply = post_book(&app, &cookie, body).await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json(), expected_resource_conflict("patient"));
}

async fn assert_override_event(store: &Store, reply: &Reply, event_type: &'static str) {
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
    let event_id = reply.json()["event_id"].as_str().unwrap().to_string();
    let appointment_id = reply.json()["appointment_id"].as_str().unwrap().to_string();
    let stored = store.call(move |db| {
        let event = db.conn().query_row("SELECT type, reason FROM appointment_event WHERE id = ?1", [event_id], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))).unwrap();
        let flag: i64 = db.conn().query_row("SELECT double_booked FROM resource_reservation WHERE appointment_id = ?1 AND role = 'dentist' AND released_at IS NULL", [appointment_id], |row| row.get(0)).unwrap();
        (event, flag)
    }).await.unwrap();
    assert_eq!(
        stored,
        ((event_type.to_string(), "Cover both visits".to_string()), 1)
    );
}

#[tokio::test]
async fn fresh_key_retry_with_override_books_and_stores_the_reason_and_provider_flag() {
    let (app, store, cookie, mut body) = double_booking_case("dentist").await;
    let refused = post_book(&app, &cookie, body.clone()).await;
    assert_eq!(refused.json(), expected_resource_conflict("dentist"));
    body["idempotency_key"] = json!("override-retry");
    body["double_booking_override"] = json!("Cover both visits");
    let reply = post_book(&app, &cookie, body).await;
    assert_override_event(&store, &reply, "booked").await;
}

#[tokio::test]
async fn empty_and_whitespace_provider_overrides_require_a_reason() {
    for reason in ["", " \t\n "] {
        let (app, _store, cookie, mut body) = double_booking_case("dentist").await;
        body["double_booking_override"] = json!(reason);
        let reply = post_book(&app, &cookie, body).await;
        assert_eq!(reply.status, StatusCode::CONFLICT);
        assert_eq!(
            reply.json(),
            json!({"error": "override_reason_required", "message": "A reason is required to override a double booking."})
        );
    }
}

#[tokio::test]
async fn booking_idempotency_hash_includes_the_override() {
    let (app, _store, cookie, mut body) = double_booking_case("dentist").await;
    body["starts_local"] = json!("2027-01-04T10:00:00");
    body["double_booking_override"] = Value::Null;
    let booked = post_book(&app, &cookie, body.clone()).await;
    assert_eq!(booked.status, StatusCode::OK, "{}", booked.json());
    body["double_booking_override"] = json!("Cover both visits");
    let reply = post_book(&app, &cookie, body).await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json(), json!({"error": "idempotency_key_reused"}));
}

#[tokio::test]
async fn move_check_returns_the_booking_conflict_for_provider_and_chair() {
    for role in ["dentist", "operatory"] {
        let (app, _store, cookie, mut body) = double_booking_case(role).await;
        let conflict = post_book(&app, &cookie, body.clone()).await;
        body["starts_local"] = json!("2027-01-04T10:00:00");
        body["idempotency_key"] = json!("mover");
        let booked = post_book(&app, &cookie, body).await;
        assert_eq!(booked.status, StatusCode::OK, "{}", booked.json());
        let id = booked.json()["appointment_id"]
            .as_str()
            .unwrap()
            .to_string();
        let reply = send(&app, get(&format!("/api/appointments/{id}/move-check?starts_local=2027-01-04T08:00:00&minutes=60&operatory_id={CHAIR}&provider_id={DENTIST}"), Some(&cookie))).await;
        assert_eq!(reply.status, StatusCode::CONFLICT);
        assert_eq!(reply.json(), expected_resource_conflict(role));
        assert_eq!(reply.json(), conflict.json());
    }
}

#[tokio::test]
async fn rescheduling_with_override_stores_the_rescheduled_reason() {
    let (app, store, cookie, mut body) = double_booking_case("dentist").await;
    body["starts_local"] = json!("2027-01-04T10:00:00");
    let booked = post_book(&app, &cookie, body).await;
    assert_eq!(booked.status, StatusCode::OK, "{}", booked.json());
    let id = booked.json()["appointment_id"]
        .as_str()
        .unwrap()
        .to_string();
    let mut body = reschedule_body("move-override", "2027-01-04T08:00:00");
    body["provider_id"] = json!(DENTIST);
    body["double_booking_override"] = json!("Cover both visits");
    let reply = send(
        &app,
        post_json(
            &format!("/api/appointments/{id}/reschedule"),
            Some(&cookie),
            body,
        ),
    )
    .await;
    assert_override_event(&store, &reply, "rescheduled").await;
}

#[tokio::test]
async fn reschedule_idempotency_hash_includes_the_override() {
    let (app, _store, cookie, mut body) = double_booking_case("dentist").await;
    body["starts_local"] = json!("2027-01-04T10:00:00");
    let booked = post_book(&app, &cookie, body).await;
    assert_eq!(booked.status, StatusCode::OK, "{}", booked.json());
    let id = booked.json()["appointment_id"]
        .as_str()
        .unwrap()
        .to_string();
    let path = format!("/api/appointments/{id}/reschedule");
    let mut body = reschedule_body("move-hash", "2027-01-04T11:00:00");
    body["provider_id"] = json!(DENTIST);
    let moved = send(&app, post_json(&path, Some(&cookie), body.clone())).await;
    assert_eq!(moved.status, StatusCode::OK, "{}", moved.json());
    body["double_booking_override"] = json!("Cover both visits");
    let reply = send(&app, post_json(&path, Some(&cookie), body)).await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json(), json!({"error": "idempotency_key_reused"}));
}

#[tokio::test]
async fn hygienist_conflict_names_the_provider_and_allows_override() {
    let (app, _store, cookie, body) = double_booking_case("hygienist").await;
    let reply = post_book(&app, &cookie, body).await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json(), expected_resource_conflict("hygienist"));
}

#[tokio::test]
async fn absent_and_null_overrides_replay_the_same_booking_and_reschedule() {
    let (app, _store, cookie, mut body) = double_booking_case("dentist").await;
    body["starts_local"] = json!("2027-01-04T10:00:00");
    let booked = post_book(&app, &cookie, body.clone()).await;
    assert_eq!(booked.status, StatusCode::OK, "{}", booked.json());
    body["double_booking_override"] = Value::Null;
    let replay = post_book(&app, &cookie, body).await;
    assert_eq!(replay.status, StatusCode::OK);
    assert_eq!(replay.json(), booked.json());
    let id = booked.json()["appointment_id"]
        .as_str()
        .unwrap()
        .to_string();
    let path = format!("/api/appointments/{id}/reschedule");
    let mut body = reschedule_body("null-move", "2027-01-04T11:00:00");
    body["provider_id"] = json!(DENTIST);
    let moved = send(&app, post_json(&path, Some(&cookie), body.clone())).await;
    assert_eq!(moved.status, StatusCode::OK, "{}", moved.json());
    body["double_booking_override"] = Value::Null;
    let replay = send(&app, post_json(&path, Some(&cookie), body)).await;
    assert_eq!(replay.status, StatusCode::OK);
    assert_eq!(replay.json(), moved.json());
}

const FALL_BACK_NIGHT: &str = "2027-11-07";

async fn emergency_type(store: &Store) -> String {
    store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT id FROM appointment_type WHERE is_emergency = 1",
                    [],
                    |row| row.get::<_, String>(0),
                )
                .unwrap()
        })
        .await
        .unwrap()
}

#[tokio::test]
async fn a_two_hour_visit_booked_across_the_hour_the_clocks_repeat_is_accepted_with_its_computed_end()
 {
    for (key, starts_local, start_day) in [
        ("after-midnight", "2027-11-07T00:30:00", FALL_BACK_NIGHT),
        ("evening-before", "2027-11-06T23:30:00", "2027-11-06"),
    ] {
        let (app, store, cookie, patient_id) = prepared_booking().await;
        let mut body = book_body(&patient_id, key, 120, starts_local);
        body["appointment_type_id"] = json!(emergency_type(&store).await);
        body["provider_id"] = json!(DENTIST);
        let reply = post_book(&app, &cookie, body).await;
        assert_eq!(reply.status, StatusCode::OK, "{key} {}", reply.json());
        let book = send(
            &app,
            get(
                &format!("/api/day-book?office_id={DEMO_OFFICE_ID}&date={start_day}"),
                Some(&cookie),
            ),
        )
        .await
        .json();
        assert_eq!(
            book["appointments"][0]["ends_local"],
            format!("{FALL_BACK_NIGHT}T01:30:00"),
            "{key}"
        );
    }
}

#[tokio::test]
async fn a_visit_typed_to_start_in_the_hour_the_clocks_repeat_is_refused_as_an_invalid_date() {
    let (app, store, cookie, patient_id) = prepared_booking().await;
    let mut body = book_body(&patient_id, "ambiguous", 30, "2027-11-07T01:30:00");
    body["appointment_type_id"] = json!(emergency_type(&store).await);
    body["provider_id"] = json!(DENTIST);
    let reply = post_book(&app, &cookie, body).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.json());
    assert_eq!(reply.json()["error"], "invalid_date");
}

const CLINICIAN: &str = "01JD0000000000000000000012";
const PORCELAIN_CODE_ID: &str = "01JD0000000000000000000C14";
const RESIN_CODE_ID: &str = "01JD0000000000000000000C03";
const HARBOR_CARRIER: &str = "01JD0000000000000000000C21";
const HARBOR_PLAN: &str = "01JD0000000000000000000C22";
const HARBOR_COVERAGE: &str = "01JD0000000000000000000C23";
const SCHEDULE_READER: &str = "01JD0000000000000000000B10";
const SCHEDULE_ROLE: &str = "01JD0000000000000000000B11";
const PORCELAIN_FEE: i64 = 12_345;
const RESIN_FEE: i64 = 34_565;
const PORCELAIN_PATIENT: i64 = 2_469;
const RESIN_PATIENT: i64 = 6_913;
const UNKNOWN_PLAN_ITEM: &str = "01JD0000000000000000000999";
const LATER_UNKNOWN_PLAN_ITEM: &str = "01JD0000000000000000000888";
const OPEN_START: &str = "2027-01-04T08:00:00";
const NEXT_START: &str = "2027-01-04T09:00:00";

struct PricedVisit {
    app: Router,
    store: Store,
    cookie: String,
    appointment_id: String,
    resin_id: String,
    porcelain_id: String,
}

fn tooth(number: &str) -> AnatomicalTargetInput<'_> {
    AnatomicalTargetInput {
        numbering_system: Some("universal"),
        tooth: Some(number),
        surfaces: None,
        region_kind: None,
        region: None,
    }
}

fn insert_priced_code(
    db: &prakari::db::Db,
    id: &str,
    code: &str,
    description: &str,
    cents: i64,
    schedule: &str,
) {
    db.conn()
        .execute(
            "INSERT INTO procedurecode (id, practice_id, code) VALUES (?1, ?2, ?3)",
            [id, DEMO_PRACTICE_ID, code],
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO procedurecode_revision \
             (procedure_code_id, edition, effective_from, description) \
             VALUES (?1, 2026, '2026-01-01', ?2)",
            [id, description],
        )
        .unwrap();
    db.conn()
        .execute(
            &format!(
                "INSERT INTO fee (fee_schedule_id, procedure_code_id, effective_from, amount_cents) \
                 VALUES (?1, ?2, '2020-01-01', {cents})"
            ),
            [schedule, id],
        )
        .unwrap();
}

async fn plan_item_pair(store: &Store, patient_id: &str) -> (String, String) {
    let patient_id = patient_id.to_string();
    store
        .call(move |db| {
            let chart_id: String = db
                .conn()
                .query_row(
                    "SELECT id FROM chart WHERE patient_id = ?1 AND role = 'office'",
                    [&patient_id],
                    |row| row.get(0),
                )
                .unwrap();
            let person_id: String = db
                .conn()
                .query_row(
                    "SELECT person_id FROM patient WHERE id = ?1",
                    [&patient_id],
                    |row| row.get(0),
                )
                .unwrap();
            let schedule: String = db
                .conn()
                .query_row(
                    "SELECT default_fee_schedule_id FROM practice WHERE id = ?1",
                    [DEMO_PRACTICE_ID],
                    |row| row.get(0),
                )
                .unwrap();
            insert_priced_code(db, PORCELAIN_CODE_ID, "T8114", "Porcelain crown", PORCELAIN_FEE, &schedule);
            insert_priced_code(db, RESIN_CODE_ID, "T7203", "Resin filling", RESIN_FEE, &schedule);
            db.conn()
                .execute(
                    "UPDATE coverage SET effective_to = date(effective_from, '+1 day') \
                     WHERE chart_id = ?1 AND ordinal = 'primary' AND effective_to IS NULL",
                    [&chart_id],
                )
                .unwrap();
            let starts: String = db
                .conn()
                .query_row(
                    "SELECT COALESCE(MAX(effective_to), '2020-01-01') FROM coverage \
                     WHERE chart_id = ?1 AND ordinal = 'primary'",
                    [&chart_id],
                    |row| row.get(0),
                )
                .unwrap();
            assert!(starts.as_str() <= OPEN_DAY, "{starts}");
            db.conn()
                .execute(
                    "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Harbor Dental Items')",
                    [HARBOR_CARRIER, DEMO_PRACTICE_ID],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO insurance_plan \
                     (id, practice_id, carrier_id, name, deductible_kind, deductible_cents, \
                      coinsurance_kind, coinsurance_percent, annual_max_kind) \
                     VALUES (?1, ?2, ?3, 'Harbor PPO', 'amount', 0, 'percent', 80, 'unlimited')",
                    [HARBOR_PLAN, DEMO_PRACTICE_ID, HARBOR_CARRIER],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO coverage \
                     (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, \
                      ordinal, effective_from) \
                     VALUES (?1, ?2, ?3, ?4, 'self', 'primary', ?5)",
                    [HARBOR_COVERAGE, &chart_id, HARBOR_PLAN, &person_id, &starts],
                )
                .unwrap();
            let items = [
                PlannedItem {
                    procedure_code_id: PORCELAIN_CODE_ID,
                    phase: 1,
                    target: Some(tooth("14")),
                    material: None,
                    alloy: None,
                },
                PlannedItem {
                    procedure_code_id: RESIN_CODE_ID,
                    phase: 1,
                    target: Some(tooth("3")),
                    material: None,
                    alloy: None,
                },
            ];
            let version_id = plans::save_plan_version(
                db,
                &CommandRequest {
                    user_id: CLINICIAN,
                    idempotency_key: "harbor-plan",
                    request_hash: "harbor-plan",
                },
                &PlanVersion {
                    plan: PlanTarget::NewPlan {
                        chart_id: &chart_id,
                    },
                    label: "Harbor",
                    items: &items,
                },
            )
            .unwrap()
            .version_id;
            let ids: Vec<(String, String)> = db
                .conn()
                .prepare(
                    "SELECT treatment_plan_item.id, procedurecode.code FROM treatment_plan_item \
                     JOIN procedurecode ON procedurecode.id = treatment_plan_item.procedure_code_id \
                     WHERE treatment_plan_item.version_id = ?1 \
                     ORDER BY procedurecode.code",
                )
                .unwrap()
                .query_map([&version_id], |row| Ok((row.get(0)?, row.get(1)?)))
                .unwrap()
                .map(|row| row.unwrap())
                .collect();
            assert_eq!(ids.len(), 2);
            let resin = ids.iter().find(|(_, code)| code == "T7203").unwrap().0.clone();
            let porcelain = ids.iter().find(|(_, code)| code == "T8114").unwrap().0.clone();
            (resin, porcelain)
        })
        .await
        .unwrap()
}

async fn book_priced_visit() -> PricedVisit {
    let (app, store, cookie, patient_id) = prepared_booking().await;
    let (resin_id, porcelain_id) = plan_item_pair(&store, &patient_id).await;
    let mut body = book_body(&patient_id, "priced-visit", VISIT_MINUTES, OPEN_START);
    body["plan_item_ids"] = json!([resin_id, porcelain_id]);
    let booked = post_book(&app, &cookie, body).await;
    assert_eq!(booked.status, StatusCode::OK, "{}", booked.json());
    PricedVisit {
        app,
        store,
        cookie,
        appointment_id: booked.json()["appointment_id"]
            .as_str()
            .unwrap()
            .to_string(),
        resin_id,
        porcelain_id,
    }
}

async fn day_card(app: &Router, cookie: &str, appointment_id: &str) -> Value {
    let book = send(
        app,
        get(
            &format!("/api/day-book?office_id={DEMO_OFFICE_ID}&date={OPEN_DAY}"),
            Some(cookie),
        ),
    )
    .await;
    assert_eq!(book.status, StatusCode::OK, "{}", book.json());
    book.json()["appointments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|card| card["appointment_id"] == appointment_id)
        .unwrap()
        .clone()
}

fn assert_priced_items(card: &Value, resin_id: &str, porcelain_id: &str, patient_visible: bool) {
    assert_eq!(card["procedure_codes"], json!(["T7203", "T8114"]));
    let items = card["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_ne!(
        items[0]["appointment_item_id"],
        items[1]["appointment_item_id"]
    );
    assert_eq!(items[0]["appointment_item_id"].as_str().unwrap().len(), 26);
    assert_eq!(items[0]["plan_item_id"], json!(resin_id));
    assert!(items[0]["procedure_id"].is_null());
    assert_eq!(items[0]["code"], "T7203");
    assert_eq!(items[0]["label"], "Resin filling");
    assert_ne!(items[0]["label"], items[0]["code"]);
    assert_eq!(items[0]["target"], "3");
    assert_eq!(items[0]["fee_cents"], json!(RESIN_FEE));
    assert_eq!(items[1]["plan_item_id"], json!(porcelain_id));
    assert!(items[1]["procedure_id"].is_null());
    assert_eq!(items[1]["code"], "T8114");
    assert_eq!(items[1]["label"], "Porcelain crown");
    assert_ne!(items[1]["label"], items[1]["code"]);
    assert_eq!(items[1]["target"], "14");
    assert_eq!(items[1]["fee_cents"], json!(PORCELAIN_FEE));
    assert_ne!(items[0]["fee_cents"], items[1]["fee_cents"]);
    if patient_visible {
        assert_eq!(items[0]["patient_cents"], json!(RESIN_PATIENT));
        assert_eq!(items[1]["patient_cents"], json!(PORCELAIN_PATIENT));
        assert_ne!(items[0]["patient_cents"], items[0]["fee_cents"]);
        assert_ne!(items[1]["patient_cents"], items[1]["fee_cents"]);
        assert_ne!(items[0]["patient_cents"], items[1]["patient_cents"]);
    } else {
        assert!(items[0]["patient_cents"].is_null());
        assert!(items[1]["patient_cents"].is_null());
    }
}

async fn item_count(store: &Store) -> i64 {
    store
        .call(|db| {
            db.conn()
                .query_row("SELECT COUNT(*) FROM appointment_item", [], |row| {
                    row.get(0)
                })
                .unwrap()
        })
        .await
        .unwrap()
}

#[tokio::test]
async fn day_book_items_list_the_attached_plan_items_with_fees_and_the_patient_estimate() {
    let priced = book_priced_visit().await;
    let card = day_card(&priced.app, &priced.cookie, &priced.appointment_id).await;
    assert_priced_items(&card, &priced.resin_id, &priced.porcelain_id, true);
}

#[tokio::test]
async fn the_day_book_card_lab_object_has_stage_overdue_and_due_on() {
    let priced = book_priced_visit().await;
    let due = "2099-01-15";
    let appointment_id = priced.appointment_id.clone();
    let resin_id = priced.resin_id.clone();
    let (chart_id, lab_case_id) = priced
        .store
        .call({
            let appointment_id = appointment_id.clone();
            let resin_id = resin_id.clone();
            move |db| {
                let chart_id: String = db
                    .conn()
                    .query_row(
                        "SELECT plan.chart_id FROM treatment_plan_item item \
                         JOIN treatment_plan_version version ON version.id = item.version_id \
                         JOIN treatment_plan plan ON plan.id = version.plan_id \
                         WHERE item.id = ?1",
                        [&resin_id],
                        |row| row.get(0),
                    )
                    .unwrap();
                let id = super::common::send_lab_case_to(
                    db,
                    &CommandRequest {
                        user_id: CLINICIAN,
                        idempotency_key: "day-book-lab-sent",
                        request_hash: "day-book-lab-sent",
                    },
                    &chart_id,
                    &resin_id,
                    Some(&appointment_id),
                    "Dental Arts",
                    NaiveDate::parse_from_str(due, "%Y-%m-%d").unwrap(),
                )
                .unwrap();
                let sent_on: String = db
                    .conn()
                    .query_row("SELECT sent_on FROM lab_case WHERE id = ?1", [&id], |row| {
                        row.get(0)
                    })
                    .unwrap();
                assert_ne!(sent_on, due);
                assert_ne!(sent_on, OPEN_DAY);
                (chart_id, id)
            }
        })
        .await
        .unwrap();
    let sent = day_card(&priced.app, &priced.cookie, &appointment_id).await;
    assert!(sent["starts_local"].as_str().unwrap().starts_with(OPEN_DAY));
    let patient_name = sent["patient_name"].as_str().unwrap().to_string();
    assert_eq!(
        sent["lab"],
        json!({
            "lab_case_id": lab_case_id,
            "items_text": "#3",
            "lab_name": "Dental Arts",
            "lab_phone": "312-555-0142",
            "stage": "sent",
            "overdue": false,
            "due_on": due,
            "is_try_in": false,
            "call_name": patient_name,
            "call_phone": null,
            "allowed_actions": ["try_in", "record_contact"]
        })
    );
    priced
        .store
        .call({
            let chart_id = chart_id.clone();
            let lab_case_id = lab_case_id.clone();
            move |db| {
                lab_cases::receive_lab_case(
                    db,
                    &CommandRequest {
                        user_id: CLINICIAN,
                        idempotency_key: "day-book-lab-received",
                        request_hash: "day-book-lab-received",
                    },
                    &chart_id,
                    &lab_case_id,
                )
                .unwrap();
            }
        })
        .await
        .unwrap();
    let received = day_card(&priced.app, &priced.cookie, &appointment_id).await;
    assert_eq!(
        received["lab"],
        json!({
            "lab_case_id": lab_case_id,
            "items_text": "#3",
            "lab_name": "Dental Arts",
            "lab_phone": "312-555-0142",
            "stage": "received",
            "overdue": false,
            "due_on": null,
            "is_try_in": false,
            "call_name": "Marisol Vega",
            "call_phone": null,
            "allowed_actions": []
        })
    );
}

async fn day_book_body(app: &Router, cookie: &str) -> Value {
    let book = send(
        app,
        get(
            &format!("/api/day-book?office_id={DEMO_OFFICE_ID}&date={OPEN_DAY}"),
            Some(cookie),
        ),
    )
    .await;
    assert_eq!(book.status, StatusCode::OK, "{}", book.json());
    book.json()
}

#[tokio::test]
async fn the_day_book_carries_scheduled_production_and_goal_in_cents_and_null_without_a_goal() {
    let priced = book_priced_visit().await;
    let seeded: Option<i64> = priced
        .store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT daily_production_goal_cents FROM office WHERE id = ?1",
                    [DEMO_OFFICE_ID],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(seeded, Some(950_000));
    let book = day_book_body(&priced.app, &priced.cookie).await;
    assert_eq!(book["appointments"].as_array().unwrap().len(), 1);
    assert_eq!(
        book["appointments"][0]["appointment_id"],
        priced.appointment_id
    );
    assert_eq!(
        book["appointments"][0]["items"][0]["fee_cents"],
        json!(RESIN_FEE)
    );
    assert_eq!(
        book["appointments"][0]["items"][1]["fee_cents"],
        json!(PORCELAIN_FEE)
    );
    assert_ne!(RESIN_FEE, PORCELAIN_FEE);
    assert_eq!(
        book["production"],
        json!({ "scheduled_cents": RESIN_FEE + PORCELAIN_FEE, "goal_cents": 950_000 })
    );
    assert_eq!(book["cancelled_production_cents"], json!(0));
    priced
        .store
        .call(|db| {
            db.conn()
                .execute(
                    "UPDATE office SET daily_production_goal_cents = NULL WHERE id = ?1",
                    [DEMO_OFFICE_ID],
                )
                .unwrap();
        })
        .await
        .unwrap();
    let cleared = day_book_body(&priced.app, &priced.cookie).await;
    assert!(cleared["production"].is_null());
    assert_eq!(cleared["cancelled_production_cents"], json!(0));
    assert_eq!(cleared["appointments"].as_array().unwrap().len(), 1);
}

async fn day_on(app: &Router, cookie: &str, date: &str) -> Value {
    let book = send(
        app,
        get(
            &format!("/api/day-book?office_id={DEMO_OFFICE_ID}&date={date}"),
            Some(cookie),
        ),
    )
    .await;
    assert_eq!(book.status, StatusCode::OK, "{}", book.json());
    book.json()
}

#[tokio::test]
async fn the_day_book_carries_the_fees_lost_to_cancellations_on_the_cancel_day() {
    let priced = book_priced_visit().await;
    let today = priced
        .store
        .call(|db| {
            prakari::local_time::local_today(db, DEMO_OFFICE_ID)
                .unwrap()
                .to_string()
        })
        .await
        .unwrap();
    assert_ne!(today, OPEN_DAY);
    let before = day_on(&priced.app, &priced.cookie, &today).await;
    let before_cents = before["cancelled_production_cents"].as_i64().unwrap();
    let visit_before = day_on(&priced.app, &priced.cookie, OPEN_DAY).await;
    assert_eq!(visit_before["cancelled_production_cents"], json!(0));
    let card = visit_before["appointments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|card| card["appointment_id"] == priced.appointment_id)
        .unwrap();
    let fee_sum: i64 = card["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["fee_cents"].as_i64().unwrap())
        .sum();
    assert_eq!(fee_sum, RESIN_FEE + PORCELAIN_FEE);
    assert_ne!(RESIN_FEE, PORCELAIN_FEE);
    let cancelled = send(
        &priced.app,
        post(
            &format!("/api/appointments/{}/cancel", priced.appointment_id),
            &priced.cookie,
        ),
    )
    .await;
    assert_eq!(cancelled.status, StatusCode::OK, "{}", cancelled.json());
    let after = day_on(&priced.app, &priced.cookie, &today).await;
    assert_eq!(
        after["cancelled_production_cents"],
        json!(before_cents + RESIN_FEE + PORCELAIN_FEE)
    );
    let visit_after = day_on(&priced.app, &priced.cookie, OPEN_DAY).await;
    assert_eq!(visit_after["cancelled_production_cents"], json!(0));
}

#[tokio::test]
async fn day_book_items_hide_the_patient_estimate_without_patient_view_and_keep_the_fee() {
    let priced = book_priced_visit().await;
    priced
        .store
        .call(|db| {
            db.conn()
                .execute(
                    "INSERT INTO user (id, name) VALUES (?1, 'Schedule reader')",
                    [SCHEDULE_READER],
                )
                .unwrap();
            db.conn()
                .execute("INSERT INTO role (id, name) VALUES (?1, ?1)", [SCHEDULE_ROLE])
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO user_role (id, user_id, role_id, effective_from) \
                     VALUES (?1, ?2, ?1, '2000-01-01')",
                    [SCHEDULE_ROLE, SCHEDULE_READER],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO role_permission (role_id, permission) VALUES (?1, 'schedule.view')",
                    [SCHEDULE_ROLE],
                )
                .unwrap();
        })
        .await
        .unwrap();
    let cookie = sign_in(&priced.app, SCHEDULE_READER).await;
    let card = day_card(&priced.app, &cookie, &priced.appointment_id).await;
    assert_priced_items(&card, &priced.resin_id, &priced.porcelain_id, false);
}

const ESTIMATE_NOTE: &str = "Figured from the plan's one coinsurance rate, its deductible and annual max, after what is on file as used in the benefit year from Jan 1, 2027. The payer's EOB decides.";
const NO_FEE_NOTE: &str = "No fee for this code in the fee schedule in use.";

#[tokio::test]
async fn the_day_book_payload_carries_estimate_basis_and_omits_it_without_patient_view() {
    let priced = book_priced_visit().await;
    priced
        .store
        .call(|db| {
            db.conn()
                .execute(
                    "UPDATE fee SET amount_cents = NULL WHERE procedure_code_id = ?1",
                    [RESIN_CODE_ID],
                )
                .unwrap();
        })
        .await
        .unwrap();
    let card = day_card(&priced.app, &priced.cookie, &priced.appointment_id).await;
    let items = card["items"].as_array().unwrap();
    assert_eq!(items[0]["code"], "T7203");
    assert_eq!(items[1]["code"], "T8114");
    assert!(items[0]["fee_cents"].is_null());
    assert!(items[0]["patient_cents"].is_null());
    assert_eq!(
        items[0]["estimate_basis"],
        json!({ "kind": "unknown", "note": NO_FEE_NOTE })
    );
    assert_eq!(items[1]["fee_cents"], json!(PORCELAIN_FEE));
    assert_eq!(items[1]["patient_cents"], json!(PORCELAIN_PATIENT));
    assert_eq!(
        items[1]["estimate_basis"],
        json!({ "kind": "estimate", "note": ESTIMATE_NOTE })
    );
    assert_ne!(items[0]["estimate_basis"], items[1]["estimate_basis"]);
    assert_ne!(
        items[0]["estimate_basis"]["note"],
        items[1]["estimate_basis"]["note"]
    );
    priced
        .store
        .call(|db| {
            db.conn()
                .execute(
                    "INSERT INTO user (id, name) VALUES (?1, 'Schedule reader')",
                    [SCHEDULE_READER],
                )
                .unwrap();
            db.conn()
                .execute("INSERT INTO role (id, name) VALUES (?1, ?1)", [SCHEDULE_ROLE])
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO user_role (id, user_id, role_id, effective_from) \
                     VALUES (?1, ?2, ?1, '2000-01-01')",
                    [SCHEDULE_ROLE, SCHEDULE_READER],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO role_permission (role_id, permission) VALUES (?1, 'schedule.view')",
                    [SCHEDULE_ROLE],
                )
                .unwrap();
        })
        .await
        .unwrap();
    let cookie = sign_in(&priced.app, SCHEDULE_READER).await;
    let hidden = day_card(&priced.app, &cookie, &priced.appointment_id).await;
    let hidden_items = hidden["items"].as_array().unwrap();
    assert_eq!(hidden_items[0]["code"], "T7203");
    assert_eq!(hidden_items[1]["code"], "T8114");
    assert!(hidden_items[0]["estimate_basis"].is_null());
    assert!(hidden_items[1]["estimate_basis"].is_null());
    assert!(hidden_items[0]["patient_cents"].is_null());
    assert!(hidden_items[1]["patient_cents"].is_null());
    assert!(hidden_items[0]["fee_cents"].is_null());
    assert_eq!(hidden_items[1]["fee_cents"], json!(PORCELAIN_FEE));
    assert_ne!(hidden_items[0]["fee_cents"], hidden_items[1]["fee_cents"]);
}

#[tokio::test]
async fn booking_without_plan_item_ids_leaves_the_visit_item_list_empty() {
    let (app, _store, cookie, patient_id) = prepared_booking().await;
    let omitted = post_book(
        &app,
        &cookie,
        book_body(&patient_id, "omit-items", VISIT_MINUTES, OPEN_START),
    )
    .await;
    assert_eq!(omitted.status, StatusCode::OK, "{}", omitted.json());
    let omitted_id = omitted.json()["appointment_id"]
        .as_str()
        .unwrap()
        .to_string();
    let omitted_card = day_card(&app, &cookie, &omitted_id).await;
    assert_eq!(omitted_card["items"], json!([]));
    assert_eq!(omitted_card["procedure_codes"], json!([]));
    let mut empty = book_body(&patient_id, "empty-items", VISIT_MINUTES, NEXT_START);
    empty["plan_item_ids"] = json!([]);
    let booked = post_book(&app, &cookie, empty).await;
    assert_eq!(booked.status, StatusCode::OK, "{}", booked.json());
    let card = day_card(
        &app,
        &cookie,
        booked.json()["appointment_id"].as_str().unwrap(),
    )
    .await;
    assert_eq!(card["items"], json!([]));
    assert_eq!(card["procedure_codes"], json!([]));
}

#[tokio::test]
async fn booking_an_unknown_plan_item_names_the_refusal_and_books_nothing() {
    let (app, store, cookie, patient_id) = prepared_booking().await;
    let before_appointments = appointment_count(&store).await;
    let before_items = item_count(&store).await;
    let mut body = book_body(&patient_id, "missing-item", VISIT_MINUTES, OPEN_START);
    body["plan_item_ids"] = json!([UNKNOWN_PLAN_ITEM]);
    let reply = post_book(&app, &cookie, body).await;
    assert_refusal(&reply, "unknown_plan_item", "That plan item is not known.");
    assert_eq!(appointment_count(&store).await, before_appointments);
    assert_eq!(item_count(&store).await, before_items);
}

#[tokio::test]
async fn booking_a_plan_item_on_another_chart_names_the_refusal_and_books_nothing() {
    let (app, store, cookie, patient_id) = prepared_booking().await;
    let theirs: String = store
        .call(|db| {
            db.conn()
                .execute(
                    "INSERT INTO person (id, first_name, last_name) VALUES (?1, 'Bo', 'Peep')",
                    [OTHER_PERSON],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO patient (id, person_id, practice_id, home_office_id) \
                     VALUES (?1, ?2, ?3, ?4)",
                    [
                        OTHER_PATIENT,
                        OTHER_PERSON,
                        DEMO_PRACTICE_ID,
                        DEMO_OFFICE_ID,
                    ],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO chart (id, patient_id, role, document_folder) \
                     VALUES (?1, ?2, 'office', 'bo-peep')",
                    [OTHER_CHART, OTHER_PATIENT],
                )
                .unwrap();
            let code_id: String = db
                .conn()
                .query_row(
                    "SELECT id FROM procedurecode WHERE practice_id = ?1 ORDER BY code LIMIT 1",
                    [DEMO_PRACTICE_ID],
                    |row| row.get(0),
                )
                .unwrap();
            let items = [PlannedItem {
                procedure_code_id: &code_id,
                phase: 1,
                target: None,
                material: None,
                alloy: None,
            }];
            let version_id = plans::save_plan_version(
                db,
                &CommandRequest {
                    user_id: CLINICIAN,
                    idempotency_key: "their-plan",
                    request_hash: "their-plan",
                },
                &PlanVersion {
                    plan: PlanTarget::NewPlan {
                        chart_id: OTHER_CHART,
                    },
                    label: "Theirs",
                    items: &items,
                },
            )
            .unwrap()
            .version_id;
            db.conn()
                .query_row(
                    "SELECT id FROM treatment_plan_item WHERE version_id = ?1",
                    [&version_id],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap();
    let before_appointments = appointment_count(&store).await;
    let before_items = item_count(&store).await;
    let mut body = book_body(&patient_id, "other-chart-item", VISIT_MINUTES, OPEN_START);
    body["plan_item_ids"] = json!([theirs]);
    let reply = post_book(&app, &cookie, body).await;
    assert_refusal(&reply, "unknown_plan_item", "That plan item is not known.");
    assert_eq!(appointment_count(&store).await, before_appointments);
    assert_eq!(item_count(&store).await, before_items);
}

#[tokio::test]
async fn booking_rolls_back_when_a_later_plan_item_is_unknown() {
    let (app, store, cookie, patient_id) = prepared_booking().await;
    let (resin_id, _porcelain_id) = plan_item_pair(&store, &patient_id).await;
    let before_appointments = appointment_count(&store).await;
    let before_items = item_count(&store).await;
    let mut body = book_body(&patient_id, "later-missing", VISIT_MINUTES, OPEN_START);
    body["plan_item_ids"] = json!([resin_id, LATER_UNKNOWN_PLAN_ITEM]);
    let reply = post_book(&app, &cookie, body).await;
    assert_refusal(&reply, "unknown_plan_item", "That plan item is not known.");
    assert_eq!(appointment_count(&store).await, before_appointments);
    assert_eq!(item_count(&store).await, before_items);
}

#[tokio::test]
async fn reusing_a_booking_key_with_different_plan_items_is_rejected() {
    let (app, store, cookie, patient_id) = prepared_booking().await;
    let (resin_id, porcelain_id) = plan_item_pair(&store, &patient_id).await;
    let before = appointment_count(&store).await;
    let mut first = book_body(&patient_id, "items-once", VISIT_MINUTES, OPEN_START);
    first["plan_item_ids"] = json!([resin_id, porcelain_id]);
    let booked = post_book(&app, &cookie, first).await;
    assert_eq!(booked.status, StatusCode::OK, "{}", booked.json());
    let appointment_id = booked.json()["appointment_id"]
        .as_str()
        .unwrap()
        .to_string();
    let mut changed = book_body(&patient_id, "items-once", VISIT_MINUTES, OPEN_START);
    changed["plan_item_ids"] = json!([porcelain_id]);
    let reply = post_book(&app, &cookie, changed).await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "idempotency_key_reused");
    assert!(reply.json().get("message").is_none());
    assert_eq!(appointment_count(&store).await, before + 1);
    let card = day_card(&app, &cookie, &appointment_id).await;
    assert_priced_items(&card, &resin_id, &porcelain_id, true);
}

const STOCK_FRONT_DESK: &str = "01JD0000000000000000000B20";
const STOCK_FRONT_DESK_ASSIGNMENT: &str = "01JD0000000000000000000B21";
const OTHER_OFFICE_BOOKER: &str = "01JD0000000000000000000B22";
const OTHER_OFFICE_ROLE: &str = "01JD0000000000000000000B23";
const OTHER_OFFICE_ASSIGNMENT: &str = "01JD0000000000000000000B24";
const OTHER_OFFICE: &str = "01JD0000000000000000000B25";
const OTHER_BUILDING: &str = "01JD0000000000000000000B26";
const UNKNOWN_CHART: &str = "01JD00000000000000000000FF";

fn bookable_path(chart_id: &str, office_id: &str) -> String {
    format!("/api/charts/{chart_id}/bookable-plan-items?office_id={office_id}")
}

async fn chart_id_of(store: &Store, patient_id: &str) -> String {
    let patient_id = patient_id.to_string();
    store
        .call(move |db| {
            db.conn()
                .query_row(
                    "SELECT id FROM chart WHERE patient_id = ?1 AND role = 'office'",
                    [patient_id],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap()
}

async fn accept_plan_items(store: &Store, ids: &[String]) {
    let ids = ids.to_vec();
    store
        .call(move |db| {
            for (index, id) in ids.iter().enumerate() {
                let key = format!("accept-bookable-{index}");
                plans::accept_plan_item(
                    db,
                    &CommandRequest {
                        user_id: CLINICIAN,
                        idempotency_key: &key,
                        request_hash: &key,
                    },
                    id,
                    &plans::ExpectedFigures::default(),
                )
                .unwrap();
            }
        })
        .await
        .unwrap();
}

fn insert_stock_front_desk(db: &prakari::db::Db) {
    db.conn()
        .execute(
            "INSERT INTO user (id, name) VALUES (?1, 'Stock Front Desk')",
            [STOCK_FRONT_DESK],
        )
        .unwrap();
    let assigned = db
        .conn()
        .execute(
            "INSERT INTO user_role (id, user_id, role_id, effective_from) \
             SELECT ?1, ?2, id, '2020-01-01' FROM role WHERE template_key = 'fd'",
            [STOCK_FRONT_DESK_ASSIGNMENT, STOCK_FRONT_DESK],
        )
        .unwrap();
    assert_eq!(assigned, 1);
    let overrides: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM user_override WHERE user_id = ?1",
            [STOCK_FRONT_DESK],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(overrides, 0);
}

fn bookable_audits(db: &prakari::db::Db, user_id: &str) -> Vec<(String, Option<String>)> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT outcome, permission FROM audit_event \
             WHERE action = 'bookable_plan_items' AND user_id = ?1 ORDER BY position",
        )
        .unwrap();
    statement
        .query_map([user_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

async fn attached_plan_items(store: &Store, appointment_id: &str) -> Vec<String> {
    let appointment_id = appointment_id.to_string();
    store
        .call(move |db| {
            let mut statement = db
                .conn()
                .prepare(
                    "SELECT plan_item_id FROM appointment_item \
                     WHERE appointment_id = ?1 ORDER BY position",
                )
                .unwrap();
            statement
                .query_map([appointment_id], |row| row.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        })
        .await
        .unwrap()
}

#[tokio::test]
async fn bookable_plan_items_route_is_refused_without_schedule_book() {
    let (app, store, _cookie, patient_id) = prepared_booking().await;
    technician(&store).await;
    let chart_id = chart_id_of(&store, &patient_id).await;
    let cookie = sign_in(&app, TECHNICIAN).await;
    let reply = send(
        &app,
        get(&bookable_path(&chart_id, DEMO_OFFICE_ID), Some(&cookie)),
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.json());
    let audits = store
        .call(|db| bookable_audits(db, TECHNICIAN))
        .await
        .unwrap();
    assert_eq!(
        audits,
        vec![("denied".to_string(), Some("schedule.book".to_string()))]
    );
}

#[tokio::test]
async fn bookable_plan_items_route_is_refused_when_schedule_book_is_only_at_another_office() {
    let (app, store, _cookie, patient_id) = prepared_booking().await;
    let chart_id = chart_id_of(&store, &patient_id).await;
    store
        .call(|db| {
            db.conn()
                .execute(
                    "INSERT INTO building (id, street, city, region, postal_code, timezone) \
                     VALUES (?1, '2 Lake Street', 'Chicago', 'IL', '60601', 'America/Chicago')",
                    [OTHER_BUILDING],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO office (id, practice_id, building_id, name) \
                     VALUES (?1, ?2, ?3, 'Other')",
                    [OTHER_OFFICE, DEMO_PRACTICE_ID, OTHER_BUILDING],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO user (id, name) VALUES (?1, 'Other office booker')",
                    [OTHER_OFFICE_BOOKER],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO role (id, name) VALUES (?1, 'Other office book')",
                    [OTHER_OFFICE_ROLE],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO role_permission (role_id, permission) VALUES (?1, 'schedule.book')",
                    [OTHER_OFFICE_ROLE],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO user_role (id, user_id, role_id, office_id, effective_from) \
                     VALUES (?1, ?2, ?3, ?4, '2020-01-01')",
                    [
                        OTHER_OFFICE_ASSIGNMENT,
                        OTHER_OFFICE_BOOKER,
                        OTHER_OFFICE_ROLE,
                        OTHER_OFFICE,
                    ],
                )
                .unwrap();
        })
        .await
        .unwrap();
    let cookie = sign_in(&app, OTHER_OFFICE_BOOKER).await;
    let refused = send(
        &app,
        get(&bookable_path(&chart_id, DEMO_OFFICE_ID), Some(&cookie)),
    )
    .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.json());
    let at_own_office = send(
        &app,
        get(&bookable_path(&chart_id, OTHER_OFFICE), Some(&cookie)),
    )
    .await;
    assert_eq!(
        at_own_office.status,
        StatusCode::OK,
        "{}",
        at_own_office.json()
    );
    let audits = store
        .call(|db| bookable_audits(db, OTHER_OFFICE_BOOKER))
        .await
        .unwrap();
    assert_eq!(
        audits,
        vec![
            ("denied".to_string(), Some("schedule.book".to_string())),
            ("success".to_string(), None),
        ]
    );
}

#[tokio::test]
async fn a_stock_front_desk_user_without_chart_view_reads_bookable_items_and_books_them() {
    let (app, store, _cookie, patient_id) = prepared_booking().await;
    let (resin_id, porcelain_id) = plan_item_pair(&store, &patient_id).await;
    accept_plan_items(&store, &[porcelain_id.clone(), resin_id.clone()]).await;
    let chart_id = chart_id_of(&store, &patient_id).await;
    store.call(insert_stock_front_desk).await.unwrap();
    let cookie = sign_in(&app, STOCK_FRONT_DESK).await;
    let summary = send(
        &app,
        get(&format!("/api/charts/{chart_id}/summary"), Some(&cookie)),
    )
    .await;
    assert_eq!(summary.status, StatusCode::FORBIDDEN, "{}", summary.json());
    let unknown = send(
        &app,
        get(&bookable_path(UNKNOWN_CHART, DEMO_OFFICE_ID), Some(&cookie)),
    )
    .await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND, "{}", unknown.json());
    store
        .call(|db| {
            db.conn()
                .execute(
                    "UPDATE appointment_type SET procedure_code_id = ?1 WHERE id = ?2",
                    [PORCELAIN_CODE_ID, CROWN_TYPE],
                )
                .unwrap();
            db.conn()
                .execute(
                    "UPDATE treatment_plan_item SET phase = 2 WHERE procedure_code_id = ?1",
                    [RESIN_CODE_ID],
                )
                .unwrap();
        })
        .await
        .unwrap();
    let reply = send(
        &app,
        get(&bookable_path(&chart_id, DEMO_OFFICE_ID), Some(&cookie)),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
    let body = reply.json();
    let rows = body.as_array().unwrap();
    assert_eq!(rows.len(), 2);
    for row in rows {
        let keys: Vec<&str> = row
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        let mut sorted = keys.clone();
        sorted.sort_unstable();
        assert_eq!(
            sorted,
            [
                "appointment_type_id",
                "code",
                "expired_predetermination_on",
                "label",
                "phase",
                "plan_item_id",
                "sent_lab_due_on",
                "target"
            ]
        );
        assert!(row.get("fee_cents").is_none());
        assert!(row.get("patient_cents").is_none());
        assert!(row.get("notes").is_none());
        assert!(row.get("estimate").is_none());
    }
    assert_eq!(
        body,
        json!([
            {
                "plan_item_id": porcelain_id,
                "code": "T8114",
                "label": "Porcelain crown",
                "phase": 1,
                "target": "14",
                "appointment_type_id": CROWN_TYPE,
                "sent_lab_due_on": null,
                "expired_predetermination_on": null
            },
            {
                "plan_item_id": resin_id,
                "code": "T7203",
                "label": "Resin filling",
                "phase": 2,
                "target": "3",
                "appointment_type_id": null,
                "sent_lab_due_on": null,
                "expired_predetermination_on": null
            }
        ])
    );
    let audits = store
        .call(|db| bookable_audits(db, STOCK_FRONT_DESK))
        .await
        .unwrap();
    assert_eq!(audits, vec![("success".to_string(), None)]);
    let mut body = book_body(&patient_id, "front-desk-plan", VISIT_MINUTES, OPEN_START);
    body["plan_item_ids"] = json!([porcelain_id, resin_id]);
    let booked = post_book(&app, &cookie, body).await;
    assert_eq!(booked.status, StatusCode::OK, "{}", booked.json());
    let appointment_id = booked.json()["appointment_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(appointment_id, "");
    assert_eq!(
        attached_plan_items(&store, &appointment_id).await,
        vec![porcelain_id, resin_id]
    );
}

#[tokio::test]
async fn bookable_plan_items_route_returns_sent_lab_due_on_for_sent_cases_and_null_for_received_or_absent()
 {
    let (app, store, cookie, patient_id) = prepared_booking().await;
    let (resin_id, porcelain_id) = plan_item_pair(&store, &patient_id).await;
    accept_plan_items(&store, &[porcelain_id.clone(), resin_id.clone()]).await;
    let chart_id = chart_id_of(&store, &patient_id).await;
    let chart_for_send = chart_id.clone();
    let porcelain_for_send = porcelain_id.clone();
    let resin_for_send = resin_id.clone();
    store
        .call(move |db| {
            let send_request = CommandRequest {
                user_id: DEMO_USER_ID,
                idempotency_key: "bookable-lab-sent",
                request_hash: "bookable-lab-sent",
            };
            super::common::send_lab_case_to(
                db,
                &send_request,
                &chart_for_send,
                &porcelain_for_send,
                None,
                "Dental Arts",
                NaiveDate::from_ymd_opt(2027, 1, 14).unwrap(),
            )
            .unwrap();
            let recv_send_request = CommandRequest {
                user_id: DEMO_USER_ID,
                idempotency_key: "bookable-lab-recv-send",
                request_hash: "bookable-lab-recv-send",
            };
            let received_case_id = super::common::send_lab_case_to(
                db,
                &recv_send_request,
                &chart_for_send,
                &resin_for_send,
                None,
                "Dental Arts",
                NaiveDate::from_ymd_opt(2027, 1, 10).unwrap(),
            )
            .unwrap();
            let recv_request = CommandRequest {
                user_id: DEMO_USER_ID,
                idempotency_key: "bookable-lab-recv",
                request_hash: "bookable-lab-recv",
            };
            lab_cases::receive_lab_case(db, &recv_request, &chart_for_send, &received_case_id)
                .unwrap();
        })
        .await
        .unwrap();
    let reply = send(
        &app,
        get(&bookable_path(&chart_id, DEMO_OFFICE_ID), Some(&cookie)),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
    assert_eq!(
        reply.json(),
        json!([
            {
                "plan_item_id": porcelain_id,
                "code": "T8114",
                "label": "Porcelain crown",
                "phase": 1,
                "target": "14",
                "appointment_type_id": null,
                "sent_lab_due_on": "2027-01-14",
                "expired_predetermination_on": null
            },
            {
                "plan_item_id": resin_id,
                "code": "T7203",
                "label": "Resin filling",
                "phase": 1,
                "target": "3",
                "appointment_type_id": null,
                "sent_lab_due_on": null,
                "expired_predetermination_on": null
            }
        ])
    );
}

#[tokio::test]
async fn bookable_plan_items_route_returns_expired_predetermination_on_and_omits_current_or_absent_approvals()
 {
    const COVERAGE: &str = "01JD0000000000000000000P09";

    let (app, store, cookie, patient_id) = prepared_booking().await;
    let (resin_id, porcelain_id) = plan_item_pair(&store, &patient_id).await;
    accept_plan_items(&store, &[porcelain_id.clone(), resin_id.clone()]).await;
    let chart_id = chart_id_of(&store, &patient_id).await;
    let chart_for_setup = chart_id.clone();
    let patient_for_setup = patient_id.clone();
    let porcelain_for_setup = porcelain_id.clone();
    store
        .call(move |db| {
            let (person_id, plan_id): (String, String) = db
                .conn()
                .query_row(
                    "SELECT patient.person_id, (SELECT id FROM insurance_plan ORDER BY id LIMIT 1) \
                     FROM patient WHERE patient.id = ?1",
                    [&patient_for_setup],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO coverage \
                     (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from, effective_to) \
                     VALUES (?1, ?2, ?3, ?4, 'self', 'secondary', '2020-01-01', NULL)",
                    [COVERAGE, chart_for_setup.as_str(), plan_id.as_str(), person_id.as_str()],
                )
                .unwrap();
            let older_request = CommandRequest {
                user_id: DEMO_USER_ID,
                idempotency_key: "bookable-predet-older",
                request_hash: "bookable-predet-older",
            };
            predeterminations::record_predetermination(
                db,
                &older_request,
                &NewPredetermination {
                    patient_id: &patient_for_setup,
                    coverage_id: COVERAGE,
                    plan_item_ids: &[porcelain_for_setup.as_str()],
                    number: "PD-2025",
                    approved_cents: 50_000,
                    expires_on: NaiveDate::from_ymd_opt(2025, 10, 1).unwrap(),
                },
            )
            .unwrap();
            let newer_expired_request = CommandRequest {
                user_id: DEMO_USER_ID,
                idempotency_key: "bookable-predet-newer-expired",
                request_hash: "bookable-predet-newer-expired",
            };
            predeterminations::record_predetermination(
                db,
                &newer_expired_request,
                &NewPredetermination {
                    patient_id: &patient_for_setup,
                    coverage_id: COVERAGE,
                    plan_item_ids: &[porcelain_for_setup.as_str()],
                    number: "PD-2026",
                    approved_cents: 55_000,
                    expires_on: NaiveDate::from_ymd_opt(2026, 1, 15).unwrap(),
                },
            )
            .unwrap();
        })
        .await
        .unwrap();

    let reply = send(
        &app,
        get(&bookable_path(&chart_id, DEMO_OFFICE_ID), Some(&cookie)),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
    assert_eq!(
        reply.json(),
        json!([
            {
                "plan_item_id": porcelain_id,
                "code": "T8114",
                "label": "Porcelain crown",
                "phase": 1,
                "target": "14",
                "appointment_type_id": null,
                "sent_lab_due_on": null,
                "expired_predetermination_on": "2026-01-15"
            },
            {
                "plan_item_id": resin_id,
                "code": "T7203",
                "label": "Resin filling",
                "phase": 1,
                "target": "3",
                "appointment_type_id": null,
                "sent_lab_due_on": null,
                "expired_predetermination_on": null
            }
        ])
    );

    let patient_for_renew = patient_id.clone();
    let porcelain_for_renew = porcelain_id.clone();
    store
        .call(move |db| {
            let renew_request = CommandRequest {
                user_id: DEMO_USER_ID,
                idempotency_key: "bookable-predet-current",
                request_hash: "bookable-predet-current",
            };
            predeterminations::record_predetermination(
                db,
                &renew_request,
                &NewPredetermination {
                    patient_id: &patient_for_renew,
                    coverage_id: COVERAGE,
                    plan_item_ids: &[porcelain_for_renew.as_str()],
                    number: "PD-2030",
                    approved_cents: 59_000,
                    expires_on: NaiveDate::from_ymd_opt(2030, 6, 1).unwrap(),
                },
            )
            .unwrap();
        })
        .await
        .unwrap();

    let after_renew = send(
        &app,
        get(&bookable_path(&chart_id, DEMO_OFFICE_ID), Some(&cookie)),
    )
    .await;
    assert_eq!(after_renew.status, StatusCode::OK, "{}", after_renew.json());
    assert_eq!(
        after_renew.json(),
        json!([
            {
                "plan_item_id": porcelain_id,
                "code": "T8114",
                "label": "Porcelain crown",
                "phase": 1,
                "target": "14",
                "appointment_type_id": null,
                "sent_lab_due_on": null,
                "expired_predetermination_on": null
            },
            {
                "plan_item_id": resin_id,
                "code": "T7203",
                "label": "Resin filling",
                "phase": 1,
                "target": "3",
                "appointment_type_id": null,
                "sent_lab_due_on": null,
                "expired_predetermination_on": null
            }
        ])
    );
}

const NEW_PATIENT_TYPE: &str = "01JD0000000000000000000054";

#[tokio::test]
async fn the_day_book_lists_the_types_code_for_a_visit_with_nothing_attached() {
    let (app, _store, cookie, patient_id) = prepared_booking().await;
    let new_patient_visit = post_book(
        &app,
        &cookie,
        json!({
            "idempotency_key": "type-code-visit",
            "patient_id": patient_id,
            "office_id": DEMO_OFFICE_ID,
            "appointment_type_id": NEW_PATIENT_TYPE,
            "starts_local": format!("{OPEN_DAY}T08:00:00"),
            "minutes": VISIT_MINUTES,
            "operatory_id": CHAIR,
            "provider_id": DENTIST,
            "exam_dentist_id": null,
        }),
    )
    .await;
    assert_eq!(
        new_patient_visit.status,
        StatusCode::OK,
        "{}",
        new_patient_visit.json()
    );
    let new_patient_id = new_patient_visit.json()["appointment_id"]
        .as_str()
        .unwrap()
        .to_string();
    let plain_visit = post_book(
        &app,
        &cookie,
        book_body(
            &patient_id,
            "plain-visit",
            VISIT_MINUTES,
            &format!("{OPEN_DAY}T10:00:00"),
        ),
    )
    .await;
    assert_eq!(plain_visit.status, StatusCode::OK, "{}", plain_visit.json());
    let plain_id = plain_visit.json()["appointment_id"]
        .as_str()
        .unwrap()
        .to_string();

    let book = send(
        &app,
        get(
            &format!("/api/day-book?office_id={DEMO_OFFICE_ID}&date={OPEN_DAY}"),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(book.status, StatusCode::OK, "{}", book.json());
    let body = book.json();
    let appointments = body["appointments"].as_array().unwrap();
    let new_patient_card = appointments
        .iter()
        .find(|card| card["appointment_id"] == new_patient_id)
        .unwrap();
    assert_eq!(new_patient_card["procedure_codes"], json!(["D0150"]));
    assert_eq!(new_patient_card["items"], json!([]));
    let plain_card = appointments
        .iter()
        .find(|card| card["appointment_id"] == plain_id)
        .unwrap();
    assert_eq!(plain_card["procedure_codes"], json!([]));
    assert_eq!(plain_card["items"], json!([]));
}

#[tokio::test]
async fn emergency_openings_surface_in_matching_zone_and_advance_to_next_protected_slot() {
    let (app, store, cookie, patient_id) = prepared_booking().await;
    let second_patient: String = store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT id FROM patient ORDER BY id LIMIT 1 OFFSET 1",
                    [],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap();

    let query = |patient: &str| {
        format!(
            "/api/booking-openings?office_id={DEMO_OFFICE_ID}&appointment_type_id={EMERGENCY_TYPE}\
             &patient_id={patient}&minutes=30&from={OPEN_DAY}&through={NEXT_OPEN_DAY}\
             &provider=first_available&exam_dentist=none"
        )
    };

    let first_reply = send(&app, get(&query(&patient_id), Some(&cookie))).await;
    assert_eq!(first_reply.status, StatusCode::OK, "{}", first_reply.json());
    let first_body = first_reply.json();
    let slots = first_body["slots"].as_array().unwrap();
    let first = &slots[0];
    assert_eq!(first["starts_local"], format!("{OPEN_DAY}T16:00:00"));
    assert_eq!(first["operatory_id"], CHAIR_THREE);
    assert_eq!(first["in_matching_zone"], json!(true));
    let unzoned = slots
        .iter()
        .find(|slot| slot["starts_local"] == format!("{OPEN_DAY}T08:00:00"))
        .unwrap();
    assert_eq!(unzoned["in_matching_zone"], json!(false));

    let booked = post_book(
        &app,
        &cookie,
        json!({
            "idempotency_key": "api-emergency-zone-1",
            "patient_id": patient_id,
            "office_id": DEMO_OFFICE_ID,
            "appointment_type_id": EMERGENCY_TYPE,
            "starts_local": first["starts_local"],
            "minutes": 30,
            "operatory_id": first["operatory_id"],
            "provider_id": first["provider_id"],
            "exam_dentist_id": null,
        }),
    )
    .await;
    assert_eq!(booked.status, StatusCode::OK, "{}", booked.json());
    assert_eq!(booked.json()["warnings"], json!([]));

    let next_reply = send(&app, get(&query(&second_patient), Some(&cookie))).await;
    assert_eq!(next_reply.status, StatusCode::OK, "{}", next_reply.json());
    let next_body = next_reply.json();
    let next_slots = next_body["slots"].as_array().unwrap();
    let next = &next_slots[0];
    assert_eq!(next["starts_local"], format!("{NEXT_OPEN_DAY}T16:00:00"));
    assert_eq!(next["operatory_id"], CHAIR_THREE);
    assert_eq!(next["in_matching_zone"], json!(true));
}

#[tokio::test]
async fn booking_large_unapproved_case_returns_predetermination_required_enforces_manager_permission_without_leak_and_lists_in_exceptions_report()
 {
    let (app, store, front_desk_cookie, patient_id) = prepared_booking().await;
    let manager_cookie = sign_in(&app, prakari::demo::DEMO_MANAGER_USER_ID).await;
    let (plan_item_id, coverage_plan_fee) = store
        .call({
            let patient_id = patient_id.clone();
            move |db| {
                let chart_id: String = db
                    .conn()
                    .query_row(
                        "SELECT id FROM chart WHERE patient_id = ?1 AND role = 'office'",
                        [&patient_id],
                        |row| row.get(0),
                    )
                    .unwrap();
                let person_id: String = db
                    .conn()
                    .query_row(
                        "SELECT person_id FROM patient WHERE id = ?1",
                        [&patient_id],
                        |row| row.get(0),
                    )
                    .unwrap();
                let plan_id: String = db
                    .conn()
                    .query_row(
                        "SELECT id FROM insurance_plan ORDER BY id LIMIT 1",
                        [],
                        |row| row.get(0),
                    )
                    .unwrap();
                let has_cov: i64 = db
                    .conn()
                    .query_row(
                        "SELECT COUNT(*) FROM coverage WHERE chart_id = ?1",
                        [&chart_id],
                        |row| row.get(0),
                    )
                    .unwrap();
                if has_cov == 0 {
                    db.conn()
                        .execute(
                            "INSERT INTO coverage \
                             (id, chart_id, insurance_plan_id, subscriber_person_id, \
                              subscriber_relationship, ordinal, effective_from) \
                             VALUES ('01COVBOOKW7050000000000001', ?1, ?2, ?3, 'self', 'primary', '2020-01-01')",
                            [&chart_id, &plan_id, &person_id],
                        )
                        .unwrap();
                }
                let crown_code_id: String = db
                    .conn()
                    .query_row(
                        "SELECT id FROM procedurecode WHERE code = 'DEMO-CRN'",
                        [],
                        |row| row.get(0),
                    )
                    .unwrap();
                let crown_fee: i64 = db
                    .conn()
                    .query_row(
                        "SELECT f.amount_cents FROM fee f \
                         JOIN practice p ON p.default_fee_schedule_id = f.fee_schedule_id \
                         WHERE f.procedure_code_id = ?1 AND f.office_id IS NULL \
                         ORDER BY f.effective_from DESC LIMIT 1",
                        [&crown_code_id],
                        |row| row.get(0),
                    )
                    .unwrap();
                let version_id = plans::save_plan_version(
                    db,
                    &CommandRequest {
                        user_id: "01JD0000000000000000000012",
                        idempotency_key: "w705-api-plan",
                        request_hash: "w705-api-plan",
                    },
                    &PlanVersion {
                        plan: PlanTarget::NewPlan {
                            chart_id: &chart_id,
                        },
                        label: "Large crown case",
                        items: &[PlannedItem {
                            procedure_code_id: &crown_code_id,
                            phase: 1,
                            target: Some(AnatomicalTargetInput {
                                numbering_system: Some("universal"),
                                tooth: Some("14"),
                                surfaces: None,
                                region_kind: None,
                                region: None,
                            }),
                            material: None,
                            alloy: None,
                        }],
                    },
                )
                .unwrap()
                .version_id;
                let item_id: String = db
                    .conn()
                    .query_row(
                        "SELECT id FROM treatment_plan_item WHERE version_id = ?1",
                        [&version_id],
                        |row| row.get(0),
                    )
                    .unwrap();
                (item_id, crown_fee)
            }
        })
        .await
        .unwrap();

    let payload = |key: &str, target_patient: &str, override_reason: Option<&str>| {
        let mut body = json!({
            "idempotency_key": key,
            "patient_id": target_patient,
            "office_id": DEMO_OFFICE_ID,
            "appointment_type_id": CROWN_TYPE,
            "starts_local": format!("{OPEN_DAY}T09:00:00"),
            "minutes": VISIT_MINUTES,
            "operatory_id": CHAIR,
            "provider_id": DENTIST,
            "exam_dentist_id": null,
            "plan_item_ids": [plan_item_id],
        });
        if let Some(reason) = override_reason {
            body["predetermination_override_reason"] = json!(reason);
        }
        body
    };

    let fd_blocked = post_book(
        &app,
        &front_desk_cookie,
        payload("fd-block", &patient_id, None),
    )
    .await;
    assert_eq!(
        fd_blocked.status,
        StatusCode::CONFLICT,
        "{}",
        fd_blocked.json()
    );
    assert_eq!(fd_blocked.json()["error"], "predetermination_required");
    assert_eq!(fd_blocked.json()["planned_total_cents"], coverage_plan_fee);
    assert_eq!(fd_blocked.json()["threshold_cents"], 50_000);
    assert_eq!(fd_blocked.json()["overridable"], false);

    let fd_forbid_known = post_book(
        &app,
        &front_desk_cookie,
        payload(
            "fd-forbid-1",
            &patient_id,
            Some("Front desk trying to override"),
        ),
    )
    .await;
    let fd_forbid_unknown = post_book(
        &app,
        &front_desk_cookie,
        payload(
            "fd-forbid-2",
            "01JD00000000000000000099ZZ",
            Some("Front desk trying to override"),
        ),
    )
    .await;
    assert_eq!(fd_forbid_known.status, StatusCode::FORBIDDEN);
    assert_eq!(fd_forbid_unknown.status, StatusCode::FORBIDDEN);
    assert_eq!(fd_forbid_known.body, fd_forbid_unknown.body);

    let om_blocked = post_book(
        &app,
        &manager_cookie,
        payload("om-block", &patient_id, None),
    )
    .await;
    assert_eq!(
        om_blocked.status,
        StatusCode::CONFLICT,
        "{}",
        om_blocked.json()
    );
    assert_eq!(om_blocked.json()["error"], "predetermination_required");
    assert_eq!(om_blocked.json()["overridable"], true);

    let om_short = post_book(
        &app,
        &manager_cookie,
        payload("om-short", &patient_id, Some("too short")),
    )
    .await;
    assert_eq!(om_short.status, StatusCode::CONFLICT, "{}", om_short.json());
    assert_eq!(om_short.json()["error"], "reason_too_short");

    let reason = "Patient signed cash deposit waiver before insurance response";
    let om_ok = post_book(
        &app,
        &manager_cookie,
        payload("om-override", &patient_id, Some(reason)),
    )
    .await;
    assert_eq!(om_ok.status, StatusCode::OK, "{}", om_ok.json());

    let exceptions = send(
        &app,
        get(
            "/api/reports/predeterminations?group_by=exceptions",
            Some(&manager_cookie),
        ),
    )
    .await;
    assert_eq!(exceptions.status, StatusCode::OK, "{}", exceptions.json());
    let report = exceptions.json();
    assert_eq!(report["name"], "predeterminations");
    assert_eq!(
        report["filters"],
        json!([{ "name": "group_by", "value": "exceptions", "label": "Exceptions" }])
    );
    let rows = report["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["patient_id"], patient_id);
    assert_eq!(rows[0]["cells"][2], coverage_plan_fee);
    assert_eq!(rows[0]["cells"][3], 50_000);
    assert_eq!(rows[0]["cells"][4], reason);
    assert_eq!(
        report["totals"],
        json!([null, null, coverage_plan_fee, null, null, null])
    );

    let bad_group = send(
        &app,
        get(
            "/api/reports/predeterminations?group_by=invalid",
            Some(&manager_cookie),
        ),
    )
    .await;
    assert_eq!(bad_group.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn cross_office_provider_conflict_returns_409_and_enforces_travel_override_policy() {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);

    let (north_office, north_chair, patient_a, patient_b): (String, String, String, String) = store
        .call(|db| {
            let owner = prakari::users::owner_user_id(db).unwrap().unwrap();
            let bldg = prakari::organization::create_building(
                db,
                &CommandRequest {
                    user_id: &owner,
                    idempotency_key: "co-bldg",
                    request_hash: "co-bldg",
                },
                &prakari::organization::NewBuilding {
                    street: "200 North Ave",
                    city: "Chicago",
                    region: "IL",
                    postal_code: "60602",
                    timezone: "America/Chicago",
                },
            )
            .unwrap();
            let north = prakari::organization::create_office(
                db,
                &CommandRequest {
                    user_id: &owner,
                    idempotency_key: "co-office",
                    request_hash: "co-office",
                },
                &prakari::organization::NewOffice {
                    practice_id: DEMO_PRACTICE_ID,
                    building_id: &bldg,
                    name: "Cedar Ridge North",
                    sales_tax_bp: 0,
                },
            )
            .unwrap();
            let north_chair = "01JD0000000000000000000099".to_string();
            db.conn()
                .execute(
                    "INSERT INTO operatory (id, office_id, name, kind) VALUES (?1, ?2, 'North Chair 1', 'chair')",
                    [north_chair.as_str(), north.as_str()],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO provider_office (provider_id, office_id, effective_from) \
                     VALUES (?1, ?2, '2020-01-01')",
                    [DENTIST, north.as_str()],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO availability_rule (office_id, weekday, start_time, end_time, effective_from, repeat_weeks) \
                     VALUES (?1, 1, '08:00', '17:00', '2020-01-01', 1)",
                    [north.as_str()],
                )
                .unwrap();
            prakari::organization::set_office_billing_config(
                db,
                &CommandRequest {
                    user_id: &owner,
                    idempotency_key: "co-travel-north",
                    request_hash: "co-travel-north",
                },
                &north,
                &prakari::organization::OfficeBillingConfig {
                    billing_npi: Some("2222222222"),
                    tax_id: Some("22-2222222"),
                    default_fee_schedule_id: None,
                    require_inter_office_travel_minutes: Some(30),
                },
            )
            .unwrap();
            let mut stmt = db
                .conn()
                .prepare("SELECT id FROM patient WHERE record_state = 'active' ORDER BY id LIMIT 2")
                .unwrap();
            let patients: Vec<String> = stmt
                .query_map([], |row| row.get(0))
                .unwrap()
                .map(|r| r.unwrap())
                .collect();
            (north, north_chair, patients[0].clone(), patients[1].clone())
        })
        .await
        .unwrap();

    let sign_in = send(
        &app,
        post_json("/api/session", None, json!({ "user_id": DEMO_USER_ID })),
    )
    .await;
    assert_eq!(sign_in.status, StatusCode::OK);
    let cookie = sign_in.session_pair();

    let north_ok = post_book(
        &app,
        &cookie,
        json!({
            "idempotency_key": "co-book-north",
            "patient_id": patient_a,
            "office_id": north_office,
            "appointment_type_id": CROWN_TYPE,
            "starts_local": format!("{OPEN_DAY}T09:00:00"),
            "minutes": 60,
            "operatory_id": north_chair,
            "provider_id": DENTIST,
            "exam_dentist_id": null
        }),
    )
    .await;
    assert_eq!(north_ok.status, StatusCode::OK, "{}", north_ok.json());

    let main_refused = post_book(
        &app,
        &cookie,
        json!({
            "idempotency_key": "co-book-main-refused",
            "patient_id": patient_b,
            "office_id": DEMO_OFFICE_ID,
            "appointment_type_id": CROWN_TYPE,
            "starts_local": format!("{OPEN_DAY}T10:15:00"),
            "minutes": 60,
            "operatory_id": CHAIR,
            "provider_id": DENTIST,
            "exam_dentist_id": null,
            "double_booking_override": "Trying to bypass travel time"
        }),
    )
    .await;
    assert_eq!(
        main_refused.status,
        StatusCode::CONFLICT,
        "{}",
        main_refused.json()
    );
    let body = main_refused.json();
    assert_eq!(body["error"], "provider_booked_at_other_office");
    assert_eq!(body["override_allowed"], false);
    assert_eq!(body["other_office_id"], north_office);
    assert_eq!(body["other_office_name"], "Cedar Ridge North");
    assert_eq!(body["travel_minutes"], 30);
    assert_eq!(body["travel_required"], true);

    let north_for_clear = north_office.clone();
    store
        .call(move |db| {
            let owner = prakari::users::owner_user_id(db).unwrap().unwrap();
            prakari::organization::set_office_billing_config(
                db,
                &CommandRequest {
                    user_id: &owner,
                    idempotency_key: "co-clear-travel-north",
                    request_hash: "co-clear-travel-north",
                },
                &north_for_clear,
                &prakari::organization::OfficeBillingConfig {
                    billing_npi: Some("2222222222"),
                    tax_id: Some("22-2222222"),
                    default_fee_schedule_id: None,
                    require_inter_office_travel_minutes: None,
                },
            )
            .unwrap();
        })
        .await
        .unwrap();

    let main_overridable = post_book(
        &app,
        &cookie,
        json!({
            "idempotency_key": "co-book-main-warn",
            "patient_id": patient_b,
            "office_id": DEMO_OFFICE_ID,
            "appointment_type_id": CROWN_TYPE,
            "starts_local": format!("{OPEN_DAY}T09:15:00"),
            "minutes": 30,
            "operatory_id": CHAIR,
            "provider_id": DENTIST,
            "exam_dentist_id": null
        }),
    )
    .await;
    assert_eq!(main_overridable.status, StatusCode::CONFLICT);
    assert_eq!(
        main_overridable.json()["error"],
        "provider_booked_at_other_office"
    );
    assert_eq!(main_overridable.json()["override_allowed"], true);
    assert_eq!(main_overridable.json()["travel_required"], false);

    let main_overridden = post_book(
        &app,
        &cookie,
        json!({
            "idempotency_key": "co-book-main-override-ok",
            "patient_id": patient_b,
            "office_id": DEMO_OFFICE_ID,
            "appointment_type_id": CROWN_TYPE,
            "starts_local": format!("{OPEN_DAY}T09:15:00"),
            "minutes": 30,
            "operatory_id": CHAIR,
            "provider_id": DENTIST,
            "exam_dentist_id": null,
            "double_booking_override": "No travel policy; doctor confirmed"
        }),
    )
    .await;
    assert_eq!(
        main_overridden.status,
        StatusCode::OK,
        "{}",
        main_overridden.json()
    );
}
