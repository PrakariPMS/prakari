use std::collections::BTreeSet;
use std::future::Future;

use api::app::{AppState, Mode, router};
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use chrono::{Datelike, Days, FixedOffset, NaiveDate, TimeZone};
use prakari::commands::CommandRequest;
use prakari::db::{Clock, Db};
use prakari::patients::{self, NewPatient, NewPerson};
use serde_json::{Value, json};
use tower::ServiceExt;

const PRACTICE: &str = "01JA0000000000000000000001";
const BUILDING: &str = "01JA0000000000000000000002";
const OFFICE: &str = "01JA0000000000000000000003";
const DESK: &str = "01JA0000000000000000000010";
const AMY: &str = "01JA0000000000000000000030";
const CHAIR: &str = "01JA0000000000000000000040";
const CROWN: &str = "01JA0000000000000000000201";
const FIXTURE_DAYS: i64 = 28;
const WEEK_ONE: [i64; 3] = [0, 1, 2];
const WEEK_TWO: [i64; 3] = [9, 10, 11];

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
    cookie: String,
    patient_id: String,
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

fn get(path: &str, cookie: &str) -> Request<Body> {
    Request::builder()
        .method(Method::GET)
        .uri(path)
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap()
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

fn clock() -> Clock {
    Clock::Fixed(
        FixedOffset::west_opt(7 * 3600)
            .unwrap()
            .with_ymd_and_hms(2026, 11, 9, 7, 0, 0)
            .unwrap(),
    )
}

fn base() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 11, 9).unwrap()
}

fn day(offset: i64) -> NaiveDate {
    base() + Days::new(offset as u64)
}

fn command(key: &str) -> CommandRequest<'_> {
    CommandRequest {
        user_id: DESK,
        idempotency_key: key,
        request_hash: key,
    }
}

fn practice_row(db: &Db, first: NaiveDate) {
    db.conn()
        .execute(
            "INSERT INTO availability_rule \
             (office_id, weekday, start_time, end_time, effective_from, repeat_weeks) \
             VALUES (?1, ?2, '09:00', '12:00', ?3, 2)",
            (
                OFFICE,
                i64::from(first.weekday().num_days_from_sunday()),
                first.to_string(),
            ),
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
            "INSERT INTO user_role (id, user_id, role_id, effective_from) \
             SELECT '01JA' || hex(randomblob(11)), ?1, id, '2020-01-01' FROM role WHERE template_key = 'fd'",
            [DESK],
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO provider (id, practice_id, name) VALUES (?1, ?2, 'Amy')",
            (AMY, PRACTICE),
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO provider_office (provider_id, office_id, effective_from) \
             VALUES (?1, ?2, '2026-01-01')",
            (AMY, OFFICE),
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO operatory (id, office_id, name) VALUES (?1, ?2, 'Chair')",
            (CHAIR, OFFICE),
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO appointment_type (id, practice_id, name, color) \
             VALUES (?1, ?2, 'Crown', '#336699')",
            (CROWN, PRACTICE),
        )
        .unwrap();
    for offset in WEEK_ONE.into_iter().chain(WEEK_TWO) {
        practice_row(db, day(offset));
    }
}

fn make_patient(db: &Db) -> String {
    let person_id = patients::create_person(
        db,
        &command("ada-person"),
        &NewPerson {
            first_name: "Ada",
            last_name: "Lovelace",
            birth_date: None,
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap();
    patients::create_patient(
        db,
        &command("ada-patient"),
        &NewPatient {
            person_id: &person_id,
            practice_id: PRACTICE,
            home_office_id: OFFICE,
        },
    )
    .unwrap()
}

async fn office() -> Office {
    office_with(|_| {}).await
}

async fn office_with(extra: impl FnOnce(&Db) + Send + 'static) -> Office {
    let store = Store::spawn(Db::create_prakari_in_memory(clock()).unwrap());
    let patient_id = store
        .call(|db| {
            install(db);
            extra(db);
            make_patient(db)
        })
        .await
        .unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    let reply = send(
        &app,
        post_json("/api/session", None, json!({ "user_id": DESK })),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    Office {
        app,
        store,
        cookie: reply.session_pair(),
        patient_id,
    }
}

fn expected_open_offsets() -> BTreeSet<i64> {
    (0..FIXTURE_DAYS)
        .filter(|offset| {
            let position = offset % 7;
            if (offset / 7) % 2 == 0 {
                position <= 2
            } else {
                (2..=4).contains(&position)
            }
        })
        .collect()
}

async fn open_offsets<F, Fut>(test: F) -> BTreeSet<i64>
where
    F: Fn(i64) -> Fut,
    Fut: Future<Output = bool>,
{
    let mut open = BTreeSet::new();
    for offset in 0..FIXTURE_DAYS {
        if test(offset).await {
            open.insert(offset);
        }
    }
    open
}

#[tokio::test]
async fn the_day_book_route_reads_open_hours_on_exactly_the_days_of_an_alternating_practice() {
    let Office { app, cookie, .. } = office().await;
    let open = open_offsets(|offset| {
        let (app, cookie) = (app.clone(), cookie.clone());
        async move {
            let reply = send(
                &app,
                get(
                    &format!("/api/day-book?office_id={OFFICE}&date={}", day(offset)),
                    &cookie,
                ),
            )
            .await;
            assert_eq!(reply.status, StatusCode::OK);
            !reply.json()["open_hours"].is_null()
        }
    })
    .await;
    assert_eq!(open, expected_open_offsets());
}

#[tokio::test]
async fn the_openings_route_offers_times_on_exactly_the_days_of_an_alternating_practice() {
    let Office { app, cookie, .. } = office().await;
    let open = open_offsets(|offset| {
        let (app, cookie) = (app.clone(), cookie.clone());
        async move {
            let reply = send(
                &app,
                get(
                    &format!(
                        "/api/openings?office_id={OFFICE}&date={}&minutes=30&appointment_type_id={CROWN}",
                        day(offset)
                    ),
                    &cookie,
                ),
            )
            .await;
            assert_eq!(reply.status, StatusCode::OK);
            !reply.json().as_array().unwrap().is_empty()
        }
    })
    .await;
    assert_eq!(open, expected_open_offsets());
}

#[tokio::test]
async fn the_booking_route_accepts_exactly_the_days_of_an_alternating_practice_and_refuses_the_rest()
 {
    let Office {
        app,
        cookie,
        patient_id,
        ..
    } = office().await;
    let open = open_offsets(|offset| {
        let (app, cookie, patient_id) = (app.clone(), cookie.clone(), patient_id.clone());
        async move {
            let reply = send(
                &app,
                post_json(
                    "/api/appointments",
                    Some(&cookie),
                    json!({
                        "idempotency_key": format!("book-{offset}"),
                        "patient_id": patient_id,
                        "office_id": OFFICE,
                        "appointment_type_id": CROWN,
                        "starts_local": format!("{}T10:00:00", day(offset)),
                        "minutes": 60,
                        "operatory_id": CHAIR,
                        "provider_id": AMY,
                        "exam_dentist_id": null,
                    }),
                ),
            )
            .await;
            if reply.status == StatusCode::OK {
                return true;
            }
            assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.json());
            assert_eq!(reply.json()["error"], "outside_availability");
            false
        }
    })
    .await;
    assert_eq!(open, expected_open_offsets());
}

const PROVIDER_DAY: i64 = 3;
const PROVIDER_START: &str = "14:30";
const PROVIDER_END: &str = "16:00";

fn provider_day_row(db: &Db) {
    db.conn()
        .execute(
            "INSERT INTO availability_rule \
             (office_id, provider_id, weekday, start_time, end_time, effective_from, effective_to) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            (
                OFFICE,
                AMY,
                i64::from(day(PROVIDER_DAY).weekday().num_days_from_sunday()),
                PROVIDER_START,
                PROVIDER_END,
                day(PROVIDER_DAY).to_string(),
                day(PROVIDER_DAY + 1).to_string(),
            ),
        )
        .unwrap();
}

async fn book_on_provider_day(office: &Office, key: &str, start: &str, minutes: i64) -> Reply {
    send(
        &office.app,
        post_json(
            "/api/appointments",
            Some(&office.cookie),
            json!({
                "idempotency_key": key,
                "patient_id": office.patient_id,
                "office_id": OFFICE,
                "appointment_type_id": CROWN,
                "starts_local": format!("{}T{start}:00", day(PROVIDER_DAY)),
                "minutes": minutes,
                "operatory_id": CHAIR,
                "provider_id": AMY,
                "exam_dentist_id": null,
            }),
        ),
    )
    .await
}

#[tokio::test]
async fn the_day_book_route_reads_a_providers_own_hours_as_the_open_hours_of_a_practice_closed_day()
{
    let office = office_with(provider_day_row).await;
    let reply = send(
        &office.app,
        get(
            &format!(
                "/api/day-book?office_id={OFFICE}&date={}",
                day(PROVIDER_DAY)
            ),
            &office.cookie,
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    let book = reply.json();
    assert_eq!(
        book["open_hours"],
        json!({
            "opens_local": format!("{}T{PROVIDER_START}:00", day(PROVIDER_DAY)),
            "closes_local": format!("{}T{PROVIDER_END}:00", day(PROVIDER_DAY)),
        })
    );
    assert_eq!(book["operatories"][0]["available_minutes"], 90);
}

#[tokio::test]
async fn the_openings_route_offers_a_providers_own_hours_on_a_practice_closed_day() {
    let office = office_with(provider_day_row).await;
    let reply = send(
        &office.app,
        get(
            &format!(
                "/api/openings?office_id={OFFICE}&date={}&minutes=30&appointment_type_id={CROWN}",
                day(PROVIDER_DAY)
            ),
            &office.cookie,
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    let openings = reply.json();
    let starts: BTreeSet<String> = openings
        .as_array()
        .unwrap()
        .iter()
        .map(|opening| opening["starts_local"].as_str().unwrap().to_string())
        .collect();
    assert!(!starts.is_empty(), "{openings}");
    let first = format!("{}T{PROVIDER_START}:00", day(PROVIDER_DAY));
    let last_start = format!("{}T{PROVIDER_END}:00", day(PROVIDER_DAY));
    assert!(
        starts
            .iter()
            .all(|start| *start >= first && *start < last_start)
    );
}

#[tokio::test]
async fn the_booking_route_accepts_inside_a_providers_own_hours_on_a_practice_closed_day_and_refuses_outside()
 {
    let office = office_with(provider_day_row).await;
    let inside = book_on_provider_day(&office, "inside", PROVIDER_START, 60).await;
    assert_eq!(inside.status, StatusCode::OK, "{}", inside.json());
    let outside = book_on_provider_day(&office, "outside", "10:00", 60).await;
    assert_eq!(outside.status, StatusCode::CONFLICT);
    assert_eq!(outside.json()["error"], "outside_availability");
    let straddling = book_on_provider_day(&office, "straddling", "15:30", 60).await;
    assert_eq!(straddling.status, StatusCode::CONFLICT);
    assert_eq!(straddling.json()["error"], "outside_availability");
}

const EMERGENCY: &str = "01JA0000000000000000000A01";
const SECOND_CHAIR: &str = "01JA0000000000000000000A02";
const OTHER_OFFICE: &str = "01JA0000000000000000000A03";
const OTHER_OFFICE_CHAIR: &str = "01JA0000000000000000000A04";
const NON_MEMBER: &str = "01JA0000000000000000000A05";
const PEER: &str = "01JA0000000000000000000A06";
const OPEN_OFFSET: i64 = 0;
const OVERRIDE_REASON: &str = "The dentist is covering both patients";
const OUTSIDE_AVAILABILITY: &str = "That time is outside availability.";

fn emergency_setup(db: &Db) {
    db.conn()
        .execute(
            "INSERT INTO appointment_type (id, practice_id, name, color, is_emergency) \
             VALUES (?1, ?2, 'Emergency', '#fde8ea', 1)",
            (EMERGENCY, PRACTICE),
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO operatory (id, office_id, name) VALUES (?1, ?2, 'Second chair')",
            (SECOND_CHAIR, OFFICE),
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO office (id, practice_id, building_id, name) VALUES (?1, ?2, ?3, 'Other office')",
            (OTHER_OFFICE, PRACTICE, BUILDING),
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO operatory (id, office_id, name) VALUES (?1, ?2, 'Other chair')",
            (OTHER_OFFICE_CHAIR, OTHER_OFFICE),
        )
        .unwrap();
    for (id, name) in [(NON_MEMBER, "Bob"), (PEER, "Cy")] {
        db.conn()
            .execute(
                "INSERT INTO provider (id, practice_id, name) VALUES (?1, ?2, ?3)",
                (id, PRACTICE, name),
            )
            .unwrap();
    }
    db.conn()
        .execute(
            "INSERT INTO provider_office (provider_id, office_id, effective_from) \
             VALUES (?1, ?2, '2026-01-01')",
            (PEER, OFFICE),
        )
        .unwrap();
}

async fn emergency_office() -> Office {
    office_with(emergency_setup).await
}

fn closed_offset() -> i64 {
    (0..FIXTURE_DAYS)
        .find(|offset| !expected_open_offsets().contains(offset))
        .unwrap()
}

async fn holder_patient(office: &Office) -> String {
    office
        .store
        .call(|db| {
            let person_id = patients::create_person(
                db,
                &command("holder-person"),
                &NewPerson {
                    first_name: "Bea",
                    last_name: "Quill",
                    birth_date: None,
                    mobile_phone: None,
                    email: None,
                },
            )
            .unwrap();
            patients::create_patient(
                db,
                &command("holder-patient"),
                &NewPatient {
                    person_id: &person_id,
                    practice_id: PRACTICE,
                    home_office_id: OFFICE,
                },
            )
            .unwrap()
        })
        .await
        .unwrap()
}

struct Visit<'a> {
    patient_id: &'a str,
    type_id: &'a str,
    on: i64,
    time: &'a str,
    chair: &'a str,
    provider: &'a str,
    reason: Option<&'a str>,
}

fn emergency_visit<'a>(office: &'a Office, on: i64, time: &'a str) -> Visit<'a> {
    Visit {
        patient_id: &office.patient_id,
        type_id: EMERGENCY,
        on,
        time,
        chair: CHAIR,
        provider: AMY,
        reason: None,
    }
}

async fn book_with(office: &Office, key: &str, visit: &Visit<'_>) -> Reply {
    send(
        &office.app,
        post_json(
            "/api/appointments",
            Some(&office.cookie),
            json!({
                "idempotency_key": key,
                "patient_id": visit.patient_id,
                "office_id": OFFICE,
                "appointment_type_id": visit.type_id,
                "starts_local": format!("{}T{}", day(visit.on), visit.time),
                "minutes": 30,
                "operatory_id": visit.chair,
                "provider_id": visit.provider,
                "exam_dentist_id": null,
                "double_booking_override": visit.reason,
            }),
        ),
    )
    .await
}

fn assert_booked(reply: &Reply) -> String {
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
    reply.json()["appointment_id"].as_str().unwrap().to_string()
}

fn assert_refused(reply: &Reply, code: &str, message: &str) {
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.json());
    assert_eq!(reply.json()["error"], code);
    assert_eq!(reply.json()["message"], message);
}

#[tokio::test]
async fn the_booking_route_books_an_emergency_type_on_a_closed_day_and_outside_hours_on_an_open_day()
 {
    let office = emergency_office().await;
    for (key, on, time) in [
        ("closed", closed_offset(), "10:00:00"),
        ("early", OPEN_OFFSET, "06:00:00"),
        ("inside", OPEN_OFFSET, "10:00:00"),
    ] {
        let reply = book_with(&office, key, &emergency_visit(&office, on, time)).await;
        assert_booked(&reply);
    }
}

#[tokio::test]
async fn the_booking_route_refuses_a_non_emergency_type_at_the_same_times_as_outside_availability()
{
    let office = emergency_office().await;
    for (key, on, time) in [
        ("closed", closed_offset(), "10:00:00"),
        ("early", OPEN_OFFSET, "06:00:00"),
    ] {
        let reply = book_with(
            &office,
            key,
            &Visit {
                type_id: CROWN,
                ..emergency_visit(&office, on, time)
            },
        )
        .await;
        assert_refused(&reply, "outside_availability", OUTSIDE_AVAILABILITY);
    }
}

#[tokio::test]
async fn the_booking_route_still_refuses_an_emergency_for_a_non_member_provider_and_another_offices_operatory()
 {
    let office = emergency_office().await;
    let non_member = book_with(
        &office,
        "non-member",
        &Visit {
            provider: NON_MEMBER,
            ..emergency_visit(&office, closed_offset(), "10:00:00")
        },
    )
    .await;
    assert_refused(
        &non_member,
        "provider_does_not_qualify",
        "That provider does not have the role this visit needs.",
    );
    let elsewhere = book_with(
        &office,
        "elsewhere",
        &Visit {
            chair: OTHER_OFFICE_CHAIR,
            ..emergency_visit(&office, closed_offset(), "10:00:00")
        },
    )
    .await;
    assert_refused(
        &elsewhere,
        "operatory_not_at_office",
        "That operatory is not at this office.",
    );
}

#[tokio::test]
async fn the_booking_route_refuses_an_emergency_conflict_and_allows_the_override_for_the_chair_and_the_provider()
 {
    let office = emergency_office().await;
    let holder = holder_patient(&office).await;
    let held = book_with(
        &office,
        "holder",
        &Visit {
            patient_id: &holder,
            ..emergency_visit(&office, closed_offset(), "10:00:00")
        },
    )
    .await;
    let held_id = assert_booked(&held);
    let chair = book_with(
        &office,
        "chair",
        &Visit {
            provider: PEER,
            ..emergency_visit(&office, closed_offset(), "10:00:00")
        },
    )
    .await;
    assert_eq!(chair.status, StatusCode::CONFLICT);
    assert_eq!(chair.json()["error"], "resource_already_reserved");
    assert_eq!(chair.json()["message"], "Chair is already booked.");
    assert_eq!(chair.json()["role"], "operatory");
    assert_eq!(chair.json()["override_allowed"], true);
    assert_eq!(chair.json()["conflicts"][0]["role"], "operatory");
    assert_eq!(chair.json()["conflicts"][0]["appointment_id"], held_id);
    let provider = book_with(
        &office,
        "provider",
        &Visit {
            chair: SECOND_CHAIR,
            ..emergency_visit(&office, closed_offset(), "10:00:00")
        },
    )
    .await;
    assert_eq!(provider.status, StatusCode::CONFLICT);
    assert_eq!(provider.json()["error"], "resource_already_reserved");
    assert_eq!(provider.json()["message"], "Amy is already committed.");
    assert_eq!(provider.json()["role"], "dentist");
    assert_eq!(provider.json()["override_allowed"], true);
    let overridden = book_with(
        &office,
        "overridden",
        &Visit {
            chair: SECOND_CHAIR,
            reason: Some(OVERRIDE_REASON),
            ..emergency_visit(&office, closed_offset(), "10:00:00")
        },
    )
    .await;
    assert_booked(&overridden);
}

async fn override_facts(office: &Office, appointment_id: &str) -> (Vec<(String, i64)>, i64) {
    let appointment_id = appointment_id.to_string();
    office
        .store
        .call(move |db| {
            let flags = db
                .conn()
                .prepare(
                    "SELECT role, double_booked FROM resource_reservation \
                     WHERE appointment_id = ?1 AND released_at IS NULL ORDER BY role",
                )
                .unwrap()
                .query_map([appointment_id], |row| Ok((row.get(0)?, row.get(1)?)))
                .unwrap()
                .map(Result::unwrap)
                .collect();
            let audits = db
                .conn()
                .query_row(
                    "SELECT COUNT(*) FROM audit_event WHERE action = 'override_double_booking'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            (flags, audits)
        })
        .await
        .unwrap()
}

#[tokio::test]
async fn the_booking_route_books_an_emergency_in_a_held_chair_with_a_reason_and_flags_the_chair_row()
 {
    let office = emergency_office().await;
    let holder = holder_patient(&office).await;
    assert_booked(
        &book_with(
            &office,
            "holder",
            &Visit {
                patient_id: &holder,
                ..emergency_visit(&office, closed_offset(), "10:00:00")
            },
        )
        .await,
    );
    let reply = book_with(
        &office,
        "overridden",
        &Visit {
            provider: PEER,
            reason: Some(OVERRIDE_REASON),
            ..emergency_visit(&office, closed_offset(), "10:00:00")
        },
    )
    .await;
    let overridden = assert_booked(&reply);
    assert_eq!(
        override_facts(&office, &overridden).await,
        (
            vec![
                ("dentist".to_string(), 0),
                ("operatory".to_string(), 1),
                ("patient".to_string(), 0)
            ],
            1
        )
    );
}

#[tokio::test]
async fn the_booking_route_refuses_a_blank_reason_for_an_emergency_in_a_held_chair() {
    let office = emergency_office().await;
    let holder = holder_patient(&office).await;
    assert_booked(
        &book_with(
            &office,
            "holder",
            &Visit {
                patient_id: &holder,
                ..emergency_visit(&office, closed_offset(), "10:00:00")
            },
        )
        .await,
    );
    let reply = book_with(
        &office,
        "blank",
        &Visit {
            provider: PEER,
            reason: Some("  "),
            ..emergency_visit(&office, closed_offset(), "10:00:00")
        },
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(
        reply.json(),
        json!({"error": "override_reason_required", "message": "A reason is required to override a double booking."})
    );
}

#[tokio::test]
async fn the_move_check_route_reports_the_override_for_an_emergency_visit_moved_onto_a_held_chair()
{
    let office = emergency_office().await;
    let holder = holder_patient(&office).await;
    assert_booked(
        &book_with(
            &office,
            "holder",
            &Visit {
                patient_id: &holder,
                provider: PEER,
                ..emergency_visit(&office, closed_offset(), "10:00:00")
            },
        )
        .await,
    );
    let mover = assert_booked(
        &book_with(
            &office,
            "mover",
            &Visit {
                chair: SECOND_CHAIR,
                ..emergency_visit(&office, closed_offset(), "11:00:00")
            },
        )
        .await,
    );
    let reply = send(
        &office.app,
        get(
            &format!(
                "/api/appointments/{mover}/move-check?starts_local={}T10:00:00&minutes=30\
                 &operatory_id={CHAIR}&provider_id={AMY}",
                day(closed_offset())
            ),
            &office.cookie,
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.json());
    assert_eq!(reply.json()["error"], "resource_already_reserved");
    assert_eq!(reply.json()["role"], "operatory");
    assert_eq!(reply.json()["override_allowed"], true);
}

async fn move_visit(
    office: &Office,
    verb: &str,
    appointment_id: &str,
    on: i64,
    time: &str,
) -> Reply {
    send(
        &office.app,
        post_json(
            &format!("/api/appointments/{appointment_id}/{verb}"),
            Some(&office.cookie),
            json!({
                "idempotency_key": format!("{verb}-{on}-{time}"),
                "starts_local": format!("{}T{time}", day(on)),
                "minutes": 30,
                "operatory_id": CHAIR,
                "provider_id": AMY,
                "exam_dentist_id": null,
            }),
        ),
    )
    .await
}

async fn crown_for_holder(office: &Office) -> String {
    let holder = holder_patient(office).await;
    let reply = book_with(
        office,
        "crown",
        &Visit {
            patient_id: &holder,
            type_id: CROWN,
            ..emergency_visit(office, OPEN_OFFSET, "10:00:00")
        },
    )
    .await;
    assert_booked(&reply)
}

async fn emergency_out_of_hours(office: &Office) -> String {
    let reply = book_with(
        office,
        "emergency",
        &emergency_visit(office, OPEN_OFFSET, "06:00:00"),
    )
    .await;
    assert_booked(&reply)
}

#[tokio::test]
async fn the_reschedule_route_moves_an_emergency_visit_out_of_hours_and_refuses_a_non_emergency_visit()
 {
    let office = emergency_office().await;
    let emergency = emergency_out_of_hours(&office).await;
    let moved = move_visit(
        &office,
        "reschedule",
        &emergency,
        closed_offset(),
        "10:00:00",
    )
    .await;
    assert_booked(&moved);
    let crown = crown_for_holder(&office).await;
    let refused = move_visit(&office, "reschedule", &crown, OPEN_OFFSET, "06:00:00").await;
    assert_refused(&refused, "outside_availability", OUTSIDE_AVAILABILITY);
}

#[tokio::test]
async fn the_rebook_route_places_an_emergency_visit_out_of_hours_and_refuses_a_non_emergency_visit()
{
    let office = emergency_office().await;
    let emergency = emergency_out_of_hours(&office).await;
    let rebooked = move_visit(&office, "rebook", &emergency, closed_offset(), "10:00:00").await;
    assert_booked(&rebooked);
    let crown = crown_for_holder(&office).await;
    let refused = move_visit(&office, "rebook", &crown, OPEN_OFFSET, "06:00:00").await;
    assert_refused(&refused, "outside_availability", OUTSIDE_AVAILABILITY);
}

async fn read_day_book(office: &Office, on: i64) -> Value {
    let reply = send(
        &office.app,
        get(
            &format!("/api/day-book?office_id={OFFICE}&date={}", day(on)),
            &office.cookie,
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    reply.json()
}

fn card<'a>(book: &'a Value, appointment_id: &str) -> &'a Value {
    book["appointments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|card| card["appointment_id"] == appointment_id)
        .unwrap()
}

#[tokio::test]
async fn the_day_book_route_keeps_a_closed_day_closed_and_lists_the_emergency_visit_with_its_flag()
{
    let office = emergency_office().await;
    let reply = book_with(
        &office,
        "emergency",
        &emergency_visit(&office, closed_offset(), "10:00:00"),
    )
    .await;
    let emergency = assert_booked(&reply);
    let book = read_day_book(&office, closed_offset()).await;
    assert!(book["open_hours"].is_null());
    let listed = card(&book, &emergency);
    assert_eq!(listed["operatory_id"], CHAIR);
    assert_eq!(listed["provider_segments"][0]["provider_id"], AMY);
    assert_eq!(
        listed["appointment_type"],
        json!({"id": EMERGENCY, "name": "Emergency", "color": "#fde8ea", "is_emergency": true})
    );
    assert!(
        book["operatories"]
            .as_array()
            .unwrap()
            .iter()
            .any(|column| column["id"] == CHAIR)
    );
}

#[tokio::test]
async fn the_day_book_route_reports_a_non_emergency_type_as_not_an_emergency() {
    let office = emergency_office().await;
    let crown = crown_for_holder(&office).await;
    let book = read_day_book(&office, OPEN_OFFSET).await;
    assert_eq!(
        card(&book, &crown)["appointment_type"]["is_emergency"],
        false
    );
}
