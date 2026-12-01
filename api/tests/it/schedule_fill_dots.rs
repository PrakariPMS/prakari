use api::app::{AppState, Mode, router};
use api::startup;
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use chrono::{Datelike, Days, NaiveDate};
use prakari::dates::date_text;
use prakari::demo::{DEMO_MANAGER_USER_ID, DEMO_OFFICE_ID, DEMO_USER_ID};
use prakari::local_time;
use prakari::permissions::Permission;
use serde_json::{Value, json};
use tower::ServiceExt;

const OP_ONE: &str = "01JD0000000000000000000041";
const OP_TWO: &str = "01JD0000000000000000000042";
const NO_SCHEDULE_USER: &str = "01JD0000000000000000009701";
const NO_PATIENT_USER: &str = "01JD0000000000000000009702";
const VIEW_ONLY_USER: &str = "01JD0000000000000000009703";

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

fn post(path: &str, body: Value, cookie: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    builder.body(Body::from(body.to_string())).unwrap()
}

async fn demo_app() -> (Router, Store) {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    (app, store)
}

async fn sign_in_as(app: &Router, user_id: &str) -> String {
    let (reply, cookie) = send(
        app,
        post("/api/session", json!({ "user_id": user_id }), None),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    cookie.unwrap()
}

async fn seed_role_user(store: &Store, user_id: &str, role_id: &str, permissions: &[Permission]) {
    let user_id = user_id.to_string();
    let role_id = role_id.to_string();
    let perms: Vec<&'static str> = permissions.iter().map(|p| p.as_str()).collect();
    store
        .call(move |db| {
            db.conn()
                .execute(
                    "INSERT INTO user (id, name) VALUES (?1, ?2)",
                    [&user_id, &user_id],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO role (id, name) VALUES (?1, ?2)",
                    [&role_id, &role_id],
                )
                .unwrap();
            for permission in perms {
                db.conn()
                    .execute(
                        "INSERT INTO role_permission (role_id, permission) VALUES (?1, ?2)",
                        [role_id.as_str(), permission],
                    )
                    .unwrap();
            }
            let assignment_id = format!("assign-{user_id}");
            db.conn()
                .execute(
                    "INSERT INTO user_role (id, user_id, role_id, office_id, effective_from) \
                     VALUES (?1, ?2, ?3, ?4, '2020-01-01')",
                    [&assignment_id, &user_id, &role_id, DEMO_OFFICE_ID],
                )
                .unwrap();
        })
        .await
        .unwrap();
}

async fn office_today(store: &Store) -> NaiveDate {
    store
        .call(|db| local_time::local_today(db, DEMO_OFFICE_ID).unwrap())
        .await
        .unwrap()
}

fn next_open_weekday(from: NaiveDate) -> NaiveDate {
    let mut day = from.checked_add_days(Days::new(1)).unwrap();
    while matches!(day.weekday(), chrono::Weekday::Sat | chrono::Weekday::Sun) {
        day = day.checked_add_days(Days::new(1)).unwrap();
    }
    day
}

#[tokio::test]
async fn gap_candidates_and_month_openings_require_auth_and_schedule_view_without_existence_leaks()
{
    let (app, store) = demo_app().await;
    let today = office_today(&store).await;
    let day = date_text(next_open_weekday(today));
    let month = day[..7].to_string();

    let (unauth_gap, _) = send(
        &app,
        get(
            &format!(
                "/api/schedule/gap-candidates?office_id={DEMO_OFFICE_ID}&date={day}&operatory_id={OP_ONE}&start_local={day}T10:00:00&duration_minutes=60"
            ),
            None,
        ),
    )
    .await;
    assert_eq!(unauth_gap.status, StatusCode::UNAUTHORIZED);

    let (unauth_month, _) = send(
        &app,
        get(
            &format!("/api/schedule/month-openings?office_id={DEMO_OFFICE_ID}&month={month}"),
            None,
        ),
    )
    .await;
    assert_eq!(unauth_month.status, StatusCode::UNAUTHORIZED);

    seed_role_user(
        &store,
        NO_SCHEDULE_USER,
        "role-api-no-schedule",
        &[Permission::PatientView],
    )
    .await;
    let cookie = sign_in_as(&app, NO_SCHEDULE_USER).await;

    for (office, op) in [
        (DEMO_OFFICE_ID, OP_ONE),
        ("01JD0000000000000000099999", "01JD0000000000000000088888"),
        ("not-a-valid-id!", "also-malformed!"),
    ] {
        let (reply, _) = send(
            &app,
            get(
                &format!(
                    "/api/schedule/gap-candidates?office_id={office}&date={day}&operatory_id={op}&start_local={day}T10:00:00&duration_minutes=60"
                ),
                Some(&cookie),
            ),
        )
        .await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN);
        assert_eq!(reply.json(), json!({ "error": "forbidden" }));

        let (month_reply, _) = send(
            &app,
            get(
                &format!("/api/schedule/month-openings?office_id={office}&month={month}"),
                Some(&cookie),
            ),
        )
        .await;
        assert_eq!(month_reply.status, StatusCode::FORBIDDEN);
        assert_eq!(month_reply.json(), json!({ "error": "forbidden" }));
    }

    let (denied_gap, denied_month): (i64, i64) = store
        .call(|db| {
            let g: i64 = db
                .conn()
                .query_row(
                    "SELECT COUNT(*) FROM audit_event \
                     WHERE action = 'matching_gap_candidates' AND outcome = 'denied'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            let m: i64 = db
                .conn()
                .query_row(
                    "SELECT COUNT(*) FROM audit_event \
                     WHERE action = 'month_open_slot_counts' AND outcome = 'denied'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            (g, m)
        })
        .await
        .unwrap();
    assert_eq!(denied_gap, 3);
    assert_eq!(denied_month, 3);
}

#[tokio::test]
async fn gap_candidates_and_month_openings_refuse_unknown_and_invalid_parameters() {
    let (app, store) = demo_app().await;
    let cookie = sign_in_as(&app, DEMO_USER_ID).await;
    let today = office_today(&store).await;
    let day = date_text(next_open_weekday(today));
    let month = day[..7].to_string();

    let (unknown_gap_param, _) = send(
        &app,
        get(
            &format!(
                "/api/schedule/gap-candidates?office_id={DEMO_OFFICE_ID}&date={day}&operatory_id={OP_ONE}&start_local={day}T10:00:00&duration_minutes=60&extra=1"
            ),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(unknown_gap_param.status, StatusCode::BAD_REQUEST);
    assert_eq!(
        unknown_gap_param.json(),
        json!({ "error": "malformed_body" })
    );

    let (unknown_month_param, _) = send(
        &app,
        get(
            &format!(
                "/api/schedule/month-openings?office_id={DEMO_OFFICE_ID}&month={month}&extra=1"
            ),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(unknown_month_param.status, StatusCode::BAD_REQUEST);
    assert_eq!(
        unknown_month_param.json(),
        json!({ "error": "malformed_body" })
    );

    let (bad_duration, _) = send(
        &app,
        get(
            &format!(
                "/api/schedule/gap-candidates?office_id={DEMO_OFFICE_ID}&date={day}&operatory_id={OP_ONE}&start_local={day}T10:00:00&duration_minutes=0"
            ),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(bad_duration.status, StatusCode::BAD_REQUEST);

    let (bad_month, _) = send(
        &app,
        get(
            &format!("/api/schedule/month-openings?office_id={DEMO_OFFICE_ID}&month=2026-13"),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(bad_month.status, StatusCode::BAD_REQUEST);

    let (unknown_op, _) = send(
        &app,
        get(
            &format!(
                "/api/schedule/gap-candidates?office_id={DEMO_OFFICE_ID}&date={day}&operatory_id=01JD0000000000000000088888&start_local={day}T10:00:00&duration_minutes=60"
            ),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(unknown_op.status, StatusCode::NOT_FOUND);

    let (unknown_office, _) = send(
        &app,
        get(
            &format!(
                "/api/schedule/month-openings?office_id=01JD0000000000000000099999&month={month}"
            ),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(unknown_office.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn gap_candidates_returns_expected_json_gates_fields_by_permission_and_fills_via_reschedule()
{
    let (app, store) = demo_app().await;
    let today = office_today(&store).await;
    let target_day = next_open_weekday(today.checked_add_days(Days::new(7)).unwrap());
    let day = date_text(target_day);

    let manager_cookie = sign_in_as(&app, DEMO_USER_ID).await;
    let (reply, _) = send(
        &app,
        get(
            &format!(
                "/api/schedule/gap-candidates?office_id={DEMO_OFFICE_ID}&date={day}&operatory_id={OP_TWO}&start_local={day}T10:00:00&duration_minutes=90"
            ),
            Some(&manager_cookie),
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    let rows = reply.json();
    let list = rows.as_array().unwrap();
    assert!(!list.is_empty());
    let asap = list
        .iter()
        .find(|row| row["source"] == json!("asap"))
        .unwrap();
    assert!(asap["patient_name"].is_string());
    assert_eq!(asap["can_fill"], json!(true));
    assert!(asap["provider_id"].is_string());
    assert!(asap["duration_minutes"].as_i64().unwrap() > 0);
    assert!(asap["duration_minutes"].as_i64().unwrap() <= 90);

    seed_role_user(
        &store,
        NO_PATIENT_USER,
        "role-api-no-patient",
        &[Permission::ScheduleView, Permission::ScheduleBook],
    )
    .await;
    let no_patient_cookie = sign_in_as(&app, NO_PATIENT_USER).await;
    let (no_patient_reply, _) = send(
        &app,
        get(
            &format!(
                "/api/schedule/gap-candidates?office_id={DEMO_OFFICE_ID}&date={day}&operatory_id={OP_TWO}&start_local={day}T10:00:00&duration_minutes=90"
            ),
            Some(&no_patient_cookie),
        ),
    )
    .await;
    assert_eq!(no_patient_reply.status, StatusCode::OK);
    for row in no_patient_reply.json().as_array().unwrap() {
        assert_eq!(row["patient_name"], Value::Null);
        assert_eq!(row["can_fill"], json!(true));
    }

    seed_role_user(
        &store,
        VIEW_ONLY_USER,
        "role-api-view-only",
        &[Permission::ScheduleView, Permission::PatientView],
    )
    .await;
    let view_only_cookie = sign_in_as(&app, VIEW_ONLY_USER).await;
    let (view_only_reply, _) = send(
        &app,
        get(
            &format!(
                "/api/schedule/gap-candidates?office_id={DEMO_OFFICE_ID}&date={day}&operatory_id={OP_TWO}&start_local={day}T10:00:00&duration_minutes=90"
            ),
            Some(&view_only_cookie),
        ),
    )
    .await;
    assert_eq!(view_only_reply.status, StatusCode::OK);
    for row in view_only_reply.json().as_array().unwrap() {
        assert!(row["patient_name"].is_string());
        assert_eq!(row["can_fill"], json!(false));
    }

    let appointment_id = asap["appointment_id"].as_str().unwrap();
    let (rescheduled, _) = send(
        &app,
        post(
            &format!("/api/appointments/{appointment_id}/reschedule"),
            json!({
                "idempotency_key": "api-gap-fill-asap-1",
                "starts_local": format!("{day}T10:00:00"),
                "minutes": asap["duration_minutes"].as_i64().unwrap(),
                "operatory_id": OP_TWO,
                "provider_id": asap["provider_id"].as_str().unwrap(),
                "exam_dentist_id": asap["exam_dentist_id"],
            }),
            Some(&manager_cookie),
        ),
    )
    .await;
    assert_eq!(rescheduled.status, StatusCode::OK);
    assert_eq!(rescheduled.json()["appointment_id"], json!(appointment_id));
}

#[tokio::test]
async fn month_openings_returns_month_days_and_updates_after_closing_a_day() {
    let (app, store) = demo_app().await;
    let cookie = sign_in_as(&app, DEMO_MANAGER_USER_ID).await;
    let today = office_today(&store).await;
    let open_future = next_open_weekday(today.checked_add_days(Days::new(14)).unwrap());
    let open_iso = date_text(open_future);
    let month = open_iso[..7].to_string();

    let (before, _) = send(
        &app,
        get(
            &format!("/api/schedule/month-openings?office_id={DEMO_OFFICE_ID}&month={month}"),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(before.status, StatusCode::OK);
    let before_json = before.json();
    assert_eq!(before_json["office_id"], json!(DEMO_OFFICE_ID));
    assert_eq!(before_json["month"], json!(month));
    let days = before_json["days"].as_array().unwrap();
    let target = days
        .iter()
        .find(|entry| entry["date"] == json!(open_iso))
        .unwrap();
    assert_eq!(target["closed"], json!(false));
    assert!(target["open_slots"].as_u64().unwrap() >= 3);
    assert_eq!(target["dots"], json!(3));

    let (closed_reply, _) = send(
        &app,
        post(
            &format!("/api/offices/{DEMO_OFFICE_ID}/closures"),
            json!({
                "idempotency_key": "api-close-month-dot-day",
                "on": open_iso,
                "name": "Closed for training",
            }),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(closed_reply.status, StatusCode::OK);

    let (after, _) = send(
        &app,
        get(
            &format!("/api/schedule/month-openings?office_id={DEMO_OFFICE_ID}&month={month}"),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(after.status, StatusCode::OK);
    let after_target = after.json()["days"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["date"] == json!(open_iso))
        .unwrap()
        .clone();
    assert_eq!(
        after_target,
        json!({
            "date": open_iso,
            "closed": true,
            "open_slots": 0,
            "dots": 0,
        })
    );
}
