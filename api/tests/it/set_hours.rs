use std::collections::BTreeSet;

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
const CHICAGO_BUILDING: &str = "01JA0000000000000000000020";
const CHICAGO_OFFICE: &str = "01JA0000000000000000000021";
const DESK: &str = "01JA0000000000000000000010";
const OWNER: &str = "01JA0000000000000000000011";
const DENTIST: &str = "01JA0000000000000000000012";
const AMY: &str = "01JA0000000000000000000030";
const BEN: &str = "01JA0000000000000000000031";
const CHICAGO_PROVIDER: &str = "01JA0000000000000000000032";
const CHAIR: &str = "01JA0000000000000000000040";
const CHICAGO_CHAIR: &str = "01JA0000000000000000000041";
const CROWN: &str = "01JA0000000000000000000201";
const UNKNOWN_ID: &str = "01JA0000000000000000000999";
const MALFORMED_ID: &str = "not-an-id";
const MORNING: (&str, &str) = ("09:00", "12:00");
const AFTERNOON: (&str, &str) = ("13:00", "17:00");
const FIXTURE_DAYS: i64 = 28;

struct Reply {
    status: StatusCode,
    set_cookie: Option<String>,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }
}

struct World {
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

fn get(path: &str, cookie: &str) -> Request<Body> {
    Request::builder()
        .method(Method::GET)
        .uri(path)
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap()
}

fn base() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 11, 9).unwrap()
}

fn day(offset: i64) -> NaiveDate {
    if offset >= 0 {
        base() + Days::new(offset as u64)
    } else {
        base() - Days::new(offset.unsigned_abs())
    }
}

fn weekday_of(offset: i64) -> u32 {
    day(offset).weekday().num_days_from_sunday()
}

fn command(key: &str) -> CommandRequest<'_> {
    CommandRequest {
        user_id: DESK,
        idempotency_key: key,
        request_hash: key,
    }
}

fn user(db: &Db, id: &str, name: &str, template: &str) {
    db.conn()
        .execute("INSERT INTO user (id, name) VALUES (?1, ?2)", (id, name))
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO user_role (id, user_id, role_id, effective_from) \
             SELECT '01JA' || hex(randomblob(11)), ?1, id, '2020-01-01' FROM role WHERE template_key = ?2",
            (id, template),
        )
        .unwrap();
}

macro_rules! run {
    ($db:expr, $sql:expr, $params:expr) => {
        $db.conn().execute($sql, $params).unwrap()
    };
}

fn install(db: &Db) {
    run!(
        db,
        "INSERT INTO practice (id, name, timezone) VALUES (?1, 'Main Street Dental', 'America/Denver')",
        (PRACTICE,)
    );
    for (building, city, zone) in [
        (BUILDING, "Denver", "America/Denver"),
        (CHICAGO_BUILDING, "Chicago", "America/Chicago"),
    ] {
        run!(
            db,
            "INSERT INTO building (id, street, city, region, postal_code, timezone) \
             VALUES (?1, '1 Main Street', ?2, 'CO', '80202', ?3)",
            (building, city, zone)
        );
    }
    for (office, building) in [(OFFICE, BUILDING), (CHICAGO_OFFICE, CHICAGO_BUILDING)] {
        run!(
            db,
            "INSERT INTO office (id, practice_id, building_id, name) VALUES (?1, ?2, ?3, 'Office')",
            (office, PRACTICE, building)
        );
    }
    user(db, DESK, "Front Desk", "fd");
    user(db, OWNER, "Owner", "own");
    user(db, DENTIST, "Dr. Amy", "dds");
    for (provider, office) in [
        (AMY, OFFICE),
        (BEN, OFFICE),
        (CHICAGO_PROVIDER, CHICAGO_OFFICE),
    ] {
        run!(
            db,
            "INSERT INTO provider (id, practice_id, name) VALUES (?1, ?2, 'Dr.')",
            (provider, PRACTICE)
        );
        run!(
            db,
            "INSERT INTO provider_office (provider_id, office_id, effective_from) \
             VALUES (?1, ?2, '2026-01-01')",
            (provider, office)
        );
    }
    run!(
        db,
        "UPDATE provider SET user_id = ?1 WHERE id = ?2",
        (DENTIST, AMY)
    );
    for (chair, office) in [(CHAIR, OFFICE), (CHICAGO_CHAIR, CHICAGO_OFFICE)] {
        run!(
            db,
            "INSERT INTO operatory (id, office_id, name) VALUES (?1, ?2, 'Chair')",
            (chair, office)
        );
    }
    run!(
        db,
        "INSERT INTO appointment_type (id, practice_id, name, color) VALUES (?1, ?2, 'Crown', '#336699')",
        (CROWN, PRACTICE)
    );
}

fn clock() -> Clock {
    Clock::Fixed(
        FixedOffset::west_opt(7 * 3600)
            .unwrap()
            .with_ymd_and_hms(2026, 11, 9, 7, 0, 0)
            .unwrap(),
    )
}

async fn world() -> World {
    let store = Store::spawn(Db::create_prakari_in_memory(clock()).unwrap());
    store.call(install).await.unwrap();
    World {
        app: router(AppState::new(store.clone(), Mode::Demo), None),
        store,
    }
}

impl World {
    async fn sign_in(&self, user_id: &str) -> String {
        let reply = send(
            &self.app,
            post_json("/api/session", None, json!({ "user_id": user_id })),
        )
        .await;
        assert_eq!(reply.status, StatusCode::OK);
        reply
            .set_cookie
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string()
    }

    async fn hours(&self, cookie: &str, body: Value) -> Reply {
        send(&self.app, post_json("/api/hours", Some(cookie), body)).await
    }

    async fn rule_count(&self) -> i64 {
        self.store
            .call(|db| {
                db.conn()
                    .query_row("SELECT COUNT(*) FROM availability_rule", [], |row| {
                        row.get(0)
                    })
                    .unwrap()
            })
            .await
            .unwrap()
    }

    async fn rows(&self, sql: &'static str) -> Vec<(String, Option<String>, String)> {
        self.store
            .call(move |db| {
                let mut statement = db.conn().prepare(sql).unwrap();
                statement
                    .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
                    .unwrap()
                    .map(Result::unwrap)
                    .collect()
            })
            .await
            .unwrap()
    }

    async fn audit(&self) -> Vec<(String, Option<String>, String)> {
        self.rows(
            "SELECT action, permission, outcome FROM audit_event WHERE action = 'set_hours' ORDER BY position",
        )
        .await
    }
}

fn range(hours: (&str, &str)) -> Value {
    json!({ "starts": hours.0, "ends": hours.1 })
}

fn on_day(offset: i64, hours: &[(&str, &str)]) -> Value {
    json!({
        "weekday": weekday_of(offset),
        "ranges": hours.iter().map(|hours| range(*hours)).collect::<Vec<_>>(),
    })
}

fn body(key: &str, subject: Value, starts_on: NaiveDate, weeks: Value) -> Value {
    json!({
        "idempotency_key": key,
        "office_id": OFFICE,
        "subject": subject,
        "starts_on": starts_on.to_string(),
        "weeks": weeks,
    })
}

fn office_subject() -> Value {
    json!({ "kind": "office" })
}

fn provider_subject(id: &str) -> Value {
    json!({ "kind": "provider", "id": id })
}

fn operatory_subject(id: &str) -> Value {
    json!({ "kind": "operatory", "id": id })
}

fn owners_weeks() -> Value {
    json!([
        [
            on_day(0, &[MORNING]),
            on_day(1, &[MORNING]),
            on_day(2, &[MORNING])
        ],
        [
            on_day(2, &[MORNING]),
            on_day(3, &[MORNING]),
            on_day(4, &[MORNING])
        ],
    ])
}

fn expected_open_offsets() -> BTreeSet<i64> {
    [0, 1, 2, 9, 10, 11, 14, 15, 16, 23, 24, 25]
        .into_iter()
        .collect()
}

async fn open_days(world: &World, cookie: &str) -> BTreeSet<i64> {
    let mut open = BTreeSet::new();
    for offset in 0..FIXTURE_DAYS {
        let reply = send(
            &world.app,
            get(
                &format!("/api/day-book?office_id={OFFICE}&date={}", day(offset)),
                cookie,
            ),
        )
        .await;
        assert_eq!(reply.status, StatusCode::OK);
        if !reply.json()["open_hours"].is_null() {
            open.insert(offset);
        }
    }
    open
}

#[tokio::test]
async fn the_hours_route_sets_the_owners_two_alternating_weeks_and_the_day_book_opens_exactly_those_days()
 {
    let world = world().await;
    let owner = world.sign_in(OWNER).await;
    let desk = world.sign_in(DESK).await;
    assert_eq!(open_days(&world, &desk).await, BTreeSet::new());
    let reply = world
        .hours(
            &owner,
            body("owners-example", office_subject(), day(0), owners_weeks()),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
    assert_eq!(reply.json(), json!({ "stranded": [] }));
    assert_eq!(open_days(&world, &desk).await, expected_open_offsets());
    assert_eq!(world.rule_count().await, 6);
}

#[tokio::test]
async fn the_hours_route_lists_each_visit_left_outside_the_hours_with_its_uncovered_reservations() {
    let world = world().await;
    let owner = world.sign_in(OWNER).await;
    let desk = world.sign_in(DESK).await;
    let weekdays: Vec<Value> = (0..7).map(|offset| on_day(offset, &[MORNING])).collect();
    assert_eq!(
        world
            .hours(
                &owner,
                body("morning", office_subject(), day(0), json!([weekdays]))
            )
            .await
            .status,
        StatusCode::OK
    );
    let patient_id = world
        .store
        .call(|db| {
            let person = patients::create_person(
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
                    person_id: &person,
                    practice_id: PRACTICE,
                    home_office_id: OFFICE,
                },
            )
            .unwrap()
        })
        .await
        .unwrap();
    let booked = send(
        &world.app,
        post_json(
            "/api/appointments",
            Some(&desk),
            json!({
                "idempotency_key": "visit",
                "patient_id": patient_id,
                "office_id": OFFICE,
                "appointment_type_id": CROWN,
                "starts_local": format!("{}T10:00:00", day(1)),
                "minutes": 60,
                "operatory_id": CHAIR,
                "provider_id": AMY,
                "exam_dentist_id": null,
            }),
        ),
    )
    .await;
    assert_eq!(booked.status, StatusCode::OK, "{}", booked.json());
    let appointment_id = booked.json()["appointment_id"].clone();
    let afternoons: Vec<Value> = (0..7).map(|offset| on_day(offset, &[AFTERNOON])).collect();
    let reply = world
        .hours(
            &owner,
            body("afternoon", office_subject(), day(1), json!([afternoons])),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
    assert_eq!(
        reply.json(),
        json!({ "stranded": [{
            "appointment_id": appointment_id,
            "starts_local": format!("{}T10:00:00", day(1)),
            "uncovered": [
                { "role": "operatory", "resource_id": CHAIR },
                { "role": "dentist", "resource_id": AMY },
            ],
        }] })
    );
}

#[tokio::test]
async fn a_dentist_sets_their_own_hours_through_the_route_and_removes_them_again() {
    let world = world().await;
    let dentist = world.sign_in(DENTIST).await;
    let reply = world
        .hours(
            &dentist,
            body(
                "own-hours",
                provider_subject(AMY),
                day(1),
                json!([[on_day(3, &[AFTERNOON])]]),
            ),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
    assert_eq!(
        world
            .rows("SELECT provider_id, NULL, start_time FROM availability_rule")
            .await,
        vec![(AMY.to_string(), None, "13:00".to_string())]
    );
    let removed = world
        .hours(
            &dentist,
            body("remove", provider_subject(AMY), day(7), json!([])),
        )
        .await;
    assert_eq!(removed.status, StatusCode::OK);
    assert_eq!(
        world
            .rows("SELECT provider_id, effective_to, start_time FROM availability_rule")
            .await,
        vec![(
            AMY.to_string(),
            Some(day(7).to_string()),
            "13:00".to_string()
        )]
    );
    let audit = world.audit().await;
    assert_eq!(
        audit,
        vec![
            ("set_hours".to_string(), None, "success".to_string()),
            ("set_hours".to_string(), None, "success".to_string())
        ]
    );
}

fn week() -> Value {
    json!([[on_day(1, &[MORNING])]])
}

#[tokio::test]
async fn a_caller_without_the_hours_permission_gets_the_same_403_for_every_kind_of_subject() {
    let world = world().await;
    let desk = world.sign_in(DESK).await;
    let subjects = [
        office_subject(),
        provider_subject(BEN),
        provider_subject(AMY),
        provider_subject(CHICAGO_PROVIDER),
        provider_subject(UNKNOWN_ID),
        provider_subject(MALFORMED_ID),
        operatory_subject(CHAIR),
        operatory_subject(CHICAGO_CHAIR),
        operatory_subject(UNKNOWN_ID),
        operatory_subject(MALFORMED_ID),
    ];
    let rules = world.rule_count().await;
    let commands = world
        .rows("SELECT operation, NULL, 'x' FROM command")
        .await
        .len();
    let mut bodies = BTreeSet::new();
    for (index, subject) in subjects.iter().enumerate() {
        let reply = world
            .hours(
                &desk,
                body(&format!("denied-{index}"), subject.clone(), day(0), week()),
            )
            .await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN);
        bodies.insert(String::from_utf8(reply.body).unwrap());
    }
    assert_eq!(
        bodies,
        BTreeSet::from(["{\"error\":\"forbidden\"}".to_string()])
    );
    assert_eq!(world.rule_count().await, rules);
    assert_eq!(
        world
            .rows("SELECT operation, NULL, 'x' FROM command")
            .await
            .len(),
        commands
    );
    let audit = world.audit().await;
    assert_eq!(audit.len(), subjects.len());
    for row in audit {
        assert_eq!(
            row,
            (
                "set_hours".to_string(),
                Some("schedule.hours_own".to_string()),
                "denied".to_string()
            )
        );
    }
}

#[tokio::test]
async fn a_dentist_gets_the_same_403_for_every_subject_other_than_their_own_provider() {
    let world = world().await;
    let dentist = world.sign_in(DENTIST).await;
    let subjects = [
        office_subject(),
        provider_subject(BEN),
        provider_subject(CHICAGO_PROVIDER),
        provider_subject(UNKNOWN_ID),
        provider_subject(MALFORMED_ID),
        operatory_subject(CHAIR),
        operatory_subject(CHICAGO_CHAIR),
        operatory_subject(UNKNOWN_ID),
    ];
    let mut bodies = BTreeSet::new();
    for (index, subject) in subjects.iter().enumerate() {
        let reply = world
            .hours(
                &dentist,
                body(&format!("other-{index}"), subject.clone(), day(0), week()),
            )
            .await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN);
        bodies.insert(String::from_utf8(reply.body).unwrap());
    }
    assert_eq!(
        bodies,
        BTreeSet::from(["{\"error\":\"forbidden\"}".to_string()])
    );
    assert_eq!(world.rule_count().await, 0);
    let audit = world.audit().await;
    assert_eq!(audit.len(), subjects.len());
    assert!(audit.iter().all(|row| row
        == &(
            "set_hours".to_string(),
            Some("setup.office".to_string()),
            "denied".to_string()
        )));
}

fn refusal_cases() -> Vec<(&'static str, Value, &'static str, &'static str)> {
    let nine: Vec<Value> = (0..9).map(|_| json!([on_day(1, &[MORNING])])).collect();
    let weeks = |weeks: Value| body("case", office_subject(), day(0), weeks);
    vec![
        (
            "past start",
            body("case", office_subject(), day(-1), week()),
            "hours_start_in_the_past",
            "Hours can't start before today.",
        ),
        (
            "nine weeks",
            weeks(json!(nine)),
            "hours_too_many_weeks",
            "A schedule can repeat over at most 8 weeks.",
        ),
        (
            "weekday seven",
            weeks(json!([[{ "weekday": 7, "ranges": [range(MORNING)] }]])),
            "hours_unknown_weekday",
            "A day must be one of the seven weekdays.",
        ),
        (
            "day without ranges",
            weeks(json!([[{ "weekday": 1, "ranges": [] }]])),
            "hours_day_without_ranges",
            "A day needs at least one range of hours.",
        ),
        (
            "inverted range",
            weeks(json!([[on_day(1, &[("12:00", "09:00")])]])),
            "hours_range_not_forward",
            "A range of hours must end after it starts.",
        ),
        (
            "overlap",
            weeks(json!([[on_day(
                1,
                &[("09:00", "12:00"), ("11:00", "14:00")]
            )]])),
            "hours_ranges_overlap",
            "Two ranges of hours on the same day overlap.",
        ),
        (
            "all weeks empty",
            weeks(json!([[], []])),
            "hours_no_days_in_any_week",
            "No week has a day with hours. To remove the schedule, send no weeks.",
        ),
        (
            "first week empty",
            weeks(json!([[], [on_day(1, &[MORNING])]])),
            "hours_first_week_without_days",
            "Week 1 has no days with hours. Put the first week that has days first, move the empty weeks to the end, and start one week later for each empty week moved.",
        ),
        (
            "unknown provider",
            body("case", provider_subject(UNKNOWN_ID), day(0), week()),
            "hours_unknown_provider",
            "No such provider.",
        ),
        (
            "provider at another office",
            body("case", provider_subject(CHICAGO_PROVIDER), day(0), week()),
            "hours_provider_not_at_office",
            "That provider is not a member of this office.",
        ),
        (
            "operatory at another office",
            body("case", operatory_subject(CHICAGO_CHAIR), day(0), week()),
            "hours_operatory_not_at_office",
            "That operatory is not at this office.",
        ),
    ]
}

#[tokio::test]
async fn each_refusal_reaches_the_client_as_409_with_its_own_code_and_sentence_and_writes_no_rows()
{
    let world = world().await;
    let owner = world.sign_in(OWNER).await;
    for (label, request, code, sentence) in refusal_cases() {
        let reply = world.hours(&owner, request).await;
        assert_eq!(reply.status, StatusCode::CONFLICT, "{label}");
        assert_eq!(
            reply.json(),
            json!({ "error": code, "message": sentence }),
            "{label}"
        );
    }
    assert_eq!(world.rule_count().await, 0);
    let failed = world
        .audit()
        .await
        .into_iter()
        .filter(|row| row.2 == "failed")
        .count();
    assert_eq!(failed, refusal_cases().len());
}

#[tokio::test]
async fn a_malformed_date_time_or_body_is_a_400_and_an_unknown_office_a_404() {
    let world = world().await;
    let owner = world.sign_in(OWNER).await;
    let mut bad_date = body("date", office_subject(), day(0), week());
    bad_date["starts_on"] = json!("next monday");
    let reply = world.hours(&owner, bad_date).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert_eq!(reply.json()["error"], "invalid_date");
    let bad_time = body(
        "time",
        office_subject(),
        day(0),
        json!([[{ "weekday": 1, "ranges": [{ "starts": "9am", "ends": "12:00" }] }]]),
    );
    let reply = world.hours(&owner, bad_time).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert_eq!(reply.json()["error"], "malformed_body");
    let mut unknown_subject = body("kind", office_subject(), day(0), week());
    unknown_subject["subject"] = json!({ "kind": "building" });
    assert_eq!(
        world.hours(&owner, unknown_subject).await.status,
        StatusCode::BAD_REQUEST
    );
    let mut empty_key = body("", office_subject(), day(0), week());
    empty_key["idempotency_key"] = json!("");
    assert_eq!(
        world.hours(&owner, empty_key).await.json()["error"],
        "empty_idempotency_key"
    );
    let mut elsewhere = body("office", office_subject(), day(0), week());
    elsewhere["office_id"] = json!(UNKNOWN_ID);
    assert_eq!(
        world.hours(&owner, elsewhere).await.status,
        StatusCode::NOT_FOUND
    );
    let anonymous = send(
        &world.app,
        post_json(
            "/api/hours",
            None,
            body("k", office_subject(), day(0), week()),
        ),
    )
    .await;
    assert_eq!(anonymous.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn the_same_key_and_body_replays_the_same_response_with_no_second_effect() {
    let world = world().await;
    let owner = world.sign_in(OWNER).await;
    let request = body("replay", office_subject(), day(0), owners_weeks());
    let first = world.hours(&owner, request.clone()).await;
    assert_eq!(first.status, StatusCode::OK);
    let rows = world
        .rows("SELECT office_id, effective_to, start_time FROM availability_rule")
        .await;
    let second = world.hours(&owner, request).await;
    assert_eq!(second.status, StatusCode::OK);
    assert_eq!(second.body, first.body);
    assert_eq!(
        world
            .rows("SELECT office_id, effective_to, start_time FROM availability_rule")
            .await,
        rows
    );
    assert_eq!(world.audit().await.len(), 1);
}

#[tokio::test]
async fn the_same_key_with_different_weeks_is_refused_and_changes_nothing() {
    let world = world().await;
    let owner = world.sign_in(OWNER).await;
    let first = world
        .hours(
            &owner,
            body("shared", office_subject(), day(0), owners_weeks()),
        )
        .await;
    assert_eq!(first.status, StatusCode::OK);
    let different = world
        .hours(
            &owner,
            body(
                "shared",
                office_subject(),
                day(0),
                json!([[on_day(0, &[MORNING])], [on_day(2, &[MORNING])]]),
            ),
        )
        .await;
    assert_eq!(different.status, StatusCode::CONFLICT);
    assert_eq!(different.json()["error"], "idempotency_key_reused");
    assert_eq!(world.rule_count().await, 6);
}

#[tokio::test]
async fn a_subject_with_an_extra_field_a_missing_kind_or_a_wrong_case_kind_is_refused_and_writes_nothing()
 {
    let world = world().await;
    let owner = world.sign_in(OWNER).await;
    let seven: Vec<Value> = (0..7).map(|offset| on_day(offset, &[MORNING])).collect();
    let first = world
        .hours(
            &owner,
            body("seven", office_subject(), day(0), json!([seven])),
        )
        .await;
    assert_eq!(first.status, StatusCode::OK);
    let rows = world.rule_count().await;
    assert_eq!(rows, 7);
    let subjects = [
        json!({ "kind": "office", "id": CHAIR }),
        json!({ "kind": "office", "extra": 1 }),
        json!({ "kind": "provider", "id": AMY, "extra": 1 }),
        json!({ "kind": "operatory", "id": CHAIR, "extra": 1 }),
        json!({ "id": CHAIR }),
        json!({}),
        json!({ "kind": "Office" }),
        json!({ "kind": "PROVIDER", "id": AMY }),
        json!({ "kind": "provider" }),
    ];
    for (index, subject) in subjects.into_iter().enumerate() {
        let reply = world
            .hours(
                &owner,
                body(&format!("bad-{index}"), subject.clone(), day(7), week()),
            )
            .await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{subject}");
        assert_eq!(reply.json()["error"], "malformed_body", "{subject}");
    }
    assert_eq!(world.rule_count().await, rows);
    assert_eq!(world.audit().await.len(), 1);
}

#[tokio::test]
async fn a_stray_field_inside_an_hours_range_or_day_is_refused_and_writes_nothing() {
    let world = world().await;
    let owner = world.sign_in(OWNER).await;
    let stray_range = json!([[{
        "weekday": weekday_of(0),
        "ranges": [{ "starts": MORNING.0, "ends": MORNING.1, "lunch": "12:00" }],
    }]]);
    let stray_day = json!([[{
        "weekday": weekday_of(0),
        "ranges": [range(MORNING)],
        "closed": false,
    }]]);
    for (key, weeks) in [("stray-range", stray_range), ("stray-day", stray_day)] {
        let reply = world
            .hours(&owner, body(key, office_subject(), day(0), weeks))
            .await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{key}");
        assert_eq!(reply.json()["error"], "malformed_body", "{key}");
    }
    assert_eq!(world.rule_count().await, 0);
    assert_eq!(world.audit().await.len(), 0);
}

#[tokio::test]
async fn setup_office_held_only_at_another_office_is_a_403_through_the_route() {
    let world = world().await;
    world
        .store
        .call(|db| {
            db.conn()
                .execute(
                    "INSERT INTO user_role (id, user_id, role_id, office_id, effective_from) \
                     SELECT '01JA' || hex(randomblob(11)), ?1, id, ?2, '2020-01-01' \
                     FROM role WHERE template_key = 'own'",
                    (DENTIST, CHICAGO_OFFICE),
                )
                .unwrap();
        })
        .await
        .unwrap();
    let dentist = world.sign_in(DENTIST).await;
    for (index, subject) in [
        office_subject(),
        operatory_subject(CHAIR),
        provider_subject(BEN),
    ]
    .into_iter()
    .enumerate()
    {
        let reply = world
            .hours(
                &dentist,
                body(&format!("here-{index}"), subject, day(0), week()),
            )
            .await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN);
    }
    assert_eq!(world.rule_count().await, 0);
    let mut elsewhere = body("there", office_subject(), day(0), week());
    elsewhere["office_id"] = json!(CHICAGO_OFFICE);
    assert_eq!(
        world.hours(&dentist, elsewhere).await.status,
        StatusCode::OK
    );
}

#[tokio::test]
async fn the_audit_row_of_each_subject_names_the_office_the_provider_or_the_operatory() {
    let world = world().await;
    let owner = world.sign_in(OWNER).await;
    for (key, subject) in [
        ("a", office_subject()),
        ("b", provider_subject(AMY)),
        ("c", operatory_subject(CHAIR)),
    ] {
        assert_eq!(
            world
                .hours(&owner, body(key, subject, day(0), week()))
                .await
                .status,
            StatusCode::OK
        );
    }
    let targets = world
        .rows(
            "SELECT target_table, target_id, outcome FROM audit_event \
             WHERE action = 'set_hours' ORDER BY position",
        )
        .await;
    let success = |table: &str, id: &str| {
        (
            table.to_string(),
            Some(id.to_string()),
            "success".to_string(),
        )
    };
    assert_eq!(
        targets,
        vec![
            success("office", OFFICE),
            success("provider", AMY),
            success("operatory", CHAIR)
        ]
    );
}
