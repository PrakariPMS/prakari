use api::app::{AppState, Mode, router};
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use chrono::{FixedOffset, TimeZone};
use prakari::commands::CommandRequest;
use prakari::db::{Clock, Db};
use prakari::patients::{self, NewPatient, NewPerson};
use serde_json::{Value, json};
use tower::ServiceExt;

const PRACTICE: &str = "01JA0000000000000000000001";
const BUILDING: &str = "01JA0000000000000000000002";
const OFFICE: &str = "01JA0000000000000000000003";
const DESK: &str = "01JA0000000000000000000010";
const OWNER: &str = "01JA0000000000000000000011";
const MANAGER: &str = "01JA0000000000000000000012";
const NOTE: &str = "patient called about tomorrow's visit";
const DEADLINE_DAY: &str = "2026-10-31";
const THREE_OPEN_DAYS_AGO: &str = "2026-10-30";
const YESTERDAY: &str = "2026-11-02";
const MISSING_USE: &str = "01JA00000000000000000099ZZ";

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
        .body(Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap()
}

fn sign_in(user_id: &str) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri("/api/session")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(format!(r#"{{"user_id":"{user_id}"}}"#)))
        .unwrap()
}

fn fixed_clock() -> Clock {
    Clock::Fixed(
        FixedOffset::west_opt(6 * 3600)
            .unwrap()
            .with_ymd_and_hms(2026, 11, 3, 20, 0, 0)
            .unwrap(),
    )
}

fn command(key: &str) -> CommandRequest<'_> {
    CommandRequest {
        user_id: DESK,
        idempotency_key: key,
        request_hash: key,
    }
}

fn install(db: &Db) {
    let conn = db.conn();
    conn.execute(
        "INSERT INTO practice (id, name, timezone) VALUES (?1, 'Main Street Dental', 'America/Denver')",
        [PRACTICE],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO building (id, street, city, region, postal_code, timezone) \
         VALUES (?1, '1 Main Street', 'Denver', 'CO', '80202', 'America/Denver')",
        [BUILDING],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO office (id, practice_id, building_id, name) VALUES (?1, ?2, ?3, 'Office')",
        (OFFICE, PRACTICE, BUILDING),
    )
    .unwrap();
    for (id, name, template) in [
        (DESK, "Front Desk", "fd"),
        (OWNER, "Olive Owner", "own"),
        (MANAGER, "Max Manager", "om"),
    ] {
        conn.execute("INSERT INTO user (id, name) VALUES (?1, ?2)", [id, name])
            .unwrap();
        conn.execute(
            "INSERT INTO user_role (id, user_id, role_id, effective_from) \
             SELECT '01JA' || hex(randomblob(11)), ?1, id, '2020-01-01' FROM role WHERE template_key = ?2",
            (id, template),
        )
        .unwrap();
    }
}

async fn office() -> Office {
    let store = Store::spawn(Db::create_prakari_in_memory(fixed_clock()).unwrap());
    store.call(install).await.unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    Office { app, store }
}

async fn cookie(app: &Router, user_id: &str) -> String {
    let reply = send(app, sign_in(user_id)).await;
    assert_eq!(reply.status, StatusCode::OK);
    reply.session_pair()
}

async fn add_patient(store: &Store, first_name: &'static str, last_name: &'static str) -> String {
    store
        .call(move |db| {
            let person_id = patients::create_person(
                db,
                &command(&format!("{first_name}-person")),
                &NewPerson {
                    first_name,
                    last_name,
                    birth_date: None,
                    mobile_phone: None,
                    email: None,
                },
            )
            .unwrap();
            patients::create_patient(
                db,
                &command(&format!("{first_name}-patient")),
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

async fn open_use(
    store: &Store,
    user_id: &'static str,
    patient_id: &str,
    started_on: &'static str,
) -> String {
    let patient_id = patient_id.to_string();
    store
        .call(move |db| {
            let id = prakari::breakglass::open_breakglass(
                db,
                &CommandRequest {
                    user_id,
                    idempotency_key: &format!("open-{started_on}-{user_id}"),
                    request_hash: "open",
                },
                &prakari::breakglass::NewBreakglassUse {
                    patient_id: &patient_id,
                    reason_code: "patient_on_phone",
                    note: NOTE,
                },
            )
            .unwrap();
            db.conn()
                .execute(
                    "UPDATE breakglass_use SET started_at = ?2, expires_at = ?3 WHERE id = ?1",
                    (
                        &id,
                        format!("{started_on}T18:00:00.000Z"),
                        format!("{started_on}T20:00:00.000Z"),
                    ),
                )
                .unwrap();
            id
        })
        .await
        .unwrap()
}

async fn count_rows(store: &Store, table: &'static str) -> i64 {
    store
        .call(move |db| {
            db.conn()
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                    row.get(0)
                })
                .unwrap()
        })
        .await
        .unwrap()
}

fn review_path(use_id: &str) -> String {
    format!("/api/break-glass/{use_id}/review")
}

fn undo_path(use_id: &str) -> String {
    format!("/api/break-glass/{use_id}/review/undo")
}

fn review_body(key: &str) -> Value {
    json!({ "idempotency_key": key, "outcome": "reviewed", "note": "checked with the caller" })
}

fn undo_body(key: &str) -> Value {
    json!({ "idempotency_key": key })
}

async fn listed_ids(office: &Office, cookie: &str) -> Vec<String> {
    let reply = send(&office.app, get("/api/break-glass/reviews", cookie)).await;
    assert_eq!(reply.status, StatusCode::OK);
    reply
        .json()
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_str().unwrap().to_string())
        .collect()
}

fn assert_refused(reply: &Reply, code: &str, message: &str) {
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json(), json!({ "error": code, "message": message }));
}

#[tokio::test]
async fn the_list_marks_a_use_overdue_after_three_counted_days_and_not_at_the_deadline() {
    let office = office().await;
    let patient = add_patient(&office.store, "Grace", "Hopper").await;
    let overdue = open_use(&office.store, DESK, &patient, THREE_OPEN_DAYS_AGO).await;
    let at_deadline = open_use(&office.store, DESK, &patient, DEADLINE_DAY).await;
    let yesterday = open_use(&office.store, DESK, &patient, YESTERDAY).await;
    let owner = cookie(&office.app, OWNER).await;
    let reply = send(&office.app, get("/api/break-glass/reviews", &owner)).await;
    assert_eq!(reply.status, StatusCode::OK);
    let marked: Vec<(String, bool)> = reply
        .json()
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            (
                item["id"].as_str().unwrap().to_string(),
                item["overdue"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        marked,
        vec![(overdue, true), (at_deadline, false), (yesterday, false)]
    );
}

#[tokio::test]
async fn a_listed_use_names_the_user_and_the_patient_and_offers_review_and_flag() {
    let office = office().await;
    let patient = add_patient(&office.store, "Grace", "Hopper").await;
    let id = open_use(&office.store, DESK, &patient, YESTERDAY).await;
    let owner = cookie(&office.app, OWNER).await;
    let reply = send(&office.app, get("/api/break-glass/reviews", &owner)).await;
    assert_eq!(
        reply.json(),
        json!([{
            "id": id,
            "user_id": DESK,
            "user_name": "Front Desk",
            "patient_id": patient,
            "patient_name": "Grace Hopper",
            "reason_code": "patient_on_phone",
            "note": NOTE,
            "started_at": "2026-11-02T18:00:00.000Z",
            "overdue": false,
            "allowed_actions": ["review", "flag"],
        }])
    );
}

#[tokio::test]
async fn a_callers_own_use_is_absent_from_their_list_and_present_in_anothers() {
    let office = office().await;
    let patient = add_patient(&office.store, "Grace", "Hopper").await;
    let managers = open_use(&office.store, MANAGER, &patient, YESTERDAY).await;
    let owner = cookie(&office.app, OWNER).await;
    let manager = cookie(&office.app, MANAGER).await;
    assert_eq!(listed_ids(&office, &manager).await, Vec::<String>::new());
    assert_eq!(listed_ids(&office, &owner).await, vec![managers]);
}

#[tokio::test]
async fn a_caller_without_breakglass_review_cannot_list_or_review() {
    let office = office().await;
    let patient = add_patient(&office.store, "Grace", "Hopper").await;
    let id = open_use(&office.store, MANAGER, &patient, YESTERDAY).await;
    let desk = cookie(&office.app, DESK).await;
    let listed = send(&office.app, get("/api/break-glass/reviews", &desk)).await;
    assert_eq!(listed.status, StatusCode::FORBIDDEN);
    let reviewed = send(
        &office.app,
        post_json(&review_path(&id), &desk, review_body("k")),
    )
    .await;
    assert_eq!(reviewed.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn reviewing_a_reviewed_use_answers_409_already_reviewed() {
    let office = office().await;
    let patient = add_patient(&office.store, "Grace", "Hopper").await;
    let id = open_use(&office.store, DESK, &patient, YESTERDAY).await;
    let owner = cookie(&office.app, OWNER).await;
    let first = send(
        &office.app,
        post_json(&review_path(&id), &owner, review_body("one")),
    )
    .await;
    assert_eq!(first.status, StatusCode::OK);
    let second = send(
        &office.app,
        post_json(&review_path(&id), &owner, review_body("two")),
    )
    .await;
    assert_refused(
        &second,
        "already_reviewed",
        "That use has already been reviewed.",
    );
}

#[tokio::test]
async fn reviewing_your_own_use_answers_409_own_use() {
    let office = office().await;
    let patient = add_patient(&office.store, "Grace", "Hopper").await;
    let id = open_use(&office.store, MANAGER, &patient, YESTERDAY).await;
    let manager = cookie(&office.app, MANAGER).await;
    let reply = send(
        &office.app,
        post_json(&review_path(&id), &manager, review_body("k")),
    )
    .await;
    assert_refused(
        &reply,
        "own_use",
        "You cannot review your own break-glass use.",
    );
}

#[tokio::test]
async fn undoing_another_reviewers_review_answers_409_not_the_reviewer() {
    let office = office().await;
    let patient = add_patient(&office.store, "Grace", "Hopper").await;
    let id = open_use(&office.store, DESK, &patient, YESTERDAY).await;
    let owner = cookie(&office.app, OWNER).await;
    let manager = cookie(&office.app, MANAGER).await;
    send(
        &office.app,
        post_json(&review_path(&id), &owner, review_body("one")),
    )
    .await;
    let reply = send(
        &office.app,
        post_json(&undo_path(&id), &manager, undo_body("undo")),
    )
    .await;
    assert_refused(
        &reply,
        "not_the_reviewer",
        "Only the person who reviewed it can undo the review.",
    );
}

#[tokio::test]
async fn undoing_a_review_made_on_an_earlier_day_answers_409_review_not_today() {
    let office = office().await;
    let patient = add_patient(&office.store, "Grace", "Hopper").await;
    let id = open_use(&office.store, DESK, &patient, YESTERDAY).await;
    let owner = cookie(&office.app, OWNER).await;
    send(
        &office.app,
        post_json(&review_path(&id), &owner, review_body("one")),
    )
    .await;
    office
        .store
        .call({
            let id = id.clone();
            move |db| {
                db.conn()
                    .execute(
                        "UPDATE breakglass_use SET reviewed_at = ?2 WHERE id = ?1",
                        (&id, format!("{YESTERDAY}T18:00:00.000Z")),
                    )
                    .unwrap();
            }
        })
        .await
        .unwrap();
    let reply = send(
        &office.app,
        post_json(&undo_path(&id), &owner, undo_body("undo")),
    )
    .await;
    assert_refused(
        &reply,
        "review_not_today",
        "A review can be undone only on the day it was made.",
    );
}

#[tokio::test]
async fn undoing_an_unreviewed_use_answers_409_not_reviewed() {
    let office = office().await;
    let patient = add_patient(&office.store, "Grace", "Hopper").await;
    let id = open_use(&office.store, DESK, &patient, YESTERDAY).await;
    let owner = cookie(&office.app, OWNER).await;
    let reply = send(
        &office.app,
        post_json(&undo_path(&id), &owner, undo_body("undo")),
    )
    .await;
    assert_refused(&reply, "not_reviewed", "That use has not been reviewed.");
}

#[tokio::test]
async fn reviewing_or_undoing_an_unknown_use_is_not_found_for_a_reviewer() {
    let office = office().await;
    let owner = cookie(&office.app, OWNER).await;
    let review = send(
        &office.app,
        post_json(&review_path(MISSING_USE), &owner, review_body("k")),
    )
    .await;
    assert_eq!(review.status, StatusCode::NOT_FOUND);
    let undo = send(
        &office.app,
        post_json(&undo_path(MISSING_USE), &owner, undo_body("k")),
    )
    .await;
    assert_eq!(undo.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_review_then_its_undo_removes_and_restores_the_use_in_the_list() {
    let office = office().await;
    let patient = add_patient(&office.store, "Grace", "Hopper").await;
    let id = open_use(&office.store, DESK, &patient, YESTERDAY).await;
    let owner = cookie(&office.app, OWNER).await;
    let reviewed = send(
        &office.app,
        post_json(&review_path(&id), &owner, review_body("one")),
    )
    .await;
    assert_eq!(reviewed.status, StatusCode::OK);
    assert_eq!(reviewed.json(), json!({ "id": id }));
    assert_eq!(listed_ids(&office, &owner).await, Vec::<String>::new());
    let undone = send(
        &office.app,
        post_json(&undo_path(&id), &owner, undo_body("undo")),
    )
    .await;
    assert_eq!(undone.status, StatusCode::OK);
    assert_eq!(undone.json(), json!({ "id": id }));
    assert_eq!(listed_ids(&office, &owner).await, vec![id]);
}

#[tokio::test]
async fn a_flag_outcome_removes_the_use_from_the_list_and_stores_flagged_without_a_note() {
    let office = office().await;
    let patient = add_patient(&office.store, "Grace", "Hopper").await;
    let id = open_use(&office.store, DESK, &patient, YESTERDAY).await;
    let owner = cookie(&office.app, OWNER).await;
    let body = json!({ "idempotency_key": "flag", "outcome": "flagged", "note": null });
    let reply = send(&office.app, post_json(&review_path(&id), &owner, body)).await;
    assert_eq!(reply.status, StatusCode::OK);
    let stored: (String, Option<String>) = office
        .store
        .call({
            let id = id.clone();
            move |db| {
                db.conn()
                    .query_row(
                        "SELECT review_state, review_note FROM breakglass_use WHERE id = ?1",
                        [id],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .unwrap()
            }
        })
        .await
        .unwrap();
    assert_eq!(stored, ("flagged".to_string(), None));
    assert_eq!(listed_ids(&office, &owner).await, Vec::<String>::new());
}

#[tokio::test]
async fn the_same_idempotency_key_replays_a_review_without_a_second_write() {
    let office = office().await;
    let patient = add_patient(&office.store, "Grace", "Hopper").await;
    let id = open_use(&office.store, DESK, &patient, YESTERDAY).await;
    let owner = cookie(&office.app, OWNER).await;
    let first = send(
        &office.app,
        post_json(&review_path(&id), &owner, review_body("same")),
    )
    .await;
    assert_eq!(first.status, StatusCode::OK);
    let commands = count_rows(&office.store, "command").await;
    let audits = count_rows(&office.store, "audit_event").await;
    let replay = send(
        &office.app,
        post_json(&review_path(&id), &owner, review_body("same")),
    )
    .await;
    assert_eq!(replay.status, StatusCode::OK);
    assert_eq!(replay.json(), first.json());
    assert_eq!(count_rows(&office.store, "command").await, commands);
    assert_eq!(count_rows(&office.store, "audit_event").await, audits);
}

#[tokio::test]
async fn the_same_idempotency_key_replays_an_undo_without_a_second_write() {
    let office = office().await;
    let patient = add_patient(&office.store, "Grace", "Hopper").await;
    let id = open_use(&office.store, DESK, &patient, YESTERDAY).await;
    let owner = cookie(&office.app, OWNER).await;
    send(
        &office.app,
        post_json(&review_path(&id), &owner, review_body("one")),
    )
    .await;
    let first = send(
        &office.app,
        post_json(&undo_path(&id), &owner, undo_body("undo")),
    )
    .await;
    assert_eq!(first.status, StatusCode::OK);
    let commands = count_rows(&office.store, "command").await;
    let undos = count_rows(&office.store, "breakglass_review_undo").await;
    let replay = send(
        &office.app,
        post_json(&undo_path(&id), &owner, undo_body("undo")),
    )
    .await;
    assert_eq!(replay.status, StatusCode::OK);
    assert_eq!(count_rows(&office.store, "command").await, commands);
    assert_eq!(
        count_rows(&office.store, "breakglass_review_undo").await,
        undos
    );
    assert_eq!(undos, 1);
}

#[tokio::test]
async fn the_review_bodies_refuse_unknown_fields_an_empty_key_and_an_unknown_outcome() {
    let office = office().await;
    let patient = add_patient(&office.store, "Grace", "Hopper").await;
    let id = open_use(&office.store, DESK, &patient, YESTERDAY).await;
    let owner = cookie(&office.app, OWNER).await;
    let bodies = [
        (
            review_path(&id),
            json!({ "idempotency_key": "k", "outcome": "reviewed", "note": null, "extra": 1 }),
            "malformed_body",
        ),
        (
            review_path(&id),
            json!({ "idempotency_key": "k", "outcome": "approved", "note": null }),
            "malformed_body",
        ),
        (
            review_path(&id),
            json!({ "idempotency_key": "", "outcome": "reviewed", "note": null }),
            "empty_idempotency_key",
        ),
        (
            undo_path(&id),
            json!({ "idempotency_key": "k", "extra": 1 }),
            "malformed_body",
        ),
        (
            undo_path(&id),
            json!({ "idempotency_key": "" }),
            "empty_idempotency_key",
        ),
    ];
    for (path, body, error) in bodies {
        let reply = send(&office.app, post_json(&path, &owner, body.clone())).await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{path} {body}");
        assert_eq!(reply.json(), json!({ "error": error }), "{path} {body}");
    }
    assert_eq!(listed_ids(&office, &owner).await, vec![id]);
}

#[tokio::test]
async fn the_permissions_payload_counts_other_users_pending_and_overdue_reviews_without_an_audit_row()
 {
    let office = office().await;
    let patient = add_patient(&office.store, "Grace", "Hopper").await;
    open_use(&office.store, DESK, &patient, THREE_OPEN_DAYS_AGO).await;
    open_use(&office.store, DESK, &patient, YESTERDAY).await;
    open_use(&office.store, MANAGER, &patient, YESTERDAY).await;
    let owner = cookie(&office.app, OWNER).await;
    let manager = cookie(&office.app, MANAGER).await;
    let audits = count_rows(&office.store, "audit_event").await;
    let path = format!("/api/permissions?office_id={OFFICE}");
    let owners = send(&office.app, get(&path, &owner)).await;
    assert_eq!(owners.status, StatusCode::OK);
    assert_eq!(owners.json()["pending_break_glass_reviews"], json!(3));
    assert_eq!(owners.json()["overdue_break_glass_reviews"], json!(1));
    let managers = send(&office.app, get(&path, &manager)).await;
    assert_eq!(managers.json()["pending_break_glass_reviews"], json!(2));
    assert_eq!(managers.json()["overdue_break_glass_reviews"], json!(1));
    assert_eq!(count_rows(&office.store, "audit_event").await, audits);
}

#[tokio::test]
async fn the_permissions_payload_counts_are_zero_for_a_caller_without_breakglass_review() {
    let office = office().await;
    let patient = add_patient(&office.store, "Grace", "Hopper").await;
    open_use(&office.store, MANAGER, &patient, THREE_OPEN_DAYS_AGO).await;
    let desk = cookie(&office.app, DESK).await;
    let audits = count_rows(&office.store, "audit_event").await;
    let path = format!("/api/permissions?office_id={OFFICE}");
    let reply = send(&office.app, get(&path, &desk)).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.json()["pending_break_glass_reviews"], json!(0));
    assert_eq!(reply.json()["overdue_break_glass_reviews"], json!(0));
    assert_eq!(count_rows(&office.store, "audit_event").await, audits);
}
