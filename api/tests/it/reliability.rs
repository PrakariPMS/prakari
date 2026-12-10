use api::app::{AppState, Mode, router};
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use chrono::{FixedOffset, TimeZone};
use prakari::db::{Clock, Db};
use prakari::demo::{self, DEMO_OFFICE_ID};
use serde_json::{Value, json};
use tower::ServiceExt;

const DENTIST: &str = "01JD0000000000000000000030";
const CROWN_TYPE: &str = "01JD0000000000000000000053";
const MANAGER_USER: &str = "01JD0000000000000000000015";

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

async fn demo_app() -> (Router, Store, String) {
    let now = FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(2027, 1, 4, 15, 0, 0)
        .unwrap();
    let db = Db::create_prakari_in_memory(Clock::Fixed(now)).unwrap();
    demo::seed_demo_today(&db, &demo::EVERY_WEEKDAY).unwrap();
    db.conn()
        .execute(
            "UPDATE provider SET provider_role = 'dentist' WHERE id = ?1",
            [DENTIST],
        )
        .unwrap();
    let store = Store::spawn(db);
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    let session = send(
        &app,
        post_json("/api/session", None, json!({ "user_id": MANAGER_USER })),
    )
    .await;
    assert_eq!(session.status, StatusCode::OK);
    let cookie = session.session_pair();
    (app, store, cookie)
}

#[tokio::test]
async fn api_reschedule_reason_excuse_and_patient_reliability_round_trip() {
    let (app, store, cookie) = demo_app().await;
    let patient_id: String = store
        .call(|db| {
            db.conn()
                .query_row("SELECT id FROM patient ORDER BY id DESC LIMIT 1", [], |r| {
                    r.get(0)
                })
                .unwrap()
        })
        .await
        .unwrap();

    let openings = send(
        &app,
        get(
            &format!(
                "/api/booking-openings?office_id={DEMO_OFFICE_ID}&appointment_type_id={CROWN_TYPE}\
                 &patient_id={patient_id}&minutes=60&from=2027-01-05&through=2027-01-05\
                 &provider={DENTIST}&exam_dentist=none"
            ),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(openings.status, StatusCode::OK);
    let slots = openings.json()["slots"].as_array().unwrap().clone();
    assert!(
        slots.len() >= 2,
        "expected open slots on 2027-01-05: {slots:?}"
    );
    let slot1 = &slots[0];
    let slot2 = &slots[1]; // 08:05..09:05 on 2027-01-05 -> <24h from 2027-01-04T09:30

    // Book a typed appointment via API.
    let booked = send(
        &app,
        post_json(
            "/api/appointments",
            Some(&cookie),
            json!({
                "idempotency_key": "api-rel-book",
                "patient_id": patient_id,
                "office_id": DEMO_OFFICE_ID,
                "appointment_type_id": CROWN_TYPE,
                "starts_local": slot1["starts_local"],
                "minutes": 60,
                "operatory_id": slot1["operatory_id"],
                "provider_id": slot1["provider_id"]
            }),
        ),
    )
    .await;
    assert_eq!(
        booked.status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&booked.body)
    );
    let appt_id = booked.json()["appointment_id"]
        .as_str()
        .unwrap()
        .to_string();

    // Reschedule with office_cancelled + office initiator -> stored on appointment_event.
    let resched = send(
        &app,
        post_json(
            &format!("/api/appointments/{appt_id}/reschedule"),
            Some(&cookie),
            json!({
                "idempotency_key": "api-rel-resched",
                "starts_local": slot2["starts_local"],
                "minutes": 60,
                "operatory_id": slot2["operatory_id"],
                "provider_id": slot2["provider_id"],
                "reason": "office_cancelled",
                "initiator": "office"
            }),
        ),
    )
    .await;
    assert_eq!(resched.status, StatusCode::OK);

    let (stored_reason, stored_initiator): (Option<String>, Option<String>) = store
        .call({
            let appt_id = appt_id.clone();
            move |db| {
                db.conn()
                    .query_row(
                        "SELECT reason, initiator FROM appointment_event \
                         WHERE appointment_id = ?1 AND type = 'rescheduled'",
                        [&appt_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .unwrap()
            }
        })
        .await
        .unwrap();
    assert_eq!(stored_reason.as_deref(), Some("office_cancelled"));
    assert_eq!(stored_initiator.as_deref(), Some("office"));

    // Patient cancels <24h before slot2 via HTTP -> creates 1 late_cancel miss.
    let cancelled = send(
        &app,
        post_json(
            &format!("/api/appointments/{appt_id}/cancel"),
            Some(&cookie),
            json!({ "reason": "illness" }),
        ),
    )
    .await;
    assert_eq!(cancelled.status, StatusCode::OK);
    let miss_event_id: String = store
        .call({
            let appt_id = appt_id.clone();
            move |db| {
                db.conn()
                    .query_row(
                        "SELECT id FROM appointment_event \
                         WHERE appointment_id = ?1 AND type = 'cancelled' \
                         ORDER BY position DESC LIMIT 1",
                        [&appt_id],
                        |r| r.get(0),
                    )
                    .unwrap()
            }
        })
        .await
        .unwrap();

    // GET /api/patients/{id}/reliability reports 1 late_cancel miss.
    let rel1 = send(
        &app,
        get(
            &format!("/api/patients/{patient_id}/reliability?office_id={DEMO_OFFICE_ID}"),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(rel1.status, StatusCode::OK);
    let body1 = rel1.json();
    assert_eq!(body1["late_cancel_count"], 1);
    assert_eq!(body1["effective_misses"], 1);
    assert_eq!(body1["incidents"].as_array().unwrap().len(), 1);

    // Unknown query parameter rejected.
    let bad_query = send(
        &app,
        get(
            &format!("/api/patients/{patient_id}/reliability?extra=1"),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(bad_query.status, StatusCode::BAD_REQUEST);

    // Blank reason rejected on excuse endpoint.
    let blank_excuse = send(
        &app,
        post_json(
            &format!("/api/appointments/{appt_id}/events/{miss_event_id}/reliability-excuse"),
            Some(&cookie),
            json!({
                "idempotency_key": "api-rel-blank",
                "excused": true,
                "reason": "   "
            }),
        ),
    )
    .await;
    assert_eq!(blank_excuse.status, StatusCode::CONFLICT);
    assert_eq!(blank_excuse.json()["error"], "reason_required");

    // Wrong appointment_id returns 404.
    let wrong_appt = send(
        &app,
        post_json(
            &format!(
                "/api/appointments/01JA000000000000000000WRONG/events/{miss_event_id}/reliability-excuse"
            ),
            Some(&cookie),
            json!({
                "idempotency_key": "api-rel-wrong-appt",
                "excused": true,
                "reason": "Hospital"
            }),
        ),
    )
    .await;
    assert_eq!(wrong_appt.status, StatusCode::NOT_FOUND);

    // Excuse -> effective_misses drops to 0.
    let excuse = send(
        &app,
        post_json(
            &format!("/api/appointments/{appt_id}/events/{miss_event_id}/reliability-excuse"),
            Some(&cookie),
            json!({
                "idempotency_key": "api-rel-excuse",
                "excused": true,
                "reason": "Weather emergency"
            }),
        ),
    )
    .await;
    assert_eq!(excuse.status, StatusCode::OK);
    assert_eq!(excuse.json()["excused"], true);

    let rel2 = send(
        &app,
        get(
            &format!("/api/patients/{patient_id}/reliability"),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(rel2.status, StatusCode::OK);
    assert_eq!(rel2.json()["excused_count"], 1);
    assert_eq!(rel2.json()["effective_misses"], 0);

    // Un-excuse -> effective_misses returns to 1.
    let unexcuse = send(
        &app,
        post_json(
            &format!("/api/appointments/{appt_id}/events/{miss_event_id}/reliability-excuse"),
            Some(&cookie),
            json!({
                "idempotency_key": "api-rel-unexcuse",
                "excused": false,
                "reason": "Cleared"
            }),
        ),
    )
    .await;
    assert_eq!(unexcuse.status, StatusCode::OK);
    assert_eq!(unexcuse.json()["excused"], false);

    let rel3 = send(
        &app,
        get(
            &format!("/api/patients/{patient_id}/reliability"),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(rel3.status, StatusCode::OK);
    assert_eq!(rel3.json()["effective_misses"], 1);
}
