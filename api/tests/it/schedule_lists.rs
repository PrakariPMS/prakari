use api::app::{AppState, Mode, router};
use api::startup;
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use chrono::{Days, NaiveDate};
use prakari::commands::Reader;
use prakari::dates::date_text;
use prakari::day_book;
use prakari::demo::{DEMO_BUILDING_ID, DEMO_OFFICE_ID, DEMO_PRACTICE_ID, DEMO_USER_ID};
use prakari::local_time;
use serde_json::{Value, json};
use tower::ServiceExt;

const TECHNICIAN: &str = "01JD0000000000000000009997";
const HYGIENE_TYPE: &str = "01JD0000000000000000000051";
const DENTIST: &str = "01JD0000000000000000000030";
const HYGIENIST: &str = "01JD0000000000000000000031";
const CROWN_TYPE: &str = "01JD0000000000000000000053";
const CHAIR: &str = "01JD0000000000000000000041";
const SECOND_OFFICE: &str = "01JD00000000000000000000B1";
const DESK_AT_FIRST_OFFICE: &str = "01JD00000000000000000000C1";
const ROLE_AT_FIRST_OFFICE: &str = "01JD00000000000000000000C2";
const UNKNOWN_VISIT: &str = "01JD00000000000000000000D1";
const VISIT_MINUTES: i64 = 60;
const EARLY_START: &str = "08:00:00";
const LATE_START: &str = "13:00:00";
const REBOOK_START: &str = "10:00:00";
const WEEKS_AHEAD: u64 = 3;

struct Reply {
    status: StatusCode,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }
}

async fn send(app: &Router, request: Request<Body>) -> (Reply, Option<String>) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let cookie = response.headers().get(header::SET_COOKIE).map(|value| {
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
    (Reply { status, body }, cookie)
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

fn post(path: &str, cookie: &str) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri(path)
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap()
}

fn post_empty_json(path: &str, cookie: &str) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap()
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

struct Clinic {
    app: Router,
    store: Store,
    cookie: String,
    open_day: NaiveDate,
    seeded_cancelled: Vec<String>,
    seeded_short_notice: Vec<String>,
}

async fn clinic() -> Clinic {
    let store = startup::every_day_demo_store().unwrap();
    let today = store
        .call(|db| local_time::local_today(db, DEMO_OFFICE_ID).unwrap())
        .await
        .unwrap();
    let first_candidate = today.checked_add_days(Days::new(7 * WEEKS_AHEAD)).unwrap();
    let open_day = store
        .call(move |db| {
            let reader = Reader {
                user_id: DEMO_USER_ID,
            };
            first_candidate
                .iter_days()
                .find(|on| {
                    day_book::day_book(db, &reader, DEMO_OFFICE_ID, *on)
                        .unwrap()
                        .open_hours
                        .is_some()
                })
                .unwrap()
        })
        .await
        .unwrap();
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
                    "UPDATE appointment_type SET provider_role = 'hygienist', \
                     default_minutes = 60, exam_minutes = NULL WHERE id = ?1",
                    [HYGIENE_TYPE],
                )
                .unwrap();
        })
        .await
        .unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    let cookie = sign_in(&app, DEMO_USER_ID).await;
    let mut clinic = Clinic {
        app,
        store,
        cookie,
        open_day,
        seeded_cancelled: Vec::new(),
        seeded_short_notice: Vec::new(),
    };
    clinic.seeded_cancelled = clinic
        .listed_ids(&clinic.cookie, "/api/cancelled-visits")
        .await;
    clinic.seeded_short_notice = clinic.listed_ids(&clinic.cookie, "/api/short-notice").await;
    clinic
}

impl Clinic {
    fn at(&self, time: &str) -> String {
        format!("{}T{time}", date_text(self.open_day))
    }

    async fn patient_ids(&self, count: usize) -> Vec<String> {
        self.store
            .call(move |db| {
                let mut statement = db
                    .conn()
                    .prepare("SELECT id FROM patient ORDER BY id LIMIT ?1")
                    .unwrap();
                statement
                    .query_map([count as i64], |row| row.get(0))
                    .unwrap()
                    .map(Result::unwrap)
                    .collect()
            })
            .await
            .unwrap()
    }

    async fn patient_name(&self, patient_id: &str) -> String {
        let patient_id = patient_id.to_string();
        self.store
            .call(move |db| {
                db.conn()
                    .query_row(
                        "SELECT person.first_name || ' ' || person.last_name FROM patient \
                         JOIN person ON person.id = patient.person_id WHERE patient.id = ?1",
                        [patient_id],
                        |row| row.get(0),
                    )
                    .unwrap()
            })
            .await
            .unwrap()
    }

    async fn book(&self, patient_id: &str, key: &str, time: &str) -> String {
        self.book_for(patient_id, key, time, VISIT_MINUTES).await
    }

    async fn exec(&self, sql: &'static str, parameters: Vec<String>) {
        self.store
            .call(move |db| {
                match parameters.as_slice() {
                    [one] => db.conn().execute(sql, [one]),
                    [first, second, third] => db.conn().execute(sql, [first, second, third]),
                    _ => panic!("exec takes one or three parameters"),
                }
                .unwrap();
            })
            .await
            .unwrap();
    }

    async fn book_for(&self, patient_id: &str, key: &str, time: &str, minutes: i64) -> String {
        let (reply, _) = send(
            &self.app,
            post_json(
                "/api/appointments",
                Some(&self.cookie),
                json!({
                    "idempotency_key": key,
                    "patient_id": patient_id,
                    "office_id": DEMO_OFFICE_ID,
                    "appointment_type_id": HYGIENE_TYPE,
                    "starts_local": self.at(time),
                    "minutes": minutes,
                    "operatory_id": CHAIR,
                    "provider_id": HYGIENIST,
                    "exam_dentist_id": null,
                }),
            ),
        )
        .await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
        reply.json()["appointment_id"].as_str().unwrap().to_string()
    }

    async fn cancel(&self, appointment_id: &str) {
        self.cancel_body(appointment_id, json!({})).await;
    }

    async fn cancel_body(&self, appointment_id: &str, body: Value) {
        let (reply, _) = send(
            &self.app,
            post_json(
                &format!("/api/appointments/{appointment_id}/cancel"),
                Some(&self.cookie),
                body,
            ),
        )
        .await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
    }

    async fn cancelled_visit(&self, patient_id: &str, key: &str, time: &str) -> String {
        let appointment_id = self.book(patient_id, key, time).await;
        self.cancel(&appointment_id).await;
        appointment_id
    }

    fn rebook_body(&self, key: &str, time: &str) -> Value {
        json!({
            "idempotency_key": key,
            "starts_local": self.at(time),
            "minutes": VISIT_MINUTES,
            "operatory_id": CHAIR,
            "provider_id": HYGIENIST,
            "exam_dentist_id": null,
        })
    }

    async fn rebook(&self, cookie: &str, appointment_id: &str, body: Value) -> Reply {
        send(
            &self.app,
            post_json(
                &format!("/api/appointments/{appointment_id}/rebook"),
                Some(cookie),
                body,
            ),
        )
        .await
        .0
    }

    async fn reschedule(&self, cookie: &str, appointment_id: &str, body: Value) -> Reply {
        send(
            &self.app,
            post_json(
                &format!("/api/appointments/{appointment_id}/reschedule"),
                Some(cookie),
                body,
            ),
        )
        .await
        .0
    }

    async fn undo(&self, cookie: &str, appointment_id: &str, event_id: &str) -> Reply {
        send(
            &self.app,
            post_json(
                &format!("/api/appointments/{appointment_id}/undo"),
                Some(cookie),
                json!({ "event_id": event_id }),
            ),
        )
        .await
        .0
    }

    async fn latest_event(&self, appointment_id: &str) -> String {
        self.scalar(
            "SELECT id FROM appointment_event WHERE appointment_id = ?1 \
             ORDER BY position DESC LIMIT 1",
            appointment_id,
        )
        .await
    }

    async fn move_check(&self, cookie: &str, appointment_id: &str) -> Reply {
        let path = format!(
            "/api/appointments/{appointment_id}/move-check?starts_local={}&minutes={VISIT_MINUTES}\
             &operatory_id={CHAIR}&provider_id={HYGIENIST}",
            self.at(LATE_START)
        );
        send(&self.app, get(&path, Some(cookie))).await.0
    }

    async fn command(&self, cookie: &str, path: &str) -> Reply {
        send(&self.app, post_json(path, Some(cookie), json!({})))
            .await
            .0
    }

    async fn list(&self, cookie: &str, path: &str) -> Vec<Value> {
        let (reply, _) = send(&self.app, get(path, Some(cookie))).await;
        assert_eq!(reply.status, StatusCode::OK, "{path}");
        reply.json().as_array().unwrap().clone()
    }

    async fn listed_ids(&self, cookie: &str, path: &str) -> Vec<String> {
        self.list(cookie, path)
            .await
            .iter()
            .map(|row| row["appointment_id"].as_str().unwrap().to_string())
            .collect()
    }

    async fn new_cancelled_ids(&self, cookie: &str) -> Vec<String> {
        let mut ids = self.listed_ids(cookie, "/api/cancelled-visits").await;
        ids.retain(|id| !self.seeded_cancelled.contains(id));
        ids
    }

    async fn new_short_notice_ids(&self, cookie: &str) -> Vec<String> {
        let mut ids = self.listed_ids(cookie, "/api/short-notice").await;
        ids.retain(|id| !self.seeded_short_notice.contains(id));
        ids
    }

    async fn new_cancelled_rows(&self) -> Vec<Value> {
        let mut rows = self.list(&self.cookie, "/api/cancelled-visits").await;
        rows.retain(|row| {
            !self
                .seeded_cancelled
                .contains(&row["appointment_id"].as_str().unwrap().to_string())
        });
        rows
    }

    async fn first_procedure(&self) -> String {
        self.store
            .call(|db| {
                db.conn()
                    .query_row("SELECT id FROM procedure ORDER BY id LIMIT 1", [], |row| {
                        row.get(0)
                    })
                    .unwrap()
            })
            .await
            .unwrap()
    }

    async fn second_office(&self) {
        self.store
            .call(|db| {
                db.conn()
                    .execute(
                        "INSERT INTO office (id, practice_id, building_id, name) \
                         VALUES (?1, ?2, ?3, 'Lakeside')",
                        [SECOND_OFFICE, DEMO_PRACTICE_ID, DEMO_BUILDING_ID],
                    )
                    .unwrap();
            })
            .await
            .unwrap();
    }

    async fn move_to_second_office(&self, appointment_id: &str) {
        let appointment_id = appointment_id.to_string();
        self.store
            .call(move |db| {
                db.conn()
                    .execute(
                        "UPDATE appointment SET office_id = ?1 WHERE id = ?2",
                        [SECOND_OFFICE, &appointment_id],
                    )
                    .unwrap();
            })
            .await
            .unwrap();
    }

    async fn desk_at_first_office(&self, permissions: &[&'static str]) -> String {
        let permissions = permissions.to_vec();
        self.store
            .call(move |db| {
                let conn = db.conn();
                conn.execute(
                    "INSERT INTO user (id, name) VALUES (?1, 'Desk at first office')",
                    [DESK_AT_FIRST_OFFICE],
                )
                .unwrap();
                conn.execute(
                    "INSERT INTO role (id, name) VALUES (?1, 'Desk at first office')",
                    [ROLE_AT_FIRST_OFFICE],
                )
                .unwrap();
                conn.execute(
                    "INSERT INTO user_role (id, user_id, role_id, office_id, effective_from) \
                     VALUES (?1, ?2, ?1, ?3, '2000-01-01')",
                    [ROLE_AT_FIRST_OFFICE, DESK_AT_FIRST_OFFICE, DEMO_OFFICE_ID],
                )
                .unwrap();
                for permission in permissions {
                    conn.execute(
                        "INSERT INTO role_permission (role_id, permission) VALUES (?1, ?2)",
                        [ROLE_AT_FIRST_OFFICE, permission],
                    )
                    .unwrap();
                }
            })
            .await
            .unwrap();
        sign_in(&self.app, DESK_AT_FIRST_OFFICE).await
    }

    async fn technician(&self) -> String {
        self.store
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
        sign_in(&self.app, TECHNICIAN).await
    }

    async fn scalar(&self, sql: &'static str, parameter: &str) -> String {
        let parameter = parameter.to_string();
        self.store
            .call(move |db| {
                db.conn()
                    .query_row(sql, [parameter], |row| row.get::<_, String>(0))
                    .unwrap()
            })
            .await
            .unwrap()
    }

    async fn optional_text(&self, sql: &'static str, parameter: &str) -> Option<String> {
        let parameter = parameter.to_string();
        self.store
            .call(move |db| {
                db.conn()
                    .query_row(sql, [parameter], |row| row.get::<_, Option<String>>(0))
                    .unwrap()
            })
            .await
            .unwrap()
    }

    async fn count_for(&self, sql: &'static str, parameter: &str) -> i64 {
        let parameter = parameter.to_string();
        self.store
            .call(move |db| {
                db.conn()
                    .query_row(sql, [parameter], |row| row.get(0))
                    .unwrap()
            })
            .await
            .unwrap()
    }

    async fn count(&self, sql: &'static str) -> i64 {
        self.store
            .call(move |db| db.conn().query_row(sql, [], |row| row.get(0)).unwrap())
            .await
            .unwrap()
    }

    async fn audits(&self, user_id: &str, action: &str) -> Vec<(String, Option<String>)> {
        let user_id = user_id.to_string();
        let action = action.to_string();
        self.store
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
}

#[tokio::test]
async fn the_cancelled_list_gives_every_field_of_every_row_and_rebook_only_where_the_table_allows_it()
 {
    let clinic = clinic().await;
    clinic.second_office().await;
    let patients = clinic.patient_ids(3).await;
    let cancelled = clinic
        .book(&patients[0], "book-cancelled", EARLY_START)
        .await;
    clinic
        .cancel_body(&cancelled, json!({ "reason": "schedule_conflict" }))
        .await;
    let missed = clinic
        .book_for(&patients[1], "book-missed", LATE_START, 45)
        .await;
    clinic
        .exec(
            "UPDATE appointment SET status = 'no-show', office_id = ?2, appointment_type_id = ?3 \
             WHERE id = ?1",
            vec![
                missed.clone(),
                SECOND_OFFICE.to_string(),
                CROWN_TYPE.to_string(),
            ],
        )
        .await;
    let untyped = clinic
        .cancelled_visit(&patients[2], "book-untyped", "15:00:00")
        .await;
    clinic
        .exec(
            "UPDATE appointment SET appointment_type_id = NULL WHERE id = ?1",
            vec![untyped.clone()],
        )
        .await;
    clinic
        .book(&patients[0], "still-booked", REBOOK_START)
        .await;
    let day = date_text(clinic.open_day);
    let expected = |visit: &str, patient: &str, row: ExpectedRow| {
        json!({
            "appointment_id": visit,
            "chart_id": row.chart_id,
            "patient_id": patient,
            "patient_name": row.patient_name,
            "office_id": row.office_id,
            "starts_local": format!("{day}T{}", row.starts),
            "ends_local": format!("{day}T{}", row.ends),
            "status": row.status,
            "cancel_reason": row.cancel_reason,
            "appointment_type_id": row.type_id,
            "allowed_actions": row.actions,
        })
    };
    let identity = |visit: String, patient: String| {
        let clinic = &clinic;
        async move {
            (
                clinic
                    .scalar("SELECT chart_id FROM appointment WHERE id = ?1", &visit)
                    .await,
                clinic.patient_name(&patient).await,
            )
        }
    };
    let (chart_0, name_0) = identity(cancelled.clone(), patients[0].clone()).await;
    let (chart_1, name_1) = identity(missed.clone(), patients[1].clone()).await;
    let (chart_2, name_2) = identity(untyped.clone(), patients[2].clone()).await;
    assert_eq!(
        clinic.new_cancelled_rows().await,
        [
            expected(
                &cancelled,
                &patients[0],
                ExpectedRow {
                    chart_id: chart_0,
                    patient_name: name_0,
                    office_id: DEMO_OFFICE_ID,
                    starts: EARLY_START,
                    ends: "09:00:00",
                    status: "cancelled",
                    cancel_reason: json!("schedule_conflict"),
                    type_id: json!(HYGIENE_TYPE),
                    actions: json!(["rebook"]),
                }
            ),
            expected(
                &missed,
                &patients[1],
                ExpectedRow {
                    chart_id: chart_1,
                    patient_name: name_1,
                    office_id: SECOND_OFFICE,
                    starts: LATE_START,
                    ends: "13:45:00",
                    status: "no-show",
                    cancel_reason: Value::Null,
                    type_id: json!(CROWN_TYPE),
                    actions: json!(["rebook"]),
                }
            ),
            expected(
                &untyped,
                &patients[2],
                ExpectedRow {
                    chart_id: chart_2,
                    patient_name: name_2,
                    office_id: DEMO_OFFICE_ID,
                    starts: "15:00:00",
                    ends: "16:00:00",
                    status: "cancelled",
                    cancel_reason: Value::Null,
                    type_id: Value::Null,
                    actions: json!([]),
                }
            ),
        ]
    );
}

struct ExpectedRow {
    chart_id: String,
    patient_name: String,
    office_id: &'static str,
    starts: &'static str,
    ends: &'static str,
    status: &'static str,
    cancel_reason: Value,
    type_id: Value,
    actions: Value,
}

#[tokio::test]
async fn a_cancel_with_an_unknown_reason_or_an_unknown_field_is_a_bad_request_and_the_visit_stays_scheduled()
 {
    let clinic = clinic().await;
    let patient = clinic.patient_ids(1).await.remove(0);
    let visit = clinic.book(&patient, "stay-booked", EARLY_START).await;
    let events_before = clinic
        .count_for(
            "SELECT COUNT(*) FROM appointment_event WHERE appointment_id = ?1",
            &visit,
        )
        .await;
    for body in [
        json!({ "reason": "vacation" }),
        json!({ "reason": "schedule_conflict", "note": "no" }),
    ] {
        let (reply, _) = send(
            &clinic.app,
            post_json(
                &format!("/api/appointments/{visit}/cancel"),
                Some(&clinic.cookie),
                body,
            ),
        )
        .await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST);
        assert_eq!(reply.json()["error"], "malformed_body");
        assert_eq!(
            clinic
                .scalar("SELECT status FROM appointment WHERE id = ?1", &visit)
                .await,
            "scheduled"
        );
        assert_eq!(
            clinic
                .count_for(
                    "SELECT COUNT(*) FROM appointment_event WHERE appointment_id = ?1 AND type = 'cancelled'",
                    &visit,
                )
                .await,
            0
        );
        assert_eq!(
            clinic
                .count_for(
                    "SELECT COUNT(*) FROM appointment_event WHERE appointment_id = ?1",
                    &visit,
                )
                .await,
            events_before
        );
        assert_eq!(
            clinic
                .count_for(
                    "SELECT COUNT(*) FROM audit_event WHERE action = 'cancel_appointment' AND target_id = ?1",
                    &visit,
                )
                .await,
            0
        );
    }
}

#[tokio::test]
async fn a_cancel_with_no_body_still_cancels_with_no_reason() {
    let clinic = clinic().await;
    let patients = clinic.patient_ids(3).await;
    let bare = clinic.book(&patients[0], "no-header", EARLY_START).await;
    let empty_json = clinic.book(&patients[1], "empty-json", LATE_START).await;
    let null_reason = clinic.book(&patients[2], "null-reason", "15:00:00").await;
    let requests = [
        post(&format!("/api/appointments/{bare}/cancel"), &clinic.cookie),
        post_empty_json(
            &format!("/api/appointments/{empty_json}/cancel"),
            &clinic.cookie,
        ),
        post_json(
            &format!("/api/appointments/{null_reason}/cancel"),
            Some(&clinic.cookie),
            json!({ "reason": null }),
        ),
    ];
    for request in requests {
        let (reply, _) = send(&clinic.app, request).await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
    }
    for visit in [&bare, &empty_json, &null_reason] {
        let row = clinic
            .new_cancelled_rows()
            .await
            .into_iter()
            .find(|row| row["appointment_id"] == *visit)
            .unwrap();
        assert_eq!(row["status"], "cancelled");
        assert_eq!(row.get("cancel_reason"), Some(&Value::Null));
        assert_eq!(
            clinic
                .optional_text(
                    "SELECT reason FROM appointment_event WHERE appointment_id = ?1 AND type = 'cancelled'",
                    visit,
                )
                .await,
            None
        );
    }
}

#[tokio::test]
async fn rebooking_a_cancelled_visit_places_a_new_visit_and_takes_the_old_one_off_the_cancelled_list()
 {
    let clinic = clinic().await;
    let patient = clinic.patient_ids(1).await.remove(0);
    let old = clinic
        .cancelled_visit(&patient, "book-then-cancel", EARLY_START)
        .await;
    assert_eq!(
        clinic.new_cancelled_ids(&clinic.cookie).await,
        std::slice::from_ref(&old)
    );
    let reply = clinic
        .rebook(
            &clinic.cookie,
            &old,
            clinic.rebook_body("rebook-once", REBOOK_START),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
    let body = reply.json();
    let new = body["appointment_id"].as_str().unwrap().to_string();
    assert_ne!(new, old);
    assert_eq!(body["event_id"].as_str().unwrap().len(), 26);
    assert_eq!(
        clinic
            .scalar(
                "SELECT replaces_appointment_id FROM appointment WHERE id = ?1",
                &new
            )
            .await,
        old
    );
    assert_eq!(
        clinic
            .scalar("SELECT starts_local FROM appointment WHERE id = ?1", &new)
            .await,
        clinic.at(REBOOK_START)
    );
    assert_eq!(
        clinic
            .scalar("SELECT status FROM appointment WHERE id = ?1", &new)
            .await,
        "scheduled"
    );
    assert_eq!(
        clinic
            .scalar(
                "SELECT appointment_type_id FROM appointment WHERE id = ?1",
                &new
            )
            .await,
        HYGIENE_TYPE
    );
    assert_eq!(
        clinic
            .scalar("SELECT status FROM appointment WHERE id = ?1", &old)
            .await,
        "cancelled"
    );
    assert!(clinic.new_cancelled_ids(&clinic.cookie).await.is_empty());
}

#[tokio::test]
async fn rebooking_a_visit_that_already_has_a_replacement_is_refused_and_books_nothing() {
    let clinic = clinic().await;
    let patient = clinic.patient_ids(1).await.remove(0);
    let old = clinic
        .cancelled_visit(&patient, "book-then-cancel", EARLY_START)
        .await;
    let first = clinic
        .rebook(
            &clinic.cookie,
            &old,
            clinic.rebook_body("rebook-first", REBOOK_START),
        )
        .await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.json());
    let before = clinic.count("SELECT COUNT(*) FROM appointment").await;
    let second = clinic
        .rebook(
            &clinic.cookie,
            &old,
            clinic.rebook_body("rebook-second", LATE_START),
        )
        .await;
    assert_eq!(second.status, StatusCode::CONFLICT, "{}", second.json());
    assert_eq!(second.json()["error"], "already_replaced");
    assert_eq!(
        second.json()["message"],
        "That visit has already been rebooked."
    );
    assert_eq!(
        clinic.count("SELECT COUNT(*) FROM appointment").await,
        before
    );
}

#[tokio::test]
async fn rebooking_into_a_slot_another_visit_holds_is_refused_and_leaves_the_visit_on_the_cancelled_list()
 {
    let clinic = clinic().await;
    let patients = clinic.patient_ids(2).await;
    let old = clinic
        .cancelled_visit(&patients[0], "book-then-cancel", EARLY_START)
        .await;
    clinic.book(&patients[1], "holder", REBOOK_START).await;
    let reply = clinic
        .rebook(
            &clinic.cookie,
            &old,
            clinic.rebook_body("rebook-into-holder", REBOOK_START),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.json());
    assert_eq!(reply.json()["error"], "resource_already_reserved");
    assert_eq!(clinic.new_cancelled_ids(&clinic.cookie).await, [old]);
}

#[tokio::test]
async fn replaying_a_rebook_key_returns_the_stored_visit_and_a_changed_body_under_that_key_is_rejected()
 {
    let clinic = clinic().await;
    let patient = clinic.patient_ids(1).await.remove(0);
    let old = clinic
        .cancelled_visit(&patient, "book-then-cancel", EARLY_START)
        .await;
    let first = clinic
        .rebook(
            &clinic.cookie,
            &old,
            clinic.rebook_body("rebook-key", REBOOK_START),
        )
        .await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.json());
    let before = clinic.count("SELECT COUNT(*) FROM appointment").await;
    let replay = clinic
        .rebook(
            &clinic.cookie,
            &old,
            clinic.rebook_body("rebook-key", REBOOK_START),
        )
        .await;
    assert_eq!(replay.status, StatusCode::OK, "{}", replay.json());
    assert_eq!(
        replay.json()["appointment_id"],
        first.json()["appointment_id"]
    );
    assert_eq!(replay.json()["event_id"], first.json()["event_id"]);
    let changed = clinic
        .rebook(
            &clinic.cookie,
            &old,
            clinic.rebook_body("rebook-key", LATE_START),
        )
        .await;
    assert_eq!(changed.status, StatusCode::CONFLICT);
    assert_eq!(changed.json()["error"], "idempotency_key_reused");
    assert_eq!(
        clinic.count("SELECT COUNT(*) FROM appointment").await,
        before
    );
}

#[tokio::test]
async fn rebooking_with_an_empty_key_is_rejected_and_a_malformed_body_is_rejected() {
    let clinic = clinic().await;
    let patient = clinic.patient_ids(1).await.remove(0);
    let old = clinic
        .cancelled_visit(&patient, "book-then-cancel", EARLY_START)
        .await;
    let empty = clinic
        .rebook(&clinic.cookie, &old, clinic.rebook_body("", REBOOK_START))
        .await;
    assert_eq!(empty.status, StatusCode::BAD_REQUEST);
    assert_eq!(empty.json()["error"], "empty_idempotency_key");
    let malformed = clinic
        .rebook(&clinic.cookie, &old, json!({ "idempotency_key": "k" }))
        .await;
    assert_eq!(malformed.status, StatusCode::BAD_REQUEST);
    assert_eq!(malformed.json()["error"], "malformed_body");
}

#[tokio::test]
async fn the_new_routes_without_a_session_are_unauthorized() {
    let clinic = clinic().await;
    for path in ["/api/short-notice", "/api/cancelled-visits"] {
        let (reply, _) = send(&clinic.app, get(path, None)).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{path}");
    }
    let (reply, _) = send(
        &clinic.app,
        post_json(
            "/api/appointments/anything/rebook",
            None,
            clinic.rebook_body("k", REBOOK_START),
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn the_new_lists_without_schedule_view_are_forbidden_and_audited_denied() {
    let clinic = clinic().await;
    let cookie = clinic.technician().await;
    for (path, action) in [
        ("/api/short-notice", "short_notice"),
        ("/api/cancelled-visits", "cancelled_list"),
    ] {
        let (reply, _) = send(&clinic.app, get(path, Some(&cookie))).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{path}");
        assert_eq!(reply.json()["error"], "forbidden");
        assert_eq!(
            clinic.audits(TECHNICIAN, action).await,
            [("denied".to_string(), Some("schedule.view".to_string()))]
        );
    }
}

#[tokio::test]
async fn rebooking_without_schedule_book_is_forbidden_and_audited_denied_and_books_nothing() {
    let clinic = clinic().await;
    let patient = clinic.patient_ids(1).await.remove(0);
    let old = clinic
        .cancelled_visit(&patient, "book-then-cancel", EARLY_START)
        .await;
    let viewer = clinic.desk_at_first_office(&["schedule.view"]).await;
    let before = clinic.count("SELECT COUNT(*) FROM appointment").await;
    let reply = clinic
        .rebook(
            &viewer,
            &old,
            clinic.rebook_body("rebook-denied", REBOOK_START),
        )
        .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.json()["error"], "forbidden");
    assert_eq!(
        clinic.count("SELECT COUNT(*) FROM appointment").await,
        before
    );
    assert_eq!(
        clinic
            .audits(DESK_AT_FIRST_OFFICE, "rebook_appointment")
            .await,
        [("denied".to_string(), Some("schedule.book".to_string()))]
    );
}

#[tokio::test]
async fn each_new_list_read_leaves_one_success_audit_row_for_that_list() {
    let clinic = clinic().await;
    let short_notice_before = clinic.audits(DEMO_USER_ID, "short_notice").await.len();
    let cancelled_before = clinic.audits(DEMO_USER_ID, "cancelled_list").await.len();
    clinic.list(&clinic.cookie, "/api/short-notice").await;
    let short_notice = clinic.audits(DEMO_USER_ID, "short_notice").await;
    assert_eq!(short_notice.len(), short_notice_before + 1);
    assert_eq!(short_notice.last().unwrap(), &("success".to_string(), None));
    assert_eq!(
        clinic.audits(DEMO_USER_ID, "cancelled_list").await.len(),
        cancelled_before
    );
    clinic.list(&clinic.cookie, "/api/cancelled-visits").await;
    let cancelled = clinic.audits(DEMO_USER_ID, "cancelled_list").await;
    assert_eq!(cancelled.len(), cancelled_before + 1);
    assert_eq!(cancelled.last().unwrap(), &("success".to_string(), None));
    assert_eq!(
        clinic.audits(DEMO_USER_ID, "short_notice").await.len(),
        short_notice_before + 1
    );
}

#[tokio::test]
async fn short_notice_lists_scheduled_asap_visits_in_time_order_with_their_items() {
    let clinic = clinic().await;
    let patients = clinic.patient_ids(3).await;
    let late = clinic.book(&patients[0], "late", LATE_START).await;
    let early = clinic.book(&patients[1], "early", EARLY_START).await;
    let plain = clinic.book(&patients[2], "plain", REBOOK_START).await;
    let cancelled_asap = clinic
        .cancelled_visit(&patients[2], "cancelled-asap", "15:00:00")
        .await;
    let procedure = clinic.first_procedure().await;
    let (late_flag, early_flag, cancelled_flag, early_item) = (
        late.clone(),
        early.clone(),
        cancelled_asap.clone(),
        early.clone(),
    );
    let procedure_for_item = procedure.clone();
    clinic
        .store
        .call(move |db| {
            for id in [late_flag, early_flag, cancelled_flag] {
                db.conn()
                    .execute("UPDATE appointment SET asap = 1 WHERE id = ?1", [id])
                    .unwrap();
            }
            db.conn()
                .execute(
                    "INSERT INTO appointment_item (id, position, appointment_id, procedure_id) \
                     SELECT '01JD00000000000000000000E2', COALESCE(MAX(position), 0) + 1, ?1, ?2 \
                     FROM appointment_item",
                    [early_item, procedure_for_item],
                )
                .unwrap();
        })
        .await
        .unwrap();
    let mut rows = clinic.list(&clinic.cookie, "/api/short-notice").await;
    rows.retain(|row| {
        !clinic
            .seeded_short_notice
            .contains(&row["appointment_id"].as_str().unwrap().to_string())
    });
    let ids: Vec<&str> = rows
        .iter()
        .map(|row| row["appointment_id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [early.as_str(), late.as_str()]);
    assert!(!ids.contains(&plain.as_str()));
    assert_eq!(rows[0]["office_id"], DEMO_OFFICE_ID);
    assert_eq!(rows[0]["starts_local"], clinic.at(EARLY_START));
    assert_eq!(
        rows[0]["chart_id"],
        clinic
            .scalar("SELECT chart_id FROM appointment WHERE id = ?1", &early)
            .await
    );
    assert_eq!(
        rows[0]["items"],
        json!([{ "plan_item_id": null, "procedure_id": procedure }])
    );
    assert_eq!(rows[1]["items"], json!([]));
}

#[tokio::test]
async fn short_notice_items_leave_out_a_procedure_entered_in_error() {
    let clinic = clinic().await;
    let patients = clinic.patient_ids(1).await;
    let visit = clinic.book(&patients[0], "asap", EARLY_START).await;
    let (live, wrong) = clinic
        .store
        .call(|db| {
            let ids: Vec<String> = db
                .conn()
                .prepare("SELECT id FROM procedure ORDER BY id LIMIT 2")
                .unwrap()
                .query_map([], |row| row.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect();
            (ids[0].clone(), ids[1].clone())
        })
        .await
        .unwrap();
    let (visit_id, live_id, wrong_id) = (visit.clone(), live.clone(), wrong.clone());
    clinic
        .store
        .call(move |db| {
            db.conn()
                .execute("UPDATE appointment SET asap = 1 WHERE id = ?1", [&visit_id])
                .unwrap();
            for (item_id, procedure_id) in [
                ("01JD00000000000000000000E3", &live_id),
                ("01JD00000000000000000000E4", &wrong_id),
            ] {
                db.conn()
                    .execute(
                        "INSERT INTO appointment_item (id, position, appointment_id, procedure_id) \
                         SELECT ?1, COALESCE(MAX(position), 0) + 1, ?2, ?3 FROM appointment_item",
                        [item_id, &visit_id, procedure_id],
                    )
                    .unwrap();
            }
            db.conn()
                .execute(
                    "UPDATE procedure SET status = 'entered_in_error' WHERE id = ?1",
                    [&wrong_id],
                )
                .unwrap();
        })
        .await
        .unwrap();
    let rows = clinic.list(&clinic.cookie, "/api/short-notice").await;
    let row = rows
        .iter()
        .find(|row| row["appointment_id"] == visit.as_str())
        .unwrap();
    assert_eq!(
        row["items"],
        json!([{ "plan_item_id": null, "procedure_id": live }])
    );
}

#[tokio::test]
async fn a_caller_at_one_office_reads_no_other_office_rows_from_any_of_the_schedule_lists() {
    let clinic = clinic().await;
    clinic.second_office().await;
    let patients = clinic.patient_ids(2).await;
    let here_cancelled = clinic
        .cancelled_visit(&patients[0], "cancelled-here", EARLY_START)
        .await;
    let there_cancelled = clinic
        .cancelled_visit(&patients[1], "cancelled-there", LATE_START)
        .await;
    let here_asap = clinic.book(&patients[0], "asap-here", REBOOK_START).await;
    let there_asap = clinic.book(&patients[1], "asap-there", "15:00:00").await;
    clinic.move_to_second_office(&there_cancelled).await;
    clinic.move_to_second_office(&there_asap).await;
    let (flag_here, flag_there) = (here_asap.clone(), there_asap.clone());
    clinic
        .store
        .call(move |db| {
            for id in [flag_here, flag_there] {
                db.conn()
                    .execute("UPDATE appointment SET asap = 1 WHERE id = ?1", [id])
                    .unwrap();
            }
        })
        .await
        .unwrap();
    let desk = clinic.desk_at_first_office(&["schedule.view"]).await;
    let everywhere = clinic.new_cancelled_ids(&clinic.cookie).await;
    assert_eq!(
        everywhere,
        [here_cancelled.clone(), there_cancelled.clone()]
    );
    assert_eq!(clinic.new_cancelled_ids(&desk).await, [here_cancelled]);
    assert_eq!(
        clinic.new_short_notice_ids(&clinic.cookie).await,
        [here_asap.clone(), there_asap]
    );
    assert_eq!(clinic.new_short_notice_ids(&desk).await, [here_asap]);
}

#[tokio::test]
async fn a_caller_at_one_office_reads_no_other_office_patients_from_the_recall_lists() {
    let clinic = clinic().await;
    clinic.second_office().await;
    let moved = clinic
        .list(&clinic.cookie, "/api/recall/unbooked")
        .await
        .first()
        .unwrap()["patient_id"]
        .as_str()
        .unwrap()
        .to_string();
    let moved_for_update = moved.clone();
    clinic
        .store
        .call(move |db| {
            db.conn()
                .execute(
                    "UPDATE patient SET home_office_id = ?1 WHERE id = ?2",
                    [SECOND_OFFICE, &moved_for_update],
                )
                .unwrap();
        })
        .await
        .unwrap();
    let desk = clinic.desk_at_first_office(&["schedule.view"]).await;
    for path in ["/api/recall/due", "/api/recall/unbooked"] {
        let everyone = clinic.list(&clinic.cookie, path).await;
        let at_desk = clinic.list(&desk, path).await;
        let patient_ids = |rows: &[Value]| -> Vec<String> {
            rows.iter()
                .map(|row| row["patient_id"].as_str().unwrap().to_string())
                .collect()
        };
        assert!(patient_ids(&everyone).contains(&moved), "{path}");
        assert!(!patient_ids(&at_desk).contains(&moved), "{path}");
        assert_eq!(
            patient_ids(&at_desk).len() + 1,
            patient_ids(&everyone).len(),
            "{path}"
        );
    }
}

#[tokio::test]
async fn rebooking_a_visit_at_an_office_the_caller_lacks_is_refused_exactly_like_an_unknown_visit()
{
    let clinic = clinic().await;
    clinic.second_office().await;
    let patient = clinic.patient_ids(1).await.remove(0);
    let there = clinic
        .cancelled_visit(&patient, "cancelled-there", EARLY_START)
        .await;
    clinic.move_to_second_office(&there).await;
    let desk = clinic
        .desk_at_first_office(&["schedule.view", "schedule.book"])
        .await;
    let before = clinic.count("SELECT COUNT(*) FROM appointment").await;
    let at_other_office = clinic
        .rebook(
            &desk,
            &there,
            clinic.rebook_body("rebook-there", REBOOK_START),
        )
        .await;
    let unknown = clinic
        .rebook(
            &desk,
            UNKNOWN_VISIT,
            clinic.rebook_body("rebook-unknown", REBOOK_START),
        )
        .await;
    assert_eq!(at_other_office.status, StatusCode::FORBIDDEN);
    assert_eq!(unknown.status, StatusCode::FORBIDDEN);
    assert_eq!(at_other_office.body, unknown.body);
    assert_eq!(
        clinic.count("SELECT COUNT(*) FROM appointment").await,
        before
    );
    let anywhere = clinic
        .rebook(
            &clinic.cookie,
            UNKNOWN_VISIT,
            clinic.rebook_body("rebook-unknown-everywhere", REBOOK_START),
        )
        .await;
    assert_eq!(anywhere.status, StatusCode::NOT_FOUND);
    assert_eq!(anywhere.json()["error"], "not_found");
}

#[tokio::test]
async fn rescheduling_a_visit_at_an_office_the_caller_lacks_is_refused_exactly_like_an_unknown_visit()
 {
    let clinic = clinic().await;
    clinic.second_office().await;
    let patient = clinic.patient_ids(1).await.remove(0);
    let there = clinic.book(&patient, "book-there", EARLY_START).await;
    clinic.move_to_second_office(&there).await;
    let desk = clinic
        .desk_at_first_office(&["schedule.view", "schedule.book"])
        .await;
    let at_other_office = clinic
        .reschedule(
            &desk,
            &there,
            clinic.rebook_body("move-there", REBOOK_START),
        )
        .await;
    let unknown = clinic
        .reschedule(
            &desk,
            UNKNOWN_VISIT,
            clinic.rebook_body("move-unknown", LATE_START),
        )
        .await;
    assert_eq!(at_other_office.status, StatusCode::FORBIDDEN);
    assert_eq!(unknown.status, StatusCode::FORBIDDEN);
    assert_eq!(at_other_office.body, unknown.body);
    let anywhere = clinic
        .reschedule(
            &clinic.cookie,
            UNKNOWN_VISIT,
            clinic.rebook_body("move-unknown-everywhere", LATE_START),
        )
        .await;
    assert_eq!(anywhere.status, StatusCode::NOT_FOUND);
    assert_eq!(anywhere.json()["error"], "not_found");
}

#[tokio::test]
async fn a_visit_command_at_an_office_the_caller_lacks_is_refused_exactly_like_an_unknown_visit() {
    let clinic = clinic().await;
    clinic.second_office().await;
    let patient = clinic.patient_ids(1).await.remove(0);
    let there = clinic.book(&patient, "book-there", EARLY_START).await;
    clinic.move_to_second_office(&there).await;
    let desk = clinic
        .desk_at_first_office(&["schedule.view", "schedule.book", "schedule.flow"])
        .await;
    for action in [
        "arrive",
        "seat",
        "check-out",
        "confirm",
        "left-message",
        "no-show",
        "cancel",
    ] {
        let at_other_office = clinic
            .command(&desk, &format!("/api/appointments/{there}/{action}"))
            .await;
        let unknown = clinic
            .command(
                &desk,
                &format!("/api/appointments/{UNKNOWN_VISIT}/{action}"),
            )
            .await;
        assert_eq!(at_other_office.status, StatusCode::FORBIDDEN, "{action}");
        assert_eq!(unknown.status, StatusCode::FORBIDDEN, "{action}");
        assert_eq!(at_other_office.body, unknown.body, "{action}");
        let anywhere = clinic
            .command(
                &clinic.cookie,
                &format!("/api/appointments/{UNKNOWN_VISIT}/{action}"),
            )
            .await;
        assert_eq!(anywhere.status, StatusCode::NOT_FOUND, "{action}");
    }
}

#[tokio::test]
async fn move_check_on_a_visit_at_an_office_the_caller_lacks_is_refused_exactly_like_an_unknown_visit()
 {
    let clinic = clinic().await;
    clinic.second_office().await;
    let patient = clinic.patient_ids(1).await.remove(0);
    let there = clinic.book(&patient, "book-there", EARLY_START).await;
    let here = clinic.book(&patient, "book-here", "15:00:00").await;
    clinic.move_to_second_office(&there).await;
    let desk = clinic
        .desk_at_first_office(&["schedule.view", "schedule.book"])
        .await;
    let at_other_office = clinic.move_check(&desk, &there).await;
    let unknown = clinic.move_check(&desk, UNKNOWN_VISIT).await;
    assert_eq!(at_other_office.status, StatusCode::FORBIDDEN);
    assert_eq!(unknown.status, StatusCode::FORBIDDEN);
    assert_eq!(at_other_office.body, unknown.body);
    let anywhere = clinic.move_check(&clinic.cookie, UNKNOWN_VISIT).await;
    assert_eq!(anywhere.status, StatusCode::NOT_FOUND);
    assert_eq!(anywhere.json()["error"], "not_found");
    let scoped = clinic.move_check(&desk, &here).await;
    assert_eq!(scoped.status, StatusCode::OK, "{}", scoped.json());
    assert_eq!(scoped.json()["free"], true);
}

async fn undo_at_another_office_matches_unknown(permission: &'static str) {
    let clinic = clinic().await;
    clinic.second_office().await;
    let patient = clinic.patient_ids(1).await.remove(0);
    let there = clinic.book(&patient, "book-there", EARLY_START).await;
    let here = clinic.book(&patient, "book-here", "15:00:00").await;
    clinic.move_to_second_office(&there).await;
    let event_there = clinic.latest_event(&there).await;
    let event_here = clinic.latest_event(&here).await;
    let desk = clinic
        .desk_at_first_office(&["schedule.view", permission])
        .await;
    let at_other_office = clinic.undo(&desk, &there, &event_there).await;
    let unknown = clinic.undo(&desk, UNKNOWN_VISIT, &event_there).await;
    assert_eq!(at_other_office.status, StatusCode::FORBIDDEN);
    assert_eq!(unknown.status, StatusCode::FORBIDDEN);
    assert_eq!(at_other_office.body, unknown.body);
    let scoped = clinic.undo(&desk, &here, &event_here).await;
    assert_eq!(scoped.status, StatusCode::CONFLICT, "{}", scoped.json());
    assert_eq!(scoped.json()["error"], "undo_by_another_user");
    let anywhere = clinic
        .undo(&clinic.cookie, UNKNOWN_VISIT, &event_there)
        .await;
    assert_eq!(anywhere.status, StatusCode::NOT_FOUND);
    assert_eq!(anywhere.json()["error"], "not_found");
}

#[tokio::test]
async fn undoing_on_a_visit_at_another_office_is_refused_like_an_unknown_one_for_a_booking_desk() {
    undo_at_another_office_matches_unknown("schedule.book").await;
}

#[tokio::test]
async fn undoing_on_a_visit_at_another_office_is_refused_like_an_unknown_one_for_a_flow_desk() {
    undo_at_another_office_matches_unknown("schedule.flow").await;
}

#[tokio::test]
async fn rescheduling_a_visit_with_no_visit_type_is_refused_with_its_own_sentence_and_moves_nothing()
 {
    let clinic = clinic().await;
    let patient = clinic.patient_ids(1).await.remove(0);
    let visit = clinic.book(&patient, "book-untyped", EARLY_START).await;
    clinic
        .exec(
            "UPDATE appointment SET appointment_type_id = NULL WHERE id = ?1",
            vec![visit.clone()],
        )
        .await;
    let before = clinic
        .scalar("SELECT starts_local FROM appointment WHERE id = ?1", &visit)
        .await;
    let reply = clinic
        .reschedule(
            &clinic.cookie,
            &visit,
            clinic.rebook_body("move-untyped", LATE_START),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.json());
    assert_eq!(reply.json()["error"], "no_visit_type_to_reschedule");
    assert_eq!(
        reply.json()["message"],
        "This visit has no visit type, so it can't be rescheduled; book a new visit instead."
    );
    assert_eq!(
        clinic
            .scalar("SELECT starts_local FROM appointment WHERE id = ?1", &visit)
            .await,
        before
    );
}

#[tokio::test]
async fn a_caller_scoped_to_the_visits_office_reschedules_rebooks_arrives_and_cancels_there() {
    let clinic = clinic().await;
    clinic.second_office().await;
    let patients = clinic.patient_ids(3).await;
    let desk = clinic
        .desk_at_first_office(&["schedule.view", "schedule.book", "schedule.flow"])
        .await;
    let to_move = clinic.book(&patients[0], "book-to-move", EARLY_START).await;
    let moved = clinic
        .reschedule(
            &desk,
            &to_move,
            clinic.rebook_body("move-scoped", LATE_START),
        )
        .await;
    assert_eq!(moved.status, StatusCode::OK, "{}", moved.json());
    let cancelled = clinic
        .cancelled_visit(&patients[1], "cancelled-scoped", EARLY_START)
        .await;
    let rebooked = clinic
        .rebook(
            &desk,
            &cancelled,
            clinic.rebook_body("rebook-scoped", REBOOK_START),
        )
        .await;
    assert_eq!(rebooked.status, StatusCode::OK, "{}", rebooked.json());
    let to_cancel = clinic
        .book(&patients[2], "book-to-cancel", "15:00:00")
        .await;
    let cancel = clinic
        .command(&desk, &format!("/api/appointments/{to_cancel}/cancel"))
        .await;
    assert_eq!(cancel.status, StatusCode::OK, "{}", cancel.json());
    let arrive = clinic
        .command(&desk, &format!("/api/appointments/{to_move}/arrive"))
        .await;
    assert_ne!(arrive.status, StatusCode::FORBIDDEN);
    assert_ne!(arrive.status, StatusCode::NOT_FOUND);
    assert_eq!(arrive.json()["error"], "appointment_not_today");
}

#[tokio::test]
async fn move_check_on_a_visit_with_no_visit_type_answers_the_same_refusal_as_reschedule() {
    let clinic = clinic().await;
    let patient = clinic.patient_ids(1).await.remove(0);
    let visit = clinic.book(&patient, "book-untyped", EARLY_START).await;
    clinic
        .exec(
            "UPDATE appointment SET appointment_type_id = NULL WHERE id = ?1",
            vec![visit.clone()],
        )
        .await;
    let path = format!(
        "/api/appointments/{visit}/move-check?starts_local={}&minutes={VISIT_MINUTES}\
         &operatory_id={CHAIR}&provider_id={HYGIENIST}",
        clinic.at(LATE_START)
    );
    let (reply, _) = send(&clinic.app, get(&path, Some(&clinic.cookie))).await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.json());
    assert_eq!(reply.json()["error"], "no_visit_type_to_reschedule");
    assert_eq!(
        reply.json()["message"],
        "This visit has no visit type, so it can't be rescheduled; book a new visit instead."
    );
}

async fn blocked_hygienist_slot(clinic: &Clinic, patient_id: &str) -> String {
    let probe = clinic.book(patient_id, "probe", REBOOK_START).await;
    clinic.cancel(&probe).await;
    clinic
        .exec(
            "INSERT INTO resource_reservation \
             (office_id, role, provider_id, starts_at, ends_at, created_command_id) \
             SELECT office_id, role, provider_id, starts_at, ends_at, created_command_id \
             FROM resource_reservation WHERE appointment_id = ?1 AND role = 'hygienist'",
            vec![probe.clone()],
        )
        .await;
    probe
}

#[tokio::test]
async fn rebooking_onto_a_busy_hygienist_offers_the_override_and_a_retry_with_a_reason_books_it() {
    let clinic = clinic().await;
    let patients = clinic.patient_ids(2).await;
    let old = clinic
        .cancelled_visit(&patients[0], "book-then-cancel", EARLY_START)
        .await;
    let probe = blocked_hygienist_slot(&clinic, &patients[1]).await;
    let refused = clinic
        .rebook(
            &clinic.cookie,
            &old,
            clinic.rebook_body("rebook-busy", REBOOK_START),
        )
        .await;
    assert_eq!(refused.status, StatusCode::CONFLICT, "{}", refused.json());
    assert_eq!(refused.json()["error"], "resource_already_reserved");
    assert_eq!(refused.json()["role"], "hygienist");
    assert_eq!(refused.json()["override_allowed"], true);
    assert_eq!(
        clinic.new_cancelled_ids(&clinic.cookie).await,
        [old.clone(), probe.clone()]
    );
    let mut retry = clinic.rebook_body("rebook-override", REBOOK_START);
    retry["double_booking_override"] = json!("Cover both visits");
    let booked = clinic.rebook(&clinic.cookie, &old, retry).await;
    assert_eq!(booked.status, StatusCode::OK, "{}", booked.json());
    let new = booked.json()["appointment_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        clinic
            .scalar(
                "SELECT replaces_appointment_id FROM appointment WHERE id = ?1",
                &new
            )
            .await,
        old
    );
    assert_eq!(
        clinic
            .scalar(
                "SELECT reason FROM appointment_event WHERE appointment_id = ?1 AND type = 'booked'",
                &new
            )
            .await,
        "Cover both visits"
    );
    assert_eq!(
        clinic
            .scalar(
                "SELECT CAST(double_booked AS TEXT) FROM resource_reservation \
                 WHERE appointment_id = ?1 AND role = 'hygienist' AND released_at IS NULL",
                &new
            )
            .await,
        "1"
    );
    assert_eq!(
        clinic.audits(DEMO_USER_ID, "override_double_booking").await,
        [("success".to_string(), None)]
    );
    assert_eq!(clinic.new_cancelled_ids(&clinic.cookie).await, [probe]);
}

#[tokio::test]
async fn the_rebook_idempotency_hash_includes_the_override() {
    let clinic = clinic().await;
    let patient = clinic.patient_ids(1).await.remove(0);
    let old = clinic
        .cancelled_visit(&patient, "book-then-cancel", EARLY_START)
        .await;
    let plain = clinic.rebook_body("rebook-key", REBOOK_START);
    let first = clinic.rebook(&clinic.cookie, &old, plain.clone()).await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.json());
    let mut with_reason = plain;
    with_reason["double_booking_override"] = json!("Cover both visits");
    let second = clinic.rebook(&clinic.cookie, &old, with_reason).await;
    assert_eq!(second.status, StatusCode::CONFLICT);
    assert_eq!(second.json()["error"], "idempotency_key_reused");
}

#[tokio::test]
async fn rebooking_a_visit_with_no_visit_type_is_refused_with_its_own_sentence_and_books_nothing() {
    let clinic = clinic().await;
    let patient = clinic.patient_ids(1).await.remove(0);
    let old = clinic
        .cancelled_visit(&patient, "book-then-cancel", EARLY_START)
        .await;
    clinic
        .exec(
            "UPDATE appointment SET appointment_type_id = NULL WHERE id = ?1",
            vec![old.clone()],
        )
        .await;
    let before = clinic.count("SELECT COUNT(*) FROM appointment").await;
    let reply = clinic
        .rebook(
            &clinic.cookie,
            &old,
            clinic.rebook_body("rebook-untyped", REBOOK_START),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.json());
    assert_eq!(reply.json()["error"], "no_visit_type");
    assert_eq!(
        reply.json()["message"],
        "This visit has no visit type, so it can't be rebooked; book a new visit instead."
    );
    assert_eq!(
        clinic.count("SELECT COUNT(*) FROM appointment").await,
        before
    );
}

#[tokio::test]
async fn rebooking_a_completed_visit_is_refused_and_books_nothing() {
    let clinic = clinic().await;
    let patient = clinic.patient_ids(1).await.remove(0);
    let visit = clinic.book(&patient, "book-completed", EARLY_START).await;
    clinic
        .exec(
            "UPDATE appointment SET status = 'completed' WHERE id = ?1",
            vec![visit.clone()],
        )
        .await;
    let before = clinic.count("SELECT COUNT(*) FROM appointment").await;
    let reply = clinic
        .rebook(
            &clinic.cookie,
            &visit,
            clinic.rebook_body("rebook-completed", REBOOK_START),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.json());
    assert_eq!(reply.json()["error"], "appointment_completed");
    assert_eq!(reply.json()["message"], "That visit is already completed.");
    assert_eq!(
        clinic.count("SELECT COUNT(*) FROM appointment").await,
        before
    );
    assert_eq!(
        clinic
            .scalar("SELECT status FROM appointment WHERE id = ?1", &visit)
            .await,
        "completed"
    );
}

#[tokio::test]
async fn rebooking_a_checked_out_visit_is_refused_and_leaves_it_scheduled() {
    let clinic = clinic().await;
    let patient = clinic.patient_ids(1).await.remove(0);
    let visit = clinic.book(&patient, "book-checked-out", EARLY_START).await;
    clinic
        .exec(
            "UPDATE appointment SET flow = 'checked out' WHERE id = ?1",
            vec![visit.clone()],
        )
        .await;
    let before = clinic.count("SELECT COUNT(*) FROM appointment").await;
    let reply = clinic
        .rebook(
            &clinic.cookie,
            &visit,
            clinic.rebook_body("rebook-checked-out", REBOOK_START),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.json());
    assert_eq!(reply.json()["error"], "cancel_after_check_out");
    assert_eq!(
        reply.json()["message"],
        "A visit cannot be cancelled after check-out."
    );
    assert_eq!(
        clinic.count("SELECT COUNT(*) FROM appointment").await,
        before
    );
    assert_eq!(
        clinic
            .scalar("SELECT status FROM appointment WHERE id = ?1", &visit)
            .await,
        "scheduled"
    );
}

#[tokio::test]
async fn rebooking_a_still_scheduled_visit_cancels_it_and_books_the_replacement() {
    let clinic = clinic().await;
    let patient = clinic.patient_ids(1).await.remove(0);
    let old = clinic.book(&patient, "book-scheduled", EARLY_START).await;
    let reply = clinic
        .rebook(
            &clinic.cookie,
            &old,
            clinic.rebook_body("rebook-scheduled", REBOOK_START),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.json());
    let new = reply.json()["appointment_id"].as_str().unwrap().to_string();
    assert_eq!(
        clinic
            .scalar("SELECT status FROM appointment WHERE id = ?1", &old)
            .await,
        "cancelled"
    );
    assert_eq!(
        clinic
            .scalar(
                "SELECT type FROM appointment_event WHERE appointment_id = ?1 \
                 ORDER BY position DESC LIMIT 1",
                &old
            )
            .await,
        "cancelled"
    );
    assert_eq!(
        clinic
            .scalar(
                "SELECT replaces_appointment_id FROM appointment WHERE id = ?1",
                &new
            )
            .await,
        old
    );
    assert_eq!(
        clinic
            .scalar("SELECT status FROM appointment WHERE id = ?1", &new)
            .await,
        "scheduled"
    );
    assert!(clinic.new_cancelled_ids(&clinic.cookie).await.is_empty());
}
