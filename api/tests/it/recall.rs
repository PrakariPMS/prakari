use api::app::{AppState, Mode, router};
use api::startup;
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use chrono::{Months, NaiveDate};
use prakari::dates::{date_text, parse_date};
use prakari::demo::{DEMO_BUILDING_ID, DEMO_OFFICE_ID, DEMO_PRACTICE_ID, DEMO_USER_ID};
use prakari::local_time;
use serde_json::{Value, json};
use tower::ServiceExt;

const TECHNICIAN: &str = "01JD0000000000000000009997";
const SECOND_OFFICE: &str = "01JD00000000000000000000B1";
const FIRST_OFFICE_DESK: &str = "01JD0000000000000000009996";
const HEALTHY_ADULT: &str = "Odette Brandvold";
const PERIO_PATIENT: &str = "Perrin Kessler";
const LOW_RISK_ADULT: &str = "Lowell Ahern";
const BOOKED_PATIENT: &str = "Tobias Marchetti";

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

fn request(method: Method, path: &str, cookie: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder().method(method).uri(path);
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    builder.body(Body::empty()).unwrap()
}

fn get(path: &str, cookie: Option<&str>) -> Request<Body> {
    request(Method::GET, path, cookie)
}

fn post(path: &str, cookie: &str) -> Request<Body> {
    request(Method::POST, path, Some(cookie))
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

async fn cookie_for(app: &Router, user_id: &str) -> String {
    let sign_in = Request::builder()
        .method(Method::POST)
        .uri("/api/session")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({ "user_id": user_id }).to_string()))
        .unwrap();
    let reply = send(app, sign_in).await;
    assert_eq!(reply.status, StatusCode::OK);
    reply
        .set_cookie
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

async fn demo() -> (Router, Store, String) {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    let cookie = cookie_for(&app, DEMO_USER_ID).await;
    (app, store, cookie)
}

async fn technician() -> (Router, Store, String) {
    let store = startup::every_day_demo_store().unwrap();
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
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    let cookie = cookie_for(&app, TECHNICIAN).await;
    (app, store, cookie)
}

async fn today(store: &Store) -> NaiveDate {
    store
        .call(|db| local_time::local_today(db, DEMO_OFFICE_ID).unwrap())
        .await
        .unwrap()
}

async fn rows(app: &Router, cookie: &str, path: &str) -> Vec<Value> {
    let reply = send(app, get(path, Some(cookie))).await;
    assert_eq!(reply.status, StatusCode::OK);
    reply.json().as_array().unwrap().clone()
}

fn names(rows: &[Value]) -> Vec<String> {
    rows.iter()
        .map(|row| row["patient_name"].as_str().unwrap().to_string())
        .collect()
}

fn row_for<'a>(rows: &'a [Value], name: &str) -> &'a Value {
    rows.iter().find(|row| row["patient_name"] == name).unwrap()
}

async fn audits(store: &Store, user_id: &str, action: &str) -> Vec<(String, Option<String>)> {
    let user_id = user_id.to_string();
    let action = action.to_string();
    store
        .call(move |db| {
            let mut statement = db
                .conn()
                .prepare(
                    "SELECT outcome, permission FROM audit_event \
                     WHERE user_id = ?1 AND action = ?2 ORDER BY position",
                )
                .unwrap();
            statement
                .query_map([&user_id, &action], |row| Ok((row.get(0)?, row.get(1)?)))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        })
        .await
        .unwrap()
}

#[tokio::test]
async fn due_list_carries_due_date_months_overdue_and_leaves_out_patients_not_yet_due() {
    let (app, store, cookie) = demo().await;
    let today = today(&store).await;
    let due = rows(&app, &cookie, "/api/recall/due").await;
    let healthy = row_for(&due, HEALTHY_ADULT);
    assert_eq!(healthy["months_overdue"], 3);
    assert_eq!(
        healthy["due_date"],
        date_text(
            today
                .checked_sub_months(Months::new(9))
                .unwrap()
                .checked_add_months(Months::new(6))
                .unwrap()
        )
    );
    assert_eq!(
        healthy["last_trigger_date"],
        date_text(today.checked_sub_months(Months::new(9)).unwrap())
    );
    assert_eq!(row_for(&due, PERIO_PATIENT)["months_overdue"], 1);
    assert!(!names(&due).contains(&LOW_RISK_ADULT.to_string()));
}

#[tokio::test]
async fn due_list_keeps_a_patient_with_a_future_visit_and_names_that_visit() {
    let (app, store, cookie) = demo().await;
    let today = today(&store).await;
    let due = rows(&app, &cookie, "/api/recall/due").await;
    let booked = row_for(&due, BOOKED_PATIENT);
    assert_eq!(booked["bookable"], false);
    assert_eq!(
        booked["next_visit"]["date"],
        date_text(today.succ_opt().unwrap())
    );
    assert_eq!(booked["next_visit"]["office_id"], DEMO_OFFICE_ID);
    assert_eq!(booked["next_visit_withheld"], false);
    assert_eq!(row_for(&due, HEALTHY_ADULT)["bookable"], true);
    assert_eq!(row_for(&due, HEALTHY_ADULT)["next_visit"], Value::Null);
    assert_eq!(row_for(&due, HEALTHY_ADULT)["next_visit_withheld"], false);
}

#[tokio::test]
async fn due_list_withholds_a_visit_booked_at_an_office_the_caller_lacks() {
    let (app, store, all_offices_cookie) = demo().await;
    let initial = rows(&app, &all_offices_cookie, "/api/recall/due").await;
    let visit_id = row_for(&initial, BOOKED_PATIENT)["next_visit"]["appointment_id"]
        .as_str()
        .unwrap()
        .to_string();
    let moved_visit = visit_id.clone();
    store
        .call(move |db| {
            let conn = db.conn();
            conn.execute(
                "INSERT INTO office (id, practice_id, building_id, name) \
                 VALUES (?1, ?2, ?3, 'Lakeside')",
                [SECOND_OFFICE, DEMO_PRACTICE_ID, DEMO_BUILDING_ID],
            )
            .unwrap();
            conn.execute(
                "UPDATE appointment SET office_id = ?1 WHERE id = ?2",
                [SECOND_OFFICE, &moved_visit],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO user (id, name) VALUES (?1, 'First Office Desk')",
                [FIRST_OFFICE_DESK],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO user_role (id, user_id, role_id, office_id, effective_from) \
                 SELECT '01JA' || hex(randomblob(11)), ?1, id, ?2, '2020-01-01' \
                 FROM role WHERE template_key = 'fd'",
                [FIRST_OFFICE_DESK, DEMO_OFFICE_ID],
            )
            .unwrap();
        })
        .await
        .unwrap();
    let first_office_cookie = cookie_for(&app, FIRST_OFFICE_DESK).await;
    let due = rows(&app, &first_office_cookie, "/api/recall/due").await;
    let booked = row_for(&due, BOOKED_PATIENT);
    assert_eq!(booked["bookable"], false);
    assert_eq!(booked["next_visit"], Value::Null);
    assert_eq!(booked["next_visit_withheld"], true);
    let healthy = row_for(&due, HEALTHY_ADULT);
    assert_eq!(healthy["bookable"], true);
    assert_eq!(healthy["next_visit"], Value::Null);
    assert_eq!(healthy["next_visit_withheld"], false);
    let unbooked = rows(&app, &first_office_cookie, "/api/recall/unbooked").await;
    assert!(!names(&unbooked).contains(&BOOKED_PATIENT.to_string()));
    let all_due = rows(&app, &all_offices_cookie, "/api/recall/due").await;
    let seen = row_for(&all_due, BOOKED_PATIENT);
    assert_eq!(seen["bookable"], false);
    assert_eq!(seen["next_visit"]["appointment_id"], visit_id);
    assert_eq!(seen["next_visit"]["office_id"], SECOND_OFFICE);
    assert_eq!(seen["next_visit_withheld"], false);
}

#[tokio::test]
async fn unbooked_list_leaves_out_the_patient_with_a_future_visit_and_runs_longest_overdue_first() {
    let (app, _store, cookie) = demo().await;
    let unbooked = names(&rows(&app, &cookie, "/api/recall/unbooked").await);
    assert_eq!(
        unbooked,
        [HEALTHY_ADULT.to_string(), PERIO_PATIENT.to_string()]
    );
}

#[tokio::test]
async fn cancelling_the_future_visit_over_the_api_returns_the_patient_to_the_unbooked_list() {
    let (app, _store, cookie) = demo().await;
    let due = rows(&app, &cookie, "/api/recall/due").await;
    let visit = row_for(&due, BOOKED_PATIENT)["next_visit"]["appointment_id"]
        .as_str()
        .unwrap()
        .to_string();
    let cancel = send(
        &app,
        post(&format!("/api/appointments/{visit}/cancel"), &cookie),
    )
    .await;
    assert_eq!(cancel.status, StatusCode::OK);
    let unbooked = rows(&app, &cookie, "/api/recall/unbooked").await;
    let returned = row_for(&unbooked, BOOKED_PATIENT);
    assert_eq!(returned["bookable"], true);
    assert_eq!(returned["next_visit"], Value::Null);
    assert_eq!(returned["next_visit_withheld"], false);
}

#[tokio::test]
async fn recall_lists_without_a_session_are_unauthorized() {
    let (app, _store, _cookie) = demo().await;
    for path in ["/api/recall/due", "/api/recall/unbooked"] {
        let reply = send(&app, get(path, None)).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    }
}

#[tokio::test]
async fn recall_lists_without_schedule_view_are_forbidden_and_audited_denied() {
    let (app, store, cookie) = technician().await;
    for (path, action) in [
        ("/api/recall/due", "due_recall"),
        ("/api/recall/unbooked", "due_recall_unbooked"),
    ] {
        let reply = send(&app, get(path, Some(&cookie))).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN);
        assert_eq!(reply.json()["error"], "forbidden");
        assert_eq!(
            audits(&store, TECHNICIAN, action).await,
            [("denied".to_string(), Some("schedule.view".to_string()))]
        );
    }
}

fn recall_body(key: &str, interval_months: Option<u32>, kind: &str, restart: bool) -> Value {
    json!({
        "idempotency_key": key,
        "interval_months": interval_months,
        "kind": kind,
        "restart": restart,
    })
}

async fn patient_id_named(app: &Router, cookie: &str, name: &str) -> String {
    row_for(&rows(app, cookie, "/api/recall/due").await, name)["patient_id"]
        .as_str()
        .unwrap()
        .to_string()
}

async fn stored_plan(store: &Store, patient_id: String) -> (Option<i64>, String, Option<String>) {
    store
        .call(move |db| {
            db.conn()
                .query_row(
                    "SELECT recall_interval_months, recall_kind, recall_from FROM patient WHERE id = ?1",
                    [patient_id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .unwrap()
        })
        .await
        .unwrap()
}

async fn command_count(store: &Store, operation: &str) -> i64 {
    let operation = operation.to_string();
    store
        .call(move |db| {
            db.conn()
                .query_row(
                    "SELECT COUNT(*) FROM command WHERE operation = ?1",
                    [operation],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap()
}

async fn desk_and_technician() -> (Router, Store, String, String) {
    let store = startup::every_day_demo_store().unwrap();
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
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    let desk = cookie_for(&app, DEMO_USER_ID).await;
    let technician_cookie = cookie_for(&app, TECHNICIAN).await;
    (app, store, desk, technician_cookie)
}

#[tokio::test]
async fn posting_a_recall_plan_puts_the_interval_the_kind_and_the_counted_from_date_on_the_due_list()
 {
    let (app, store, cookie) = demo().await;
    let before = rows(&app, &cookie, "/api/recall/due").await;
    let healthy = row_for(&before, HEALTHY_ADULT);
    let patient_id = healthy["patient_id"].as_str().unwrap().to_string();
    let counted_from = healthy["last_trigger_date"].as_str().unwrap().to_string();
    let due_on = parse_date(&counted_from)
        .unwrap()
        .checked_add_months(Months::new(3))
        .unwrap();
    let posted = send(
        &app,
        post_json(
            &format!("/api/patients/{patient_id}/recall-plan"),
            &cookie,
            recall_body("plan", Some(3), "perio_maintenance", false),
        ),
    )
    .await;
    assert_eq!(posted.status, StatusCode::OK);
    assert_eq!(posted.json(), json!({ "patient_id": patient_id }));
    let due = rows(&app, &cookie, "/api/recall/due").await;
    let row = row_for(&due, HEALTHY_ADULT);
    assert_eq!(row["interval_months"], 3);
    assert_eq!(row["recall_kind"], "perio_maintenance");
    assert_eq!(row["counted_from"], counted_from);
    assert_eq!(row["due_date"], date_text(due_on));
    assert_eq!(row["last_trigger_date"], counted_from);
    let card = send(
        &app,
        get(
            &format!("/api/patients/{patient_id}/registration"),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(card.status, StatusCode::OK);
    assert_eq!(
        card.json()["recall_plan"],
        json!({
            "interval_months": 3,
            "kind": "perio_maintenance",
            "from": Value::Null,
        })
    );
    assert_eq!(
        stored_plan(&store, patient_id).await,
        (Some(3), "perio_maintenance".to_string(), None)
    );
}

#[tokio::test]
async fn posting_a_recall_plan_with_an_unknown_field_or_kind_is_malformed_and_writes_nothing() {
    let (app, store, cookie) = demo().await;
    let patient_id = patient_id_named(&app, &cookie, HEALTHY_ADULT).await;
    let unknown_field = send(
        &app,
        post_json(
            &format!("/api/patients/{patient_id}/recall-plan"),
            &cookie,
            json!({
                "idempotency_key": "note",
                "interval_months": 3,
                "kind": "prophy",
                "restart": false,
                "note": "ignored",
            }),
        ),
    )
    .await;
    assert_eq!(unknown_field.status, StatusCode::BAD_REQUEST);
    assert_eq!(unknown_field.json(), json!({ "error": "malformed_body" }));
    let unknown_kind = send(
        &app,
        post_json(
            &format!("/api/patients/{patient_id}/recall-plan"),
            &cookie,
            json!({
                "idempotency_key": "kind",
                "interval_months": 3,
                "kind": "adult_prophy",
                "restart": false,
            }),
        ),
    )
    .await;
    assert_eq!(unknown_kind.status, StatusCode::BAD_REQUEST);
    assert_eq!(unknown_kind.json(), json!({ "error": "malformed_body" }));
    assert_eq!(
        stored_plan(&store, patient_id).await,
        (None, "prophy".to_string(), None)
    );
    assert_eq!(command_count(&store, "set_recall_plan").await, 0);
}

#[tokio::test]
async fn posting_an_interval_of_0_or_61_is_refused_with_the_staff_sentence_and_writes_nothing() {
    let (app, store, cookie) = demo().await;
    let patient_id = patient_id_named(&app, &cookie, HEALTHY_ADULT).await;
    for (key, months) in [("zero", 0), ("sixty-one", 61)] {
        let reply = send(
            &app,
            post_json(
                &format!("/api/patients/{patient_id}/recall-plan"),
                &cookie,
                recall_body(key, Some(months), "perio_maintenance", true),
            ),
        )
        .await;
        assert_eq!(reply.status, StatusCode::CONFLICT);
        assert_eq!(
            reply.json(),
            json!({
                "error": "recall_interval_invalid",
                "message": "Enter the recall interval as 1 to 60 months.",
            })
        );
    }
    assert_eq!(
        stored_plan(&store, patient_id).await,
        (None, "prophy".to_string(), None)
    );
    assert_eq!(command_count(&store, "set_recall_plan").await, 0);
    assert!(
        audits(&store, DEMO_USER_ID, "set_recall_plan")
            .await
            .iter()
            .all(|(outcome, _)| outcome == "failed")
    );
}

#[tokio::test]
async fn posting_a_recall_plan_without_patient_edit_is_forbidden_for_a_known_unknown_and_malformed_id()
 {
    let (app, store, desk, technician_cookie) = desk_and_technician().await;
    let known = patient_id_named(&app, &desk, HEALTHY_ADULT).await;
    let ids = [
        (known.as_str(), "known"),
        ("01JD00000000000000000099ZZ", "unknown"),
        ("not-an-id", "malformed"),
    ];
    let mut bodies = Vec::new();
    for (id, key) in ids {
        let reply = send(
            &app,
            post_json(
                &format!("/api/patients/{id}/recall-plan"),
                &technician_cookie,
                recall_body(key, Some(6), "prophy", false),
            ),
        )
        .await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN);
        bodies.push(reply.json());
    }
    assert_eq!(
        bodies,
        [
            json!({ "error": "forbidden" }),
            json!({ "error": "forbidden" }),
            json!({ "error": "forbidden" }),
        ]
    );
    assert_eq!(
        audits(&store, TECHNICIAN, "set_recall_plan").await,
        [
            ("denied".to_string(), Some("patient.edit".to_string())),
            ("denied".to_string(), Some("patient.edit".to_string())),
            ("denied".to_string(), Some("patient.edit".to_string())),
        ]
    );
    assert_eq!(
        stored_plan(&store, known).await,
        (None, "prophy".to_string(), None)
    );
    assert_eq!(command_count(&store, "set_recall_plan").await, 0);
}

#[tokio::test]
async fn reading_a_recall_list_leaves_one_success_audit_row_for_that_list() {
    let (app, store, cookie) = demo().await;
    rows(&app, &cookie, "/api/recall/due").await;
    assert_eq!(
        audits(&store, DEMO_USER_ID, "due_recall").await,
        [("success".to_string(), None)]
    );
    assert!(
        audits(&store, DEMO_USER_ID, "due_recall_unbooked")
            .await
            .is_empty()
    );
}
