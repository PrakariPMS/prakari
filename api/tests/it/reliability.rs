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
                .query_row(
                    "SELECT p.id FROM patient p
                     WHERE NOT EXISTS (
                         SELECT 1 FROM appointment a
                         JOIN chart c ON c.id = a.chart_id
                         WHERE c.patient_id = p.id
                     )
                     ORDER BY p.id DESC LIMIT 1",
                    [],
                    |r| r.get(0),
                )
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

#[tokio::test]
async fn api_booking_reschedule_and_day_book_surface_reliability_v1_warnings_and_summary() {
    let day4_1500 = FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(2027, 1, 4, 15, 0, 0)
        .unwrap();
    let day3_1000 = FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(2027, 1, 3, 10, 0, 0)
        .unwrap();
    let mut db = Db::create_prakari_in_memory(Clock::Fixed(day4_1500)).unwrap();
    demo::seed_demo_today(&db, &demo::EVERY_WEEKDAY).unwrap();
    db.conn()
        .execute(
            "UPDATE provider SET provider_role = 'dentist' WHERE id = ?1",
            [DENTIST],
        )
        .unwrap();
    let patient_id: String = db
        .conn()
        .query_row(
            "SELECT p.id FROM patient p
             WHERE NOT EXISTS (
                 SELECT 1 FROM appointment a
                 JOIN chart c ON c.id = a.chart_id
                 WHERE c.patient_id = p.id
             )
             ORDER BY p.id DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let operatory_id: String = db
        .conn()
        .query_row(
            "SELECT id FROM operatory WHERE office_id = ?1 AND kind = 'chair' ORDER BY id LIMIT 1",
            [DEMO_OFFICE_ID],
            |r| r.get(0),
        )
        .unwrap();

    // Seed 1 historical no-show on 2027-01-03 using real schedule commands.
    db.set_clock(Clock::Fixed(day3_1000));
    let past_range = prakari::local_time::LocalRange {
        starts_local: Some("2027-01-03T08:00:00"),
        ends_local: Some("2027-01-03T09:00:00"),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    let ns_req = |k: &'static str| prakari::commands::CommandRequest {
        user_id: MANAGER_USER,
        idempotency_key: k,
        request_hash: k,
    };
    let past_ns = prakari::schedule::book_appointment(
        &db,
        &ns_req("seed-day3-ns"),
        &prakari::schedule::NewAppointment {
            patient_id: &patient_id,
            office_id: DEMO_OFFICE_ID,
            visit: past_range,
            operatory: Some(prakari::schedule::ResourceSegment {
                resource_id: &operatory_id,
                range: past_range,
            }),
            dentist: Some(prakari::schedule::ResourceSegment {
                resource_id: DENTIST,
                range: past_range,
            }),
            hygienist: None,
            appointment_type_id: Some(CROWN_TYPE),
        },
    )
    .unwrap();
    prakari::schedule::mark_no_show(&db, &ns_req("seed-day3-mark"), &past_ns.appointment_id)
        .unwrap();
    db.set_clock(Clock::Fixed(day4_1500));

    let store = Store::spawn(db);
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    let session = send(
        &app,
        post_json("/api/session", None, json!({ "user_id": MANAGER_USER })),
    )
    .await;
    assert_eq!(session.status, StatusCode::OK);
    let cookie = session.session_pair();

    // Book & late-cancel 1 appointment on 2027-01-05 (<24h from 2027-01-04 15:00 MST) -> 2 effective misses across 2 dates!
    let slots_day5 = send(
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
    assert_eq!(slots_day5.status, StatusCode::OK);
    let day5 = slots_day5.json()["slots"].as_array().unwrap().clone();
    assert!(!day5.is_empty(), "expected open slot on 2027-01-05");

    let first_book = send(
        &app,
        post_json(
            "/api/appointments",
            Some(&cookie),
            json!({
                "idempotency_key": "rel-v1-b-0",
                "patient_id": patient_id,
                "office_id": DEMO_OFFICE_ID,
                "appointment_type_id": CROWN_TYPE,
                "starts_local": day5[0]["starts_local"],
                "minutes": 60,
                "operatory_id": day5[0]["operatory_id"],
                "provider_id": day5[0]["provider_id"]
            }),
        ),
    )
    .await;
    assert_eq!(first_book.status, StatusCode::OK);
    assert!(first_book.json().get("reliability_warning").is_none());
    let first_id = first_book.json()["appointment_id"]
        .as_str()
        .unwrap()
        .to_string();
    let cancel = send(
        &app,
        post_json(
            &format!("/api/appointments/{first_id}/cancel"),
            Some(&cookie),
            json!({ "reason": "illness" }),
        ),
    )
    .await;
    assert_eq!(cancel.status, StatusCode::OK);

    // Next booking on 2027-01-06 emits factual reliability_warning (1 no-show, 1 late cancel)!
    let slots_day6 = send(
        &app,
        get(
            &format!(
                "/api/booking-openings?office_id={DEMO_OFFICE_ID}&appointment_type_id={CROWN_TYPE}\
                 &patient_id={patient_id}&minutes=60&from=2027-01-06&through=2027-01-06\
                 &provider={DENTIST}&exam_dentist=none"
            ),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(slots_day6.status, StatusCode::OK);
    let day6 = slots_day6.json()["slots"].as_array().unwrap().clone();
    assert!(day6.len() >= 2);

    let warned_book = send(
        &app,
        post_json(
            "/api/appointments",
            Some(&cookie),
            json!({
                "idempotency_key": "rel-v1-warn-book",
                "patient_id": patient_id,
                "office_id": DEMO_OFFICE_ID,
                "appointment_type_id": CROWN_TYPE,
                "starts_local": day6[0]["starts_local"],
                "minutes": 60,
                "operatory_id": day6[0]["operatory_id"],
                "provider_id": day6[0]["provider_id"]
            }),
        ),
    )
    .await;
    assert_eq!(warned_book.status, StatusCode::OK);
    let wb = warned_book.json();
    assert_eq!(
        wb["reliability_warning"],
        json!({
            "effective_misses": 2,
            "window_months": 24,
            "no_show_count": 1,
            "late_cancel_count": 1,
            "message": "2 missed appointments in the last 24 months (1 no-show, 1 late cancel)."
        })
    );

    // Reschedule also emits reliability_warning.
    let warned_id = wb["appointment_id"].as_str().unwrap();
    let warned_resched = send(
        &app,
        post_json(
            &format!("/api/appointments/{warned_id}/reschedule"),
            Some(&cookie),
            json!({
                "idempotency_key": "rel-v1-warn-resched",
                "starts_local": day6[1]["starts_local"],
                "minutes": 60,
                "operatory_id": day6[1]["operatory_id"],
                "provider_id": day6[1]["provider_id"]
            }),
        ),
    )
    .await;
    assert_eq!(warned_resched.status, StatusCode::OK);
    assert_eq!(
        warned_resched.json()["reliability_warning"]["effective_misses"],
        2
    );

    // Day book card carries reliability summary for the patient.
    let day_book = send(
        &app,
        get(
            &format!("/api/day-book?office_id={DEMO_OFFICE_ID}&date=2027-01-06"),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(day_book.status, StatusCode::OK);
    let cards = day_book.json()["appointments"].as_array().unwrap().clone();
    let matching = cards
        .iter()
        .find(|c| c["appointment_id"] == warned_id)
        .unwrap();
    assert_eq!(
        matching["reliability"],
        json!({
            "effective_misses": 2,
            "window_months": 24,
            "no_show_count": 1,
            "late_cancel_count": 1,
            "consecutive_kept_visits": 0
        })
    );
}

#[tokio::test]
async fn api_reliability_v2_policy_prime_time_override_and_medicaid_deposit_exemption() {
    let day4_1500 = FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(2027, 1, 4, 15, 0, 0)
        .unwrap();
    let mut db = Db::create_prakari_in_memory(Clock::Fixed(day4_1500)).unwrap();
    demo::seed_demo_today(&db, &demo::EVERY_WEEKDAY).unwrap();
    db.conn()
        .execute(
            "UPDATE provider SET provider_role = 'dentist' WHERE id = ?1",
            [DENTIST],
        )
        .unwrap();
    let practice_id: String = db
        .conn()
        .query_row(
            "SELECT practice_id FROM office WHERE id = ?1",
            [DEMO_OFFICE_ID],
            |r| r.get(0),
        )
        .unwrap();
    let medicaid_plan_id: String = db
        .conn()
        .query_row(
            "SELECT id FROM insurance_plan WHERE is_medicaid = 1 ORDER BY id LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let commercial_plan_id: String = db
        .conn()
        .query_row(
            "SELECT id FROM insurance_plan WHERE is_medicaid = 0 ORDER BY id LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let mut created_patients = Vec::new();
    for (idx, (first, last, plan)) in [
        ("Mia", "MedicaidV2", &medicaid_plan_id),
        ("Cory", "CommercialV2", &commercial_plan_id),
    ]
    .into_iter()
    .enumerate()
    {
        let pk = format!("v2-person-{idx}");
        let atk = format!("v2-patient-{idx}");
        let p_req = prakari::commands::CommandRequest {
            user_id: MANAGER_USER,
            idempotency_key: &pk,
            request_hash: &pk,
        };
        let pt_req = prakari::commands::CommandRequest {
            user_id: MANAGER_USER,
            idempotency_key: &atk,
            request_hash: &atk,
        };
        let person_id = prakari::patients::create_person(
            &db,
            &p_req,
            &prakari::patients::NewPerson {
                first_name: first,
                last_name: last,
                birth_date: None,
                mobile_phone: None,
                email: None,
            },
        )
        .unwrap();
        let patient_id = prakari::patients::create_patient(
            &db,
            &pt_req,
            &prakari::patients::NewPatient {
                person_id: &person_id,
                practice_id: &practice_id,
                home_office_id: DEMO_OFFICE_ID,
            },
        )
        .unwrap();
        let chart_id: String = db
            .conn()
            .query_row(
                "SELECT id FROM chart WHERE patient_id = ?1 AND role = 'office'",
                [&patient_id],
                |r| r.get(0),
            )
            .unwrap();
        db.conn()
            .execute(
                "INSERT INTO coverage (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from)
                 VALUES (?1, ?2, ?3, ?4, 'self', 'primary', '2026-01-01')",
                [
                    format!("rel-v2-cov-{idx}").as_str(),
                    chart_id.as_str(),
                    plan.as_str(),
                    person_id.as_str(),
                ],
            )
            .unwrap();
        created_patients.push(patient_id);
    }
    let medicaid_patient = &created_patients[0];
    let commercial_patient = &created_patients[1];

    let operatory_id: String = db
        .conn()
        .query_row(
            "SELECT id FROM operatory WHERE office_id = ?1 AND kind = 'chair' ORDER BY id LIMIT 1",
            [DEMO_OFFICE_ID],
            |r| r.get(0),
        )
        .unwrap();

    // Seed 3 historical no-shows across 3 distinct dates (2027-01-01..03) so same-day collapse yields 3 effective misses.
    for (pidx, pat) in [medicaid_patient, commercial_patient]
        .into_iter()
        .enumerate()
    {
        for (idx, (day, hour)) in [(1u32, "08"), (2u32, "08"), (3u32, "08")]
            .into_iter()
            .enumerate()
        {
            let visit_clock = FixedOffset::west_opt(7 * 3600)
                .unwrap()
                .with_ymd_and_hms(2027, 1, day, 12, 0, 0)
                .unwrap();
            db.set_clock(Clock::Fixed(visit_clock));
            let range = prakari::local_time::LocalRange {
                starts_local: Some(&format!("2027-01-0{day}T{hour}:00:00")),
                ends_local: Some(&format!("2027-01-0{day}T{hour}:30:00")),
                start_utc_offset: None,
                end_utc_offset: None,
            };
            let k1 = format!("v2-seed-b-{pidx}-{idx}");
            let k2 = format!("v2-seed-ns-{pidx}-{idx}");
            let b_req = prakari::commands::CommandRequest {
                user_id: MANAGER_USER,
                idempotency_key: &k1,
                request_hash: &k1,
            };
            let ns_req = prakari::commands::CommandRequest {
                user_id: MANAGER_USER,
                idempotency_key: &k2,
                request_hash: &k2,
            };
            let appt = prakari::schedule::book_appointment(
                &db,
                &b_req,
                &prakari::schedule::NewAppointment {
                    patient_id: pat,
                    office_id: DEMO_OFFICE_ID,
                    visit: range,
                    operatory: Some(prakari::schedule::ResourceSegment {
                        resource_id: &operatory_id,
                        range,
                    }),
                    dentist: Some(prakari::schedule::ResourceSegment {
                        resource_id: DENTIST,
                        range,
                    }),
                    hygienist: None,
                    appointment_type_id: Some(CROWN_TYPE),
                },
            )
            .unwrap();
            prakari::schedule::mark_no_show(&db, &ns_req, &appt.appointment_id).unwrap();
        }
    }
    db.set_clock(Clock::Fixed(day4_1500));

    let store = Store::spawn(db);
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    let manager_cookie = send(
        &app,
        post_json("/api/session", None, json!({ "user_id": MANAGER_USER })),
    )
    .await
    .session_pair();

    // Non-manager cannot update reliability policy (403).
    let front_user: String = store
        .call(|db| {
            db.conn().query_row(
                "SELECT u.id FROM user u
                     WHERE u.id <> ?1
                       AND u.id <> '00000000000000000000000000'
                       AND u.deactivation_state = 'active'
                       AND NOT EXISTS (
                           SELECT 1 FROM user_role ur
                           JOIN role_permission rp ON rp.role_id = ur.role_id
                           WHERE ur.user_id = u.id AND rp.permission = 'setup_office'
                       )
                     LIMIT 1",
                [MANAGER_USER],
                |r| r.get(0),
            )
        })
        .await
        .unwrap()
        .unwrap();
    let front_cookie = send(
        &app,
        post_json("/api/session", None, json!({ "user_id": front_user })),
    )
    .await
    .session_pair();
    let owner_cookie = send(
        &app,
        post_json(
            "/api/session",
            None,
            json!({ "user_id": "01JD0000000000000000000013" }),
        ),
    )
    .await
    .session_pair();

    let default_get = send(
        &app,
        get("/api/practice/reliability-policy", Some(&manager_cookie)),
    )
    .await;
    assert_eq!(default_get.status, StatusCode::OK);
    assert_eq!(default_get.json()["enforcement_enabled"], json!(false));

    // Invalid policy rejected with 409 invalid_reliability_policy.
    let invalid_post = send(
        &app,
        post_json(
            "/api/practice/reliability-policy",
            Some(&owner_cookie),
            json!({
                "window_months": 24,
                "no_show_weight": 1,
                "late_cancel_weight": 1,
                "recovery_kept_visits": 3,
                "warn_threshold": 2,
                "restrict_threshold": 0,
                "prime_release_hours": 24,
                "prime_time_windows": [],
                "deposit_cents": 0,
                "deposit_threshold": 3,
                "exempt_medicaid_from_deposit": true,
                "deposit_exempt_plan_ids": [],
                "deposit_self_pay_only": false,
                "enforcement_enabled": true
            }),
        ),
    )
    .await;
    assert_eq!(invalid_post.status, StatusCode::CONFLICT);
    assert_eq!(
        invalid_post.json()["error"],
        json!("invalid_reliability_policy")
    );

    // 2027-01-11 is Monday (weekday = 1). Enable prime-time enforcement + $50 deposit (Medicaid exempt).
    let enable_body = json!({
        "idempotency_key": "rel-v2-enable-pol",
        "window_months": 24,
        "no_show_weight": 1,
        "late_cancel_weight": 1,
        "recovery_kept_visits": 3,
        "warn_threshold": 2,
        "restrict_threshold": 3,
        "prime_release_hours": 24,
        "prime_time_windows": [{ "weekday": 1, "start_time": "08:00", "end_time": "12:00" }],
        "deposit_cents": 5000,
        "deposit_threshold": 3,
        "exempt_medicaid_from_deposit": true,
        "deposit_exempt_plan_ids": [],
        "deposit_self_pay_only": false,
        "enforcement_enabled": true
    });
    let forbidden_post = send(
        &app,
        post_json(
            "/api/practice/reliability-policy",
            Some(&front_cookie),
            enable_body.clone(),
        ),
    )
    .await;
    assert_eq!(forbidden_post.status, StatusCode::FORBIDDEN);

    let ok_post = send(
        &app,
        post_json(
            "/api/practice/reliability-policy",
            Some(&owner_cookie),
            enable_body,
        ),
    )
    .await;
    assert_eq!(ok_post.status, StatusCode::OK);
    assert_eq!(ok_post.json()["enforcement_enabled"], json!(true));
    assert_eq!(ok_post.json()["deposit_cents"], json!(5000));

    // Find a Monday 2027-01-11 morning slot between 08:00 and 12:00.
    let openings = send(
        &app,
        get(
            &format!(
                "/api/booking-openings?office_id={DEMO_OFFICE_ID}&appointment_type_id={CROWN_TYPE}&patient_id={medicaid_patient}&minutes=60&from=2027-01-11&through=2027-01-11&provider={DENTIST}&exam_dentist=none"
            ),
            Some(&manager_cookie),
        ),
    )
    .await;
    assert_eq!(openings.status, StatusCode::OK);
    let morning_slot = openings.json()["slots"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| {
            let t = s["starts_local"].as_str().unwrap();
            ("2027-01-11T08:00:00".."2027-01-11T09:00:00").contains(&t)
        })
        .cloned()
        .unwrap();

    // Prime-time booking without override returns 409 reliability_prime_time_restricted.
    let blocked = send(
        &app,
        post_json(
            "/api/appointments",
            Some(&manager_cookie),
            json!({
                "idempotency_key": "rel-v2-book-blocked",
                "patient_id": medicaid_patient,
                "office_id": DEMO_OFFICE_ID,
                "appointment_type_id": CROWN_TYPE,
                "starts_local": morning_slot["starts_local"],
                "minutes": 60,
                "operatory_id": morning_slot["operatory_id"],
                "provider_id": morning_slot["provider_id"]
            }),
        ),
    )
    .await;
    assert_eq!(blocked.status, StatusCode::CONFLICT);
    assert_eq!(
        blocked.json()["error"],
        json!("reliability_prime_time_restricted")
    );
    assert_eq!(blocked.json()["overridable"], json!(true));

    // Retrying with accommodation override succeeds & records immutable override row (and Medicaid exempts deposit).
    let med_booked = send(
        &app,
        post_json(
            "/api/appointments",
            Some(&manager_cookie),
            json!({
                "idempotency_key": "rel-v2-book-med-ov",
                "patient_id": medicaid_patient,
                "office_id": DEMO_OFFICE_ID,
                "appointment_type_id": CROWN_TYPE,
                "starts_local": morning_slot["starts_local"],
                "minutes": 60,
                "operatory_id": morning_slot["operatory_id"],
                "provider_id": morning_slot["provider_id"],
                "reliability_override": {
                    "kind": "accommodation",
                    "reason": "Early caregiver transportation"
                }
            }),
        ),
    )
    .await;
    assert_eq!(med_booked.status, StatusCode::OK);
    let med_appt_id = med_booked.json()["appointment_id"]
        .as_str()
        .unwrap()
        .to_string();

    // Commercial patient with staff_exception override gets pending_deposit row ($50).
    let second_slot = openings.json()["slots"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| {
            let t = s["starts_local"].as_str().unwrap();
            ("2027-01-11T10:00:00".."2027-01-11T11:00:00").contains(&t)
        })
        .cloned()
        .unwrap();
    let com_booked = send(
        &app,
        post_json(
            "/api/appointments",
            Some(&manager_cookie),
            json!({
                "idempotency_key": "rel-v2-book-com-ov",
                "patient_id": commercial_patient,
                "office_id": DEMO_OFFICE_ID,
                "appointment_type_id": CROWN_TYPE,
                "starts_local": second_slot["starts_local"],
                "minutes": 60,
                "operatory_id": second_slot["operatory_id"],
                "provider_id": second_slot["provider_id"],
                "reliability_override": {
                    "kind": "staff_exception",
                    "reason": "Manager one-time exception"
                }
            }),
        ),
    )
    .await;
    assert_eq!(com_booked.status, StatusCode::OK);
    let com_appt_id = com_booked.json()["appointment_id"]
        .as_str()
        .unwrap()
        .to_string();

    let (ov_count, med_dep, com_dep): (i64, i64, Option<i64>) = store
        .call(move |db| {
            let ov_count: i64 = db.conn().query_row(
                "SELECT COUNT(*) FROM appointment_reliability_override WHERE appointment_id = ?1 AND override_kind = 'accommodation'",
                [&med_appt_id],
                |r| r.get(0),
            ).unwrap();
            let med_dep: i64 = db.conn().query_row(
                "SELECT COUNT(*) FROM appointment_deposit WHERE appointment_id = ?1",
                [&med_appt_id],
                |r| r.get(0),
            ).unwrap();
            let mut stmt = db.conn().prepare("SELECT required_cents FROM appointment_deposit WHERE appointment_id = ?1").unwrap();
            let com_dep: Option<i64> = stmt.query_map([&com_appt_id], |r| r.get(0)).unwrap().next().transpose().unwrap();
            (ov_count, med_dep, com_dep)
        })
        .await
        .unwrap();
    assert_eq!(ov_count, 1);
    assert_eq!(med_dep, 0);
    assert_eq!(com_dep, Some(5000));
}
