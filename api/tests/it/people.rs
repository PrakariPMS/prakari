use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use api::app::{AppState, Mode, router};
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use chrono::{FixedOffset, TimeZone};
use prakari::commands::{CommandRequest, Reader};
use prakari::dates::parse_date;
use prakari::db::{Clock, Db};
use prakari::documents::{self, DocumentKind, NewDocument};
use prakari::local_time::LocalRange;
use prakari::notes::{self, NewRevision, RevisionDetails};
use prakari::patients::{self, NewPatient, NewPerson};
use prakari::schedule::{self, NewAppointment};
use serde_json::Value;
use tower::ServiceExt;

const PRACTICE: &str = "01JA0000000000000000000001";
const BUILDING: &str = "01JA0000000000000000000002";
const OFFICE: &str = "01JA0000000000000000000003";
const DESK: &str = "01JA0000000000000000000010";
const TECHNICIAN: &str = "01JA0000000000000000000011";
const GLASS_ONLY: &str = "01JA0000000000000000000012";
const BILLING: &str = "01JA0000000000000000000014";
const RECORDER: &str = "01JA0000000000000000000015";
const NOTE_WORD: &str = "xylophonebridge";
const FILE_WORD: &str = "quartzfoldername";
const FILE_NAME: &str = "quartzfoldername.txt";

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
        self.set_cookie
            .as_deref()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string()
    }
}

struct Office {
    app: Router,
    store: Store,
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

fn sign_in(user_id: &str) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri("/api/session")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(format!(r#"{{"user_id":"{user_id}"}}"#)))
        .unwrap()
}

fn search_clock() -> Clock {
    Clock::Fixed(
        FixedOffset::west_opt(6 * 3600)
            .unwrap()
            .with_ymd_and_hms(2026, 11, 3, 20, 0, 0)
            .unwrap(),
    )
}

fn command<'a>(key: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id: DESK,
        idempotency_key: key,
        request_hash: key,
    }
}

fn assign(db: &Db, user_id: &str, template_key: &str) {
    db.conn()
        .execute(
            "INSERT INTO user_role (id, user_id, role_id, effective_from) \
             SELECT '01JA' || hex(randomblob(11)), ?1, id, '2020-01-01' FROM role WHERE template_key = ?2",
            (user_id, template_key),
        )
        .unwrap();
}

fn install(db: &Db) {
    db.conn()
        .execute(
            "INSERT INTO practice (id, name, timezone) VALUES (?1, 'Main Street Dental', 'America/Denver')",
            [PRACTICE],
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO building (id, street, city, region, postal_code, timezone) \
             VALUES (?1, '1 Main Street', 'Denver', 'CO', '80202', 'America/Denver')",
            [BUILDING],
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO office (id, practice_id, building_id, name) VALUES (?1, ?2, ?3, 'Office')",
            (OFFICE, PRACTICE, BUILDING),
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO user (id, name) VALUES (?1, 'Front Desk')",
            [DESK],
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO user (id, name) VALUES (?1, 'Technical Support')",
            [TECHNICIAN],
        )
        .unwrap();
    assign(db, DESK, "fd");
    assign(db, TECHNICIAN, "it");
}

async fn office() -> Office {
    let store = Store::spawn(Db::create_prakari_in_memory(search_clock()).unwrap());
    store.call(install).await.unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    Office { app, store }
}

async fn cookie(app: &Router, user_id: &str) -> String {
    let reply = send(app, sign_in(user_id)).await;
    assert_eq!(reply.status, StatusCode::OK);
    reply.session_pair()
}

async fn add_patient(
    store: &Store,
    key: &str,
    first_name: &str,
    last_name: &str,
    birth_date: Option<&str>,
) -> (String, String) {
    let key = key.to_string();
    let first_name = first_name.to_string();
    let last_name = last_name.to_string();
    let birth_date = birth_date.map(str::to_string);
    store
        .call(move |db| {
            let person_id = patients::create_person(
                db,
                &command(&format!("{key}-person")),
                &NewPerson {
                    first_name: &first_name,
                    last_name: &last_name,
                    birth_date: birth_date.as_deref().map(|text| parse_date(text).unwrap()),
                    mobile_phone: None,
                    email: None,
                },
            )
            .unwrap();
            let patient_id = patients::create_patient(
                db,
                &command(&format!("{key}-patient")),
                &NewPatient {
                    person_id: &person_id,
                    practice_id: PRACTICE,
                    home_office_id: OFFICE,
                },
            )
            .unwrap();
            (patient_id, person_id)
        })
        .await
        .unwrap()
}

async fn set_chart_number(store: &Store, patient_id: &str, chart_number: &str) {
    let patient_id = patient_id.to_string();
    let chart_number = chart_number.to_string();
    store
        .call(move |db| {
            db.conn()
                .execute(
                    "INSERT INTO external_identifier (source, entity_type, raw_value, target_id) \
                     VALUES ('practice', 'chart_number', ?1, ?2)",
                    (&chart_number, &patient_id),
                )
                .unwrap();
        })
        .await
        .unwrap();
}

async fn book_visit(
    store: &Store,
    key: &str,
    patient_id: &str,
    starts: &str,
    ends: &str,
) -> String {
    let key = key.to_string();
    let patient_id = patient_id.to_string();
    let starts = starts.to_string();
    let ends = ends.to_string();
    store
        .call(move |db| {
            schedule::book_appointment(
                db,
                &command(&key),
                &NewAppointment {
                    patient_id: &patient_id,
                    office_id: OFFICE,
                    visit: LocalRange {
                        starts_local: Some(&starts),
                        ends_local: Some(&ends),
                        start_utc_offset: None,
                        end_utc_offset: None,
                    },
                    operatory: None,
                    dentist: None,
                    hygienist: None,
                    appointment_type_id: None,
                },
            )
            .unwrap()
            .appointment_id
        })
        .await
        .unwrap()
}

async fn cancel(store: &Store, key: &str, appointment_id: &str) {
    let key = key.to_string();
    let appointment_id = appointment_id.to_string();
    store
        .call(move |db| {
            schedule::cancel_appointment(db, &command(&key), &appointment_id).unwrap();
        })
        .await
        .unwrap();
}

async fn no_show(store: &Store, key: &str, appointment_id: &str) {
    let key = key.to_string();
    let appointment_id = appointment_id.to_string();
    store
        .call(move |db| {
            schedule::mark_no_show(db, &command(&key), &appointment_id).unwrap();
        })
        .await
        .unwrap();
}

async fn read_audits(
    store: &Store,
    user_id: &str,
) -> Vec<(String, Option<String>, String, String, Option<String>)> {
    let user_id = user_id.to_string();
    store
        .call(move |db| {
            let mut statement = db
                .conn()
                .prepare(
                    "SELECT outcome, permission, target_table, target_id, patient_id \
                     FROM audit_event WHERE user_id = ?1 AND action = 'search_people' ORDER BY position",
                )
                .unwrap();
            statement
                .query_map([&user_id], |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                    ))
                })
                .unwrap()
                .map(Result::unwrap)
                .collect()
        })
        .await
        .unwrap()
}

fn people_path(query: &str) -> String {
    if query.is_empty() {
        "/api/people".to_string()
    } else {
        format!("/api/people?{query}")
    }
}

#[tokio::test]
async fn people_route_matches_a_name_and_a_chart_number() {
    let office = office().await;
    let desk = cookie(&office.app, DESK).await;
    let (mara_id, mara_person) =
        add_patient(&office.store, "mara", "Mara", "Quint", Some("1990-12-10")).await;
    let (owen_id, owen_person) = add_patient(&office.store, "owen", "Owen", "Blake", None).await;
    set_chart_number(&office.store, &owen_id, "ZX-9").await;
    let by_name = send(
        &office.app,
        get(&people_path("q=%20mara%20qu"), Some(&desk)),
    )
    .await;
    assert_eq!(by_name.status, StatusCode::OK);
    let name_row = &by_name.json()[0];
    assert_eq!(by_name.json().as_array().unwrap().len(), 1);
    assert_eq!(name_row["person_id"], mara_person);
    assert_eq!(name_row["patient_id"], mara_id);
    assert_eq!(name_row["display_name"], "Mara Quint");
    assert!(
        name_row["chart_id"]
            .as_str()
            .is_some_and(|id| !id.is_empty())
    );
    assert_eq!(name_row["chart_number"], Value::Null);
    assert_eq!(name_row["birth_date"], "1990-12-10");
    assert_eq!(name_row["next_visit"], Value::Null);
    let by_chart = send(&office.app, get(&people_path("q=zx-9"), Some(&desk))).await;
    assert_eq!(by_chart.status, StatusCode::OK);
    let chart_row = &by_chart.json()[0];
    assert_eq!(by_chart.json().as_array().unwrap().len(), 1);
    assert_eq!(chart_row["person_id"], owen_person);
    assert_eq!(chart_row["patient_id"], owen_id);
    assert_eq!(chart_row["display_name"], "Owen Blake");
    assert!(
        chart_row["chart_id"]
            .as_str()
            .is_some_and(|id| !id.is_empty())
    );
    assert_eq!(chart_row["chart_number"], "ZX-9");
    assert_eq!(chart_row["birth_date"], Value::Null);
}

#[tokio::test]
async fn people_route_next_visit_is_the_earliest_open_future_visit() {
    let office = office().await;
    let desk = cookie(&office.app, DESK).await;
    let (patient_id, person_id) = add_patient(&office.store, "ivy", "Ivy", "Next", None).await;
    book_visit(
        &office.store,
        "past",
        &patient_id,
        "2026-11-03T08:00:00",
        "2026-11-03T09:00:00",
    )
    .await;
    let skipped_show = book_visit(
        &office.store,
        "no-show",
        &patient_id,
        "2026-11-03T22:00:00",
        "2026-11-03T23:00:00",
    )
    .await;
    let skipped_cancel = book_visit(
        &office.store,
        "cancelled",
        &patient_id,
        "2026-11-05T09:00:00",
        "2026-11-05T10:00:00",
    )
    .await;
    let chosen = book_visit(
        &office.store,
        "chosen",
        &patient_id,
        "2026-11-06T09:00:00",
        "2026-11-06T10:00:00",
    )
    .await;
    book_visit(
        &office.store,
        "later",
        &patient_id,
        "2026-11-10T09:00:00",
        "2026-11-10T10:00:00",
    )
    .await;
    no_show(&office.store, "mark-no-show", &skipped_show).await;
    cancel(&office.store, "cancel-visit", &skipped_cancel).await;
    let reply = send(&office.app, get(&people_path("q=ivy"), Some(&desk))).await;
    assert_eq!(reply.status, StatusCode::OK);
    let row = &reply.json()[0];
    assert_eq!(row["person_id"], person_id);
    assert_eq!(row["patient_id"], patient_id);
    assert_eq!(row["next_visit"]["appointment_id"], chosen);
    assert_eq!(row["next_visit"]["office_id"], OFFICE);
    assert_eq!(row["next_visit"]["date"], "2026-11-06");
    assert_eq!(row["next_visit"]["starts_local"], "2026-11-06T09:00:00");
}

#[tokio::test]
async fn people_route_next_visit_is_null_when_the_visit_is_past_closed_or_missing() {
    let office = office().await;
    let desk = cookie(&office.app, DESK).await;
    let (past_id, _) = add_patient(&office.store, "pam", "Pam", "Quiet", None).await;
    book_visit(
        &office.store,
        "past",
        &past_id,
        "2026-11-03T08:00:00",
        "2026-11-03T09:00:00",
    )
    .await;
    let (cancelled_id, _) = add_patient(&office.store, "quinn", "Quinn", "Quiet", None).await;
    let cancelled = book_visit(
        &office.store,
        "cancelled",
        &cancelled_id,
        "2026-11-10T09:00:00",
        "2026-11-10T10:00:00",
    )
    .await;
    cancel(&office.store, "cancel-quiet", &cancelled).await;
    let (no_show_id, _) = add_patient(&office.store, "ned", "Ned", "Quiet", None).await;
    let missed = book_visit(
        &office.store,
        "no-show",
        &no_show_id,
        "2026-11-03T22:00:00",
        "2026-11-03T23:00:00",
    )
    .await;
    no_show(&office.store, "no-show-quiet", &missed).await;
    add_patient(&office.store, "una", "Una", "Quiet", None).await;
    let reply = send(&office.app, get(&people_path("q=quiet"), Some(&desk))).await;
    assert_eq!(reply.status, StatusCode::OK);
    let rows = reply.json();
    assert_eq!(rows.as_array().unwrap().len(), 4);
    assert!(
        rows.as_array()
            .unwrap()
            .iter()
            .all(|row| row["next_visit"].is_null())
    );
}

#[tokio::test]
async fn people_route_without_patient_view_is_forbidden_and_the_denial_is_audited() {
    let office = office().await;
    add_patient(&office.store, "mara", "Mara", "Quint", None).await;
    let technician = cookie(&office.app, TECHNICIAN).await;
    let reply = send(&office.app, get(&people_path("q=mara"), Some(&technician))).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.json()["error"], "forbidden");
    assert_eq!(
        read_audits(&office.store, TECHNICIAN).await,
        vec![(
            "denied".to_string(),
            Some("patient.view".to_string()),
            "query".to_string(),
            "search_people".to_string(),
            None,
        )]
    );
}

#[tokio::test]
async fn people_route_rejects_an_empty_or_blank_query() {
    let office = office().await;
    let desk = cookie(&office.app, DESK).await;
    add_patient(&office.store, "mara", "Mara", "Quint", None).await;
    for path in [
        "/api/people",
        "/api/people?q=",
        "/api/people?q=%20%20",
        "/api/people?q=mara&limit=0",
    ] {
        let reply = send(&office.app, get(path, Some(&desk))).await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{path}");
        assert_eq!(reply.json()["error"], "invalid_query");
    }
    assert!(read_audits(&office.store, DESK).await.is_empty());
}

#[tokio::test]
async fn people_route_read_audits_each_returned_patient() {
    let office = office().await;
    let desk = cookie(&office.app, DESK).await;
    let (ada_id, ada_person) = add_patient(&office.store, "ada", "Ada", "Shared", None).await;
    let (grace_id, grace_person) =
        add_patient(&office.store, "grace", "Grace", "Shared", None).await;
    let reply = send(&office.app, get(&people_path("q=shared"), Some(&desk))).await;
    assert_eq!(reply.status, StatusCode::OK);
    let rows = reply.json();
    assert_eq!(rows[0]["patient_id"], ada_id);
    assert_eq!(rows[0]["person_id"], ada_person);
    assert_eq!(rows[1]["patient_id"], grace_id);
    assert_eq!(rows[1]["person_id"], grace_person);
    assert_eq!(
        read_audits(&office.store, DESK).await,
        vec![
            (
                "success".to_string(),
                None,
                "person".to_string(),
                ada_person,
                Some(ada_id),
            ),
            (
                "success".to_string(),
                None,
                "person".to_string(),
                grace_person,
                Some(grace_id),
            ),
        ]
    );
}

#[tokio::test]
async fn people_route_honors_limit_and_defaults_when_it_is_omitted() {
    let office = office().await;
    let desk = cookie(&office.app, DESK).await;
    for (key, first) in [("amy", "Amy"), ("bea", "Bea"), ("cora", "Cora")] {
        add_patient(&office.store, key, first, "Capped", None).await;
    }
    let limited = send(
        &office.app,
        get(&people_path("q=capped&limit=2"), Some(&desk)),
    )
    .await;
    assert_eq!(limited.status, StatusCode::OK);
    let limited_body = limited.json();
    let names: Vec<&str> = limited_body
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["display_name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Amy Capped", "Bea Capped"]);
    let omitted = send(&office.app, get(&people_path("q=capped"), Some(&desk))).await;
    assert_eq!(omitted.status, StatusCode::OK);
    assert_eq!(omitted.json().as_array().unwrap().len(), 3);
}

fn patient_path(patient_id: &str) -> String {
    format!("/api/patients/{patient_id}")
}

#[tokio::test]
async fn patient_route_reads_a_patient_by_id_for_a_user_without_chart_view() {
    let office = office().await;
    let (patient_id, _) = add_patient(&office.store, "mara", "Mara", "Quint", None).await;
    let (other_patient, _) = add_patient(&office.store, "owen", "Owen", "Blake", None).await;
    set_chart_number(&office.store, &other_patient, "AA-1").await;
    set_chart_number(&office.store, &patient_id, "ZX-9").await;
    let desk = cookie(&office.app, DESK).await;
    let reply = send(&office.app, get(&patient_path(&patient_id), Some(&desk))).await;
    assert_eq!(reply.status, StatusCode::OK);
    let chart_id: String = office
        .store
        .call({
            let patient_id = patient_id.clone();
            move |db| {
                db.conn()
                    .query_row(
                        "SELECT id FROM chart WHERE patient_id = ?1 AND role = 'office'",
                        [patient_id],
                        |row| row.get(0),
                    )
                    .unwrap()
            }
        })
        .await
        .unwrap();
    assert_eq!(
        reply.json(),
        serde_json::json!({
            "patient_id": patient_id,
            "display_name": "Mara Quint",
            "birth_date": serde_json::Value::Null,
            "chart_number": "ZX-9",
            "home_office_id": OFFICE,
            "chart_id": chart_id,
            "merged_into_patient_id": serde_json::Value::Null,
            "merged_into_display_name": serde_json::Value::Null,
        })
    );
}

#[tokio::test]
async fn patient_route_without_patient_view_is_forbidden_and_names_no_one() {
    let office = office().await;
    let (patient_id, _) = add_patient(&office.store, "mara", "Mara", "Quint", None).await;
    let technician = cookie(&office.app, TECHNICIAN).await;
    let reply = send(
        &office.app,
        get(&patient_path(&patient_id), Some(&technician)),
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.json()["error"], "forbidden");
    assert!(!String::from_utf8_lossy(&reply.body).contains("Mara"));
}

#[tokio::test]
async fn patient_route_without_patient_view_answers_forbidden_for_an_unknown_or_malformed_id() {
    let office = office().await;
    let (patient_id, _) = add_patient(&office.store, "mara", "Mara", "Quint", None).await;
    let technician = cookie(&office.app, TECHNICIAN).await;
    for id in [patient_id.as_str(), "01JA0000000000000000000999", "x"] {
        let reply = send(&office.app, get(&patient_path(id), Some(&technician))).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN);
        assert_eq!(reply.json(), serde_json::json!({ "error": "forbidden" }));
    }
    let denied: Vec<(String, Option<String>)> = office
        .store
        .call(|db| {
            db.conn()
                .prepare(
                    "SELECT outcome, patient_id FROM audit_event \
                     WHERE user_id = ?1 AND action = 'patient_by_id' ORDER BY position",
                )
                .unwrap()
                .query_map([TECHNICIAN], |row| Ok((row.get(0)?, row.get(1)?)))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        })
        .await
        .unwrap();
    assert_eq!(
        denied,
        vec![
            ("denied".to_string(), Some(patient_id)),
            ("denied".to_string(), None),
            ("denied".to_string(), None),
        ]
    );
}

#[tokio::test]
async fn an_open_break_glass_window_lets_a_user_without_patient_view_read_that_patient_only() {
    let office = office().await;
    let (patient_id, _) = add_patient(&office.store, "mara", "Mara", "Quint", None).await;
    let (other_patient, _) = add_patient(&office.store, "owen", "Owen", "Blake", None).await;
    office
        .store
        .call(|db| {
            db.conn()
                .execute(
                    "INSERT INTO user (id, name) VALUES (?1, 'Glass Only')",
                    [GLASS_ONLY],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO role (id, name) VALUES ('glass-only', 'Glass Only')",
                    [],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO role_permission (role_id, permission) \
                     VALUES ('glass-only', 'breakglass.use')",
                    [],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO user_role (id, user_id, role_id, effective_from) \
                     VALUES ('01JA00000000000000000000R1', ?1, 'glass-only', '2020-01-01')",
                    [GLASS_ONLY],
                )
                .unwrap();
        })
        .await
        .unwrap();
    let glass = cookie(&office.app, GLASS_ONLY).await;
    let blocked = send(&office.app, get(&patient_path(&patient_id), Some(&glass))).await;
    assert_eq!(blocked.status, StatusCode::FORBIDDEN);
    office
        .store
        .call({
            let patient_id = patient_id.clone();
            move |db| {
                prakari::breakglass::open_breakglass(
                    db,
                    &CommandRequest {
                        user_id: GLASS_ONLY,
                        idempotency_key: "glass",
                        request_hash: "glass",
                    },
                    &prakari::breakglass::NewBreakglassUse {
                        patient_id: &patient_id,
                        reason_code: "patient_on_phone",
                        note: "patient called about tomorrow's visit",
                    },
                )
                .unwrap()
            }
        })
        .await
        .unwrap();
    let opened = send(&office.app, get(&patient_path(&patient_id), Some(&glass))).await;
    assert_eq!(opened.status, StatusCode::OK);
    assert_eq!(opened.json()["display_name"], "Mara Quint");
    let other = send(
        &office.app,
        get(&patient_path(&other_patient), Some(&glass)),
    )
    .await;
    assert_eq!(other.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn patient_route_is_not_found_for_an_entered_in_error_person_with_an_active_patient() {
    let office = office().await;
    let (patient_id, person_id) =
        add_patient(&office.store, "hidden", "Hidden", "Person", None).await;
    office
        .store
        .call(move |db| {
            db.conn()
                .execute(
                    "UPDATE person SET record_state = 'entered_in_error' WHERE id = ?1",
                    [person_id],
                )
                .unwrap();
        })
        .await
        .unwrap();
    let desk = cookie(&office.app, DESK).await;
    let reply = send(&office.app, get(&patient_path(&patient_id), Some(&desk))).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(reply.json()["error"], "not_found");
}

#[tokio::test]
async fn patient_route_is_not_found_for_an_unknown_or_entered_in_error_patient() {
    let office = office().await;
    let (hidden, _) = add_patient(&office.store, "hidden", "Hidden", "Patient", None).await;
    office
        .store
        .call({
            let hidden = hidden.clone();
            move |db| {
                db.conn()
                    .execute(
                        "UPDATE patient SET record_state = 'entered_in_error' WHERE id = ?1",
                        [hidden],
                    )
                    .unwrap();
            }
        })
        .await
        .unwrap();
    let desk = cookie(&office.app, DESK).await;
    for patient_id in [hidden.as_str(), "01JA0000000000000000000999"] {
        let reply = send(&office.app, get(&patient_path(patient_id), Some(&desk))).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND);
        assert_eq!(reply.json()["error"], "not_found");
    }
}

const DEMO_OWNER: &str = "01JD0000000000000000000013";
const DEMO_OUTSIDE_ACCOUNTANT: &str = "01JD0000000000000000000021";
const DEMO_FRONT_DESK: &str = "01JD0000000000000000000016";
const DEMO_OFFICE: &str = "01JD0000000000000000000003";

async fn demo_search_row(app: &Router, cookie: &str, query: &str) -> Value {
    let reply = send(app, get(&people_path(&format!("q={query}")), Some(cookie))).await;
    assert_eq!(reply.status, StatusCode::OK);
    let rows = reply.json();
    assert_eq!(rows.as_array().unwrap().len(), 1);
    rows[0].clone()
}

#[tokio::test]
async fn people_route_withholds_a_seeded_visit_from_outside_accountant_and_shows_it_to_front_desk_and_owner()
 {
    let store = api::startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store, Mode::Demo), None);
    let accountant = cookie(&app, DEMO_OUTSIDE_ACCOUNTANT).await;
    let owner = cookie(&app, DEMO_OWNER).await;
    let desk = cookie(&app, DEMO_FRONT_DESK).await;
    let seen = demo_search_row(&app, &desk, "Marchetti").await;
    let owner_seen = demo_search_row(&app, &owner, "Marchetti").await;
    let withheld = demo_search_row(&app, &accountant, "Marchetti").await;
    assert!(seen["next_visit"]["appointment_id"].as_str().is_some());
    assert_eq!(seen["next_visit"]["office_id"], DEMO_OFFICE);
    assert_eq!(seen["next_visit_withheld"], false);
    assert_eq!(owner_seen, seen);
    assert_eq!(
        withheld,
        serde_json::json!({
            "person_id": seen["person_id"],
            "patient_id": seen["patient_id"],
            "chart_id": seen["chart_id"],
            "display_name": "Tobias Marchetti",
            "chart_number": "C-1017",
            "birth_date": seen["birth_date"],
            "next_visit": null,
            "next_visit_withheld": true,
        })
    );
    assert_eq!(seen["display_name"], "Tobias Marchetti");
    assert_eq!(seen["chart_number"], "C-1017");
}

#[tokio::test]
async fn people_route_says_a_patient_with_no_visit_has_none_to_a_reader_who_holds_schedule_view() {
    let store = api::startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store, Mode::Demo), None);
    let accountant = cookie(&app, DEMO_OUTSIDE_ACCOUNTANT).await;
    let owner = cookie(&app, DEMO_OWNER).await;
    let desk = cookie(&app, DEMO_FRONT_DESK).await;
    let seen = demo_search_row(&app, &desk, "Brandvold").await;
    assert_eq!(seen["next_visit"], Value::Null);
    assert_eq!(seen["next_visit_withheld"], false);
    let owner_seen = demo_search_row(&app, &owner, "Brandvold").await;
    assert_eq!(owner_seen["next_visit"], Value::Null);
    assert_eq!(owner_seen["next_visit_withheld"], false);
    let withheld = demo_search_row(&app, &accountant, "Brandvold").await;
    assert_eq!(withheld["next_visit"], Value::Null);
    assert_eq!(withheld["next_visit_withheld"], true);
}

static NEXT_CLINICAL_SHARE: AtomicUsize = AtomicUsize::new(0);

struct ClinicalShare {
    root: PathBuf,
}

impl ClinicalShare {
    fn new() -> ClinicalShare {
        let root = std::env::temp_dir().join(format!(
            "prakari-people-clinical-{}-{}",
            std::process::id(),
            NEXT_CLINICAL_SHARE.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir_all(&root).unwrap();
        ClinicalShare { root }
    }
}

impl Drop for ClinicalShare {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).unwrap();
    }
}

fn insert_role(db: &Db, id: &str, name: &str, template: &str) {
    db.conn()
        .execute("INSERT INTO user (id, name) VALUES (?1, ?2)", (id, name))
        .unwrap();
    assign(db, id, template);
}

fn recorder<'a>(key: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id: RECORDER,
        idempotency_key: key,
        request_hash: key,
    }
}

fn add_charted(db: &Db, key: &str, first: &str, last: &str) -> (String, String, String) {
    let person_id = patients::create_person(
        db,
        &command(&format!("{key}-person")),
        &NewPerson {
            first_name: first,
            last_name: last,
            birth_date: None,
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap();
    let patient_id = patients::create_patient(
        db,
        &command(&format!("{key}-patient")),
        &NewPatient {
            person_id: &person_id,
            practice_id: PRACTICE,
            home_office_id: OFFICE,
        },
    )
    .unwrap();
    let chart_id = db
        .conn()
        .query_row(
            "SELECT id FROM chart WHERE patient_id = ?1 AND role = 'office'",
            [&patient_id],
            |row| row.get(0),
        )
        .unwrap();
    (patient_id, person_id, chart_id)
}

async fn ok_body(app: &Router, cookie: &str, path: &str) -> Value {
    let reply = send(app, get(path, Some(cookie))).await;
    let body = reply.json();
    assert_eq!(reply.status, StatusCode::OK, "{path} {body}");
    body
}

#[tokio::test]
async fn a_billing_user_search_on_people_and_persons_returns_no_row_for_a_note_body_or_a_document_file_name_and_the_name_returns_the_row()
 {
    let share = ClinicalShare::new();
    let mut db = Db::create_prakari_in_memory(search_clock()).unwrap();
    db.set_share_root(share.root.clone());
    install(&db);
    insert_role(&db, BILLING, "Billing", "bil");
    insert_role(&db, RECORDER, "Dentist", "dds");
    let (nora_patient, nora_person, nora_chart) = add_charted(&db, "nora", "Nora", "Quill");
    let (owen_patient, owen_person, owen_chart) = add_charted(&db, "owen", "Owen", "Quill");
    let reader = Reader { user_id: RECORDER };
    notes::add_note_revision(
        &db,
        &recorder("nora-note"),
        &NewRevision::First {
            chart_id: &nora_chart,
            body: NOTE_WORD,
        },
        &RevisionDetails::default(),
    )
    .unwrap();
    let relative = format!("{nora_chart}/{FILE_NAME}");
    let path = share.root.join(&relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, b"stored-scan").unwrap();
    let document_id = documents::register_document(
        &db,
        &recorder("nora-file"),
        &NewDocument {
            chart_id: &nora_chart,
            relative_path: &relative,
            kind: DocumentKind::Radiograph,
            teeth: &[],
            procedure_id: None,
            provider_id: None,
            acquired_on: None,
        },
    )
    .unwrap();
    assert_eq!(
        notes::chart_notes(&db, &reader, &nora_chart).unwrap()[0].body,
        NOTE_WORD
    );
    assert!(
        notes::chart_notes(&db, &reader, &owen_chart)
            .unwrap()
            .is_empty()
    );
    let stored = documents::document_file(&db, &reader, &document_id).unwrap();
    assert_eq!(stored.file_name, FILE_NAME);
    assert_eq!(stored.bytes, b"stored-scan");
    assert!(
        documents::chart_documents(&db, &reader, &owen_chart)
            .unwrap()
            .is_empty()
    );
    for name in ["Nora Quill", "Owen Quill"] {
        assert!(!name.to_lowercase().contains(NOTE_WORD), "{name}");
        assert!(!name.to_lowercase().contains(FILE_WORD), "{name}");
    }
    let store = Store::spawn(db);
    let app = router(AppState::new(store, Mode::Demo), None);
    let billing = cookie(&app, BILLING).await;
    let nora_people = serde_json::json!([{
        "person_id": nora_person,
        "patient_id": nora_patient,
        "chart_id": nora_chart,
        "display_name": "Nora Quill",
        "chart_number": null,
        "birth_date": null,
        "next_visit": null,
        "next_visit_withheld": false,
    }]);
    let owen_people = serde_json::json!([{
        "person_id": owen_person,
        "patient_id": owen_patient,
        "chart_id": owen_chart,
        "display_name": "Owen Quill",
        "chart_number": null,
        "birth_date": null,
        "next_visit": null,
        "next_visit_withheld": false,
    }]);
    let nora_person_row = serde_json::json!([{
        "person_id": nora_person,
        "display_name": "Nora Quill",
        "birth_date": null,
        "patient_id": nora_patient,
    }]);
    let owen_person_row = serde_json::json!([{
        "person_id": owen_person,
        "display_name": "Owen Quill",
        "birth_date": null,
        "patient_id": owen_patient,
    }]);
    assert_eq!(
        ok_body(&app, &billing, &format!("/api/people?q={NOTE_WORD}")).await,
        serde_json::json!([])
    );
    assert_eq!(
        ok_body(&app, &billing, &format!("/api/people?q={FILE_WORD}")).await,
        serde_json::json!([])
    );
    assert_eq!(
        ok_body(&app, &billing, &format!("/api/persons?q={NOTE_WORD}")).await,
        serde_json::json!([])
    );
    assert_eq!(
        ok_body(&app, &billing, &format!("/api/persons?q={FILE_WORD}")).await,
        serde_json::json!([])
    );
    assert_eq!(
        ok_body(&app, &billing, "/api/people?q=Nora").await,
        nora_people
    );
    assert_eq!(
        ok_body(&app, &billing, "/api/persons?q=Nora").await,
        nora_person_row
    );
    assert_eq!(
        ok_body(&app, &billing, "/api/people?q=Owen").await,
        owen_people
    );
    assert_eq!(
        ok_body(&app, &billing, "/api/persons?q=Owen").await,
        owen_person_row
    );
}

#[tokio::test]
async fn patient_route_signed_out_is_unauthenticated() {
    let office = office().await;
    let (patient_id, _) = add_patient(&office.store, "mara", "Mara", "Quint", None).await;
    let reply = send(&office.app, get(&patient_path(&patient_id), None)).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert_eq!(reply.json()["error"], "unauthenticated");
}

fn post_json(path: &str, cookie: Option<&str>, body: Value) -> Request<Body> {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    builder
        .body(Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap()
}

#[tokio::test]
async fn patient_merge_routes_preview_merge_replay_redirect_enforce_permissions_and_offline_skew() {
    let office = office().await;
    let (source_id, _) = add_patient(&office.store, "dup-src", "Nadia", "Kerr", None).await;
    let (target_id, _) = add_patient(&office.store, "dup-tgt", "Nadia", "Kerr", None).await;

    let manager_id = "01JA0000000000000000000088";
    office
        .store
        .call(move |db| {
            let role_id: String = db
                .conn()
                .query_row("SELECT id FROM role WHERE template_key = 'om'", [], |row| {
                    row.get(0)
                })
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO user (id, name) VALUES (?1, 'Manager Merge')",
                    [manager_id],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO user_role (id, user_id, role_id, office_id, effective_from) \
                     VALUES ('01JMERGEOM0000000000000001', ?1, ?2, NULL, '2026-01-01')",
                    [manager_id, role_id.as_str()],
                )
                .unwrap();
        })
        .await
        .unwrap();

    let front_desk = cookie(&office.app, DESK).await;
    let manager = cookie(&office.app, manager_id).await;

    let fd_reg = send(
        &office.app,
        get(
            &format!("/api/patients/{source_id}/registration"),
            Some(&front_desk),
        ),
    )
    .await;
    assert_eq!(fd_reg.status, StatusCode::OK);
    assert_eq!(fd_reg.json()["allowed_actions"], serde_json::json!([]));

    let om_reg = send(
        &office.app,
        get(
            &format!("/api/patients/{source_id}/registration"),
            Some(&manager),
        ),
    )
    .await;
    assert_eq!(om_reg.status, StatusCode::OK);
    assert_eq!(
        om_reg.json()["allowed_actions"],
        serde_json::json!(["merge"])
    );

    let unknown_id = "01JA00000000000000000099ZZ";
    let malformed_id = "not-a-ulid";
    let mut denied_preview_bodies = Vec::new();
    let mut denied_merge_bodies = Vec::new();
    for (src, tgt) in [
        (source_id.as_str(), target_id.as_str()),
        (unknown_id, target_id.as_str()),
        (malformed_id, malformed_id),
    ] {
        let prev = send(
            &office.app,
            post_json(
                "/api/patients/merge/preview",
                Some(&front_desk),
                serde_json::json!({
                    "source_patient_id": src,
                    "target_patient_id": tgt,
                }),
            ),
        )
        .await;
        assert_eq!(prev.status, StatusCode::FORBIDDEN);
        denied_preview_bodies.push(prev.json());

        let exec = send(
            &office.app,
            post_json(
                "/api/patients/merge",
                Some(&front_desk),
                serde_json::json!({
                    "idempotency_key": format!("fd-{src}-{tgt}"),
                    "source_patient_id": src,
                    "target_patient_id": tgt,
                    "reason": "Unauthorized merge attempt",
                }),
            ),
        )
        .await;
        assert_eq!(exec.status, StatusCode::FORBIDDEN);
        denied_merge_bodies.push(exec.json());
    }
    assert_eq!(denied_preview_bodies[0], denied_preview_bodies[1]);
    assert_eq!(denied_preview_bodies[1], denied_preview_bodies[2]);
    assert_eq!(denied_merge_bodies[0], denied_merge_bodies[1]);
    assert_eq!(denied_merge_bodies[1], denied_merge_bodies[2]);

    let bad_preview = send(
        &office.app,
        post_json(
            "/api/patients/merge/preview",
            Some(&manager),
            serde_json::json!({
                "source_patient_id": source_id,
                "target_patient_id": target_id,
                "extra_field": true,
            }),
        ),
    )
    .await;
    assert_eq!(bad_preview.status, StatusCode::BAD_REQUEST);

    let bad_merge = send(
        &office.app,
        post_json(
            "/api/patients/merge",
            Some(&manager),
            serde_json::json!({
                "idempotency_key": "bad-field",
                "source_patient_id": source_id,
                "target_patient_id": target_id,
                "reason": "Extra field",
                "extra_field": 1,
            }),
        ),
    )
    .await;
    assert_eq!(bad_merge.status, StatusCode::BAD_REQUEST);

    let preview = send(
        &office.app,
        post_json(
            "/api/patients/merge/preview",
            Some(&manager),
            serde_json::json!({
                "source_patient_id": source_id,
                "target_patient_id": target_id,
            }),
        ),
    )
    .await;
    assert_eq!(preview.status, StatusCode::OK);
    assert_eq!(preview.json()["can_merge"], true);
    assert_eq!(preview.json()["source"]["patient_id"], source_id);
    assert_eq!(preview.json()["target"]["patient_id"], target_id);

    let blank_reason = send(
        &office.app,
        post_json(
            "/api/patients/merge",
            Some(&manager),
            serde_json::json!({
                "idempotency_key": "m-blank",
                "source_patient_id": source_id,
                "target_patient_id": target_id,
                "reason": "   ",
            }),
        ),
    )
    .await;
    assert_eq!(blank_reason.status, StatusCode::CONFLICT);
    assert_eq!(blank_reason.json()["error"], "reason_required");

    let self_merge = send(
        &office.app,
        post_json(
            "/api/patients/merge",
            Some(&manager),
            serde_json::json!({
                "idempotency_key": "m-self",
                "source_patient_id": source_id,
                "target_patient_id": source_id,
                "reason": "Self merge",
            }),
        ),
    )
    .await;
    assert_eq!(self_merge.status, StatusCode::CONFLICT);
    assert_eq!(self_merge.json()["error"], "cannot_merge_into_self");

    office
        .store
        .call(|db| {
            db.set_offline_mode(Some(prakari::db::OfflineMode {
                office_pc_id: "front-desk-pc-1".to_string(),
                skew_ms: 185_000,
                limit_ms: 120_000,
            }));
        })
        .await
        .unwrap();
    let skewed = send(
        &office.app,
        post_json(
            "/api/patients/merge",
            Some(&manager),
            serde_json::json!({
                "idempotency_key": "m-skew",
                "source_patient_id": source_id,
                "target_patient_id": target_id,
                "reason": "Duplicate record",
            }),
        ),
    )
    .await;
    assert_eq!(skewed.status, StatusCode::CONFLICT);
    assert_eq!(skewed.json()["error"], "offline_clock_skew_exceeded");
    office
        .store
        .call(|db| db.set_offline_mode(None))
        .await
        .unwrap();

    let merge_body = serde_json::json!({
        "idempotency_key": "m-ok-1",
        "source_patient_id": source_id,
        "target_patient_id": target_id,
        "reason": "Confirmed duplicate registration",
    });
    let merged = send(
        &office.app,
        post_json("/api/patients/merge", Some(&manager), merge_body.clone()),
    )
    .await;
    assert_eq!(merged.status, StatusCode::OK);
    assert_eq!(merged.json()["target_patient_id"], target_id);

    let replayed = send(
        &office.app,
        post_json("/api/patients/merge", Some(&manager), merge_body),
    )
    .await;
    assert_eq!(replayed.status, StatusCode::OK);
    assert_eq!(replayed.json(), merged.json());

    let already = send(
        &office.app,
        post_json(
            "/api/patients/merge",
            Some(&manager),
            serde_json::json!({
                "idempotency_key": "m-again",
                "source_patient_id": source_id,
                "target_patient_id": target_id,
                "reason": "Second merge",
            }),
        ),
    )
    .await;
    assert_eq!(already.status, StatusCode::CONFLICT);
    assert_eq!(already.json()["error"], "source_already_merged");

    let source_patient = send(&office.app, get(&patient_path(&source_id), Some(&manager))).await;
    assert_eq!(source_patient.status, StatusCode::OK);
    assert_eq!(source_patient.json()["merged_into_patient_id"], target_id);
    assert_eq!(
        source_patient.json()["merged_into_display_name"],
        "Nadia Kerr"
    );

    let source_reg = send(
        &office.app,
        get(
            &format!("/api/patients/{source_id}/registration"),
            Some(&manager),
        ),
    )
    .await;
    assert_eq!(source_reg.status, StatusCode::OK);
    assert_eq!(source_reg.json()["merged_into"]["patient_id"], target_id);
    assert_eq!(source_reg.json()["allowed_actions"], serde_json::json!([]));
}
