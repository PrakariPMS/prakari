use api::app::{AppState, Mode, router};
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use chrono::{FixedOffset, NaiveDate, TimeZone};
use prakari::charges;
use prakari::clinical::{self, AnatomicalTargetInput, CompletedProcedure};
use prakari::commands::CommandRequest;
use prakari::db::{Clock, Db};
use prakari::demo::{self, DEMO_OFFICE_ID};
use serde_json::{Value, json};
use tower::ServiceExt;

const DENTIST: &str = "01JD0000000000000000000030";
const CROWN_TYPE: &str = "01JD0000000000000000000053";
const CLINICIAN_USER: &str = "01JD0000000000000000000012";
const MANAGER_USER: &str = "01JD0000000000000000000015";
const FRONT_DESK_USER: &str = "01JD00000000000000000099A1";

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

fn post_empty(path: &str, cookie: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder().method(Method::POST).uri(path);
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    builder.body(Body::empty()).unwrap()
}

async fn sign_in(app: &Router, user_id: &str) -> String {
    let reply = send(
        app,
        post_json("/api/session", None, json!({ "user_id": user_id })),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    reply.session_pair()
}

async fn demo_app_at(year: i32, month: u32, day: u32, hour: u32) -> (Router, Store, String) {
    let now = FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(year, month, day, hour, 0, 0)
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
    let cookie = sign_in(&app, MANAGER_USER).await;
    (app, store, cookie)
}

async fn insert_front_desk_user(store: &Store) {
    store
        .call(|db| {
            let role_id: String = db
                .conn()
                .query_row(
                    "SELECT id FROM role WHERE template_key = 'fd' LIMIT 1",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO user (id, name) VALUES (?1, 'Front Desk')",
                    [FRONT_DESK_USER],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO user_role (id, user_id, role_id, office_id, effective_from) \
                     VALUES ('01JD00000000000000000099A2', ?1, ?2, ?3, '2000-01-01')",
                    [FRONT_DESK_USER, &role_id, DEMO_OFFICE_ID],
                )
                .unwrap();
        })
        .await
        .unwrap();
}

async fn first_patients(store: &Store, count: usize) -> Vec<String> {
    store
        .call(move |db| {
            db.conn()
                .prepare("SELECT id FROM patient ORDER BY id LIMIT ?1")
                .unwrap()
                .query_map([count as i64], |row| row.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        })
        .await
        .unwrap()
}

async fn first_opening(
    app: &Router,
    cookie: &str,
    patient_id: &str,
    minutes: i64,
    from: &str,
    through: &str,
) -> (String, String, String) {
    let path = format!(
        "/api/booking-openings?office_id={DEMO_OFFICE_ID}&appointment_type_id={CROWN_TYPE}\
         &patient_id={patient_id}&minutes={minutes}&from={from}&through={through}\
         &provider={DENTIST}&exam_dentist=none"
    );
    let reply = send(app, get(&path, Some(cookie))).await;
    assert_eq!(
        reply.status,
        StatusCode::OK,
        "{:?}",
        String::from_utf8_lossy(&reply.body)
    );
    let body = reply.json();
    let slots = body["slots"].as_array().unwrap();
    let after = format!("{from}T09:30:00");
    let slot = slots
        .iter()
        .find(|slot| slot["starts_local"].as_str().unwrap() > after.as_str())
        .unwrap_or(&slots[0]);
    (
        slot["starts_local"].as_str().unwrap().to_string(),
        slot["operatory_id"].as_str().unwrap().to_string(),
        slot["provider_id"].as_str().unwrap().to_string(),
    )
}

#[tokio::test]
async fn w4_04_api_waitlist_add_cancel_offer_order_decline_accept_and_prevent_double_offer() {
    let (app, store, cookie) = demo_app_at(2027, 1, 3, 9).await;
    let patients = first_patients(&store, 5).await;
    let (starts_local, chair_id, provider_id) =
        first_opening(&app, &cookie, &patients[0], 60, "2027-01-04", "2027-01-05").await;

    let book = send(
        &app,
        post_json(
            "/api/appointments",
            Some(&cookie),
            json!({
                "idempotency_key": "w404-book",
                "office_id": DEMO_OFFICE_ID,
                "patient_id": patients[0],
                "appointment_type_id": CROWN_TYPE,
                "operatory_id": chair_id,
                "provider_id": provider_id,
                "starts_local": starts_local,
                "minutes": 60,
                "exam_dentist_id": null
            }),
        ),
    )
    .await;
    assert_eq!(
        book.status,
        StatusCode::OK,
        "{:?}",
        String::from_utf8_lossy(&book.body)
    );
    let source_appt = book.json()["appointment_id"].as_str().unwrap().to_string();

    let add_a = send(
        &app,
        post_json(
            "/api/waitlist",
            Some(&cookie),
            json!({
                "idempotency_key": "wl-a",
                "office_id": DEMO_OFFICE_ID,
                "patient_id": patients[1],
                "provider_id": DENTIST,
                "needed_minutes": 60,
                "priority": "normal",
                "notes": "Crown seat"
            }),
        ),
    )
    .await;
    assert_eq!(add_a.status, StatusCode::OK);
    let entry_a = add_a.json()["entry_id"].as_str().unwrap().to_string();

    let add_b = send(
        &app,
        post_json(
            "/api/waitlist",
            Some(&cookie),
            json!({
                "idempotency_key": "wl-b",
                "office_id": DEMO_OFFICE_ID,
                "patient_id": patients[2],
                "provider_id": DENTIST,
                "needed_minutes": 60,
                "priority": "urgent",
                "notes": "Broken temp"
            }),
        ),
    )
    .await;
    assert_eq!(add_b.status, StatusCode::OK);
    let entry_b = add_b.json()["entry_id"].as_str().unwrap().to_string();

    let add_c = send(
        &app,
        post_json(
            "/api/waitlist",
            Some(&cookie),
            json!({
                "idempotency_key": "wl-c",
                "office_id": DEMO_OFFICE_ID,
                "patient_id": patients[3],
                "needed_minutes": 60,
                "priority": "normal"
            }),
        ),
    )
    .await;
    assert_eq!(add_c.status, StatusCode::OK);

    let add_too_long = send(
        &app,
        post_json(
            "/api/waitlist",
            Some(&cookie),
            json!({
                "idempotency_key": "wl-long",
                "office_id": DEMO_OFFICE_ID,
                "patient_id": patients[4],
                "provider_id": DENTIST,
                "needed_minutes": 90,
                "priority": "urgent"
            }),
        ),
    )
    .await;
    assert_eq!(add_too_long.status, StatusCode::OK);
    let entry_long = add_too_long.json()["entry_id"]
        .as_str()
        .unwrap()
        .to_string();

    let cancel = send(
        &app,
        post_json(
            &format!("/api/appointments/{source_appt}/cancel"),
            Some(&cookie),
            json!({ "reason": "schedule_conflict" }),
        ),
    )
    .await;
    assert_eq!(cancel.status, StatusCode::OK);
    let cancel_json = cancel.json();
    assert_eq!(cancel_json["waitlist_offers_created"], 3);
    assert!(cancel_json["late_cancel_fee_id"].is_null());

    let board = send(
        &app,
        get(
            &format!("/api/waitlist?office_id={DEMO_OFFICE_ID}"),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(board.status, StatusCode::OK);
    let offers = board.json()["offers"].as_array().unwrap().clone();
    assert_eq!(offers.len(), 3);
    assert_eq!(offers[0]["waitlist_entry_id"], entry_b);
    assert_eq!(offers[0]["status"], "offered");
    assert_eq!(offers[1]["waitlist_entry_id"], entry_a);
    assert_eq!(offers[1]["status"], "queued");
    assert_eq!(offers[2]["status"], "queued");

    let offer1 = offers[0]["id"].as_str().unwrap().to_string();
    let offer2 = offers[1]["id"].as_str().unwrap().to_string();
    let offer3 = offers[2]["id"].as_str().unwrap().to_string();

    let accept_queued = send(
        &app,
        post_json(
            &format!("/api/waitlist/offers/{offer2}/accept"),
            Some(&cookie),
            json!({ "idempotency_key": "acc-queued" }),
        ),
    )
    .await;
    assert_eq!(accept_queued.status, StatusCode::CONFLICT);
    assert_eq!(accept_queued.json()["error"], "offer_not_offered");

    let decline1 = send(
        &app,
        post_json(
            &format!("/api/waitlist/offers/{offer1}/decline"),
            Some(&cookie),
            json!({ "idempotency_key": "dec-1" }),
        ),
    )
    .await;
    assert_eq!(decline1.status, StatusCode::OK);
    assert_eq!(decline1.json()["next_offer_id"], offer2);

    let accept2 = send(
        &app,
        post_json(
            &format!("/api/waitlist/offers/{offer2}/accept"),
            Some(&cookie),
            json!({ "idempotency_key": "acc-2" }),
        ),
    )
    .await;
    assert_eq!(accept2.status, StatusCode::OK);
    assert_eq!(accept2.json()["waitlist_entry_id"], entry_a);
    assert!(accept2.json()["appointment_id"].as_str().is_some());

    let accept3 = send(
        &app,
        post_json(
            &format!("/api/waitlist/offers/{offer3}/accept"),
            Some(&cookie),
            json!({ "idempotency_key": "acc-3" }),
        ),
    )
    .await;
    assert_eq!(accept3.status, StatusCode::CONFLICT);
    assert_eq!(accept3.json()["error"], "slot_already_filled");

    let after = send(
        &app,
        get(
            &format!("/api/waitlist?office_id={DEMO_OFFICE_ID}"),
            Some(&cookie),
        ),
    )
    .await;
    let remaining_entries = after.json()["entries"].as_array().unwrap().clone();
    assert!(!remaining_entries.iter().any(|row| row["id"] == entry_a));

    let remove = send(
        &app,
        post_json(
            &format!("/api/waitlist/{entry_long}/remove"),
            Some(&cookie),
            json!({ "idempotency_key": "rm-long" }),
        ),
    )
    .await;
    assert_eq!(remove.status, StatusCode::OK);
}

async fn free_today_afternoon(store: &Store) {
    store
        .call(|db| {
            let cmd_id: String = db
                .conn()
                .query_row("SELECT id FROM command LIMIT 1", [], |row| row.get(0))
                .unwrap();
            db.conn()
                .execute(
                    "UPDATE resource_reservation \
                     SET released_at = '2027-01-04T16:00:00.000Z', \
                         released_command_id = ?1 \
                     WHERE released_at IS NULL \
                       AND starts_at >= '2027-01-04T19:00:00.000Z' \
                       AND starts_at < '2027-01-05T06:00:00.000Z'",
                    [cmd_id],
                )
                .unwrap();
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn w4_05_api_late_cancel_policy_fee_on_ledger_no_claim_and_manager_waiver_vs_front_desk_forbidden()
 {
    let (app, store, manager_cookie) = demo_app_at(2027, 1, 4, 9).await;
    free_today_afternoon(&store).await;
    insert_front_desk_user(&store).await;
    let fd_cookie = sign_in(&app, FRONT_DESK_USER).await;
    let patient_id = first_patients(&store, 1).await.remove(0);

    let set_pol = send(
        &app,
        post_json(
            "/api/practice/policies",
            Some(&manager_cookie),
            json!({
                "idempotency_key": "pol-w405",
                "late_cancel_hours": 24,
                "late_cancel_fee_cents": 7500,
                "late_cancel_fee_code": "D9986",
                "long_visit_threshold_minutes": 120,
                "long_visit_deposit_cents": 0
            }),
        ),
    )
    .await;
    assert_eq!(set_pol.status, StatusCode::OK);
    assert_eq!(set_pol.json()["late_cancel_fee_cents"], 7500);

    let ledger_before = send(
        &app,
        get(
            &format!("/api/patients/{patient_id}/ledger"),
            Some(&manager_cookie),
        ),
    )
    .await;
    assert_eq!(ledger_before.status, StatusCode::OK);
    let balance_before = ledger_before.json()["balance_cents"].as_i64().unwrap();

    let (starts_local, chair_id, provider_id) = first_opening(
        &app,
        &manager_cookie,
        &patient_id,
        90,
        "2027-01-04",
        "2027-01-04",
    )
    .await;
    let book = send(
        &app,
        post_json(
            "/api/appointments",
            Some(&manager_cookie),
            json!({
                "idempotency_key": "w405-book",
                "office_id": DEMO_OFFICE_ID,
                "patient_id": patient_id,
                "appointment_type_id": CROWN_TYPE,
                "operatory_id": chair_id,
                "provider_id": provider_id,
                "starts_local": starts_local,
                "minutes": 90,
                "exam_dentist_id": null
            }),
        ),
    )
    .await;
    assert_eq!(book.status, StatusCode::OK);
    let appt_id = book.json()["appointment_id"].as_str().unwrap().to_string();

    let cancel = send(
        &app,
        post_json(
            &format!("/api/appointments/{appt_id}/cancel"),
            Some(&manager_cookie),
            json!({ "reason": "illness" }),
        ),
    )
    .await;
    assert_eq!(cancel.status, StatusCode::OK);
    let fee_id = cancel.json()["late_cancel_fee_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(cancel.json()["late_cancel_fee_cents"], 7500);

    let ledger_after_fee = send(
        &app,
        get(
            &format!("/api/patients/{patient_id}/ledger"),
            Some(&manager_cookie),
        ),
    )
    .await;
    assert_eq!(ledger_after_fee.status, StatusCode::OK);
    let ledger_json = ledger_after_fee.json();
    assert_eq!(
        ledger_json["balance_cents"].as_i64().unwrap(),
        balance_before + 7500
    );
    let fee_row = ledger_json["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["kind"] == "late_cancel_fee")
        .expect("ledger must include late_cancel_fee row");
    assert_eq!(fee_row["code"], "D9986");
    assert_eq!(fee_row["late_cancel_fee_id"], fee_id);

    let claims_reply = send(
        &app,
        get(
            &format!("/api/patients/{patient_id}/claims"),
            Some(&manager_cookie),
        ),
    )
    .await;
    assert_eq!(claims_reply.status, StatusCode::OK);
    assert!(
        !claims_reply.json()["unclaimed"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["code"] == "D9986"),
        "late cancellation fee must never appear in unclaimed procedures"
    );

    let fd_waive = send(
        &app,
        post_json(
            &format!("/api/late-cancel-fees/{fee_id}/waive"),
            Some(&fd_cookie),
            json!({ "idempotency_key": "fd-waive", "reason": "Not a manager" }),
        ),
    )
    .await;
    assert_eq!(fd_waive.status, StatusCode::FORBIDDEN);

    let blank_waive = send(
        &app,
        post_json(
            &format!("/api/late-cancel-fees/{fee_id}/waive"),
            Some(&manager_cookie),
            json!({ "idempotency_key": "blank-waive", "reason": "   " }),
        ),
    )
    .await;
    assert_eq!(blank_waive.status, StatusCode::CONFLICT);
    assert_eq!(blank_waive.json()["error"], "blank_waive_reason");

    let mgr_waive = send(
        &app,
        post_json(
            &format!("/api/late-cancel-fees/{fee_id}/waive"),
            Some(&manager_cookie),
            json!({ "idempotency_key": "mgr-waive", "reason": "Medical emergency" }),
        ),
    )
    .await;
    assert_eq!(mgr_waive.status, StatusCode::OK);
    assert_eq!(mgr_waive.json()["waive_reason"], "Medical emergency");

    let ledger_after_waive = send(
        &app,
        get(
            &format!("/api/patients/{patient_id}/ledger"),
            Some(&manager_cookie),
        ),
    )
    .await;
    let waived_json = ledger_after_waive.json();
    assert_eq!(
        waived_json["balance_cents"].as_i64().unwrap(),
        balance_before
    );
    assert!(
        waived_json["rows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["kind"] == "fee_waiver" && row["reason"] == "Medical emergency")
    );

    let rewaive = send(
        &app,
        post_json(
            &format!("/api/late-cancel-fees/{fee_id}/waive"),
            Some(&manager_cookie),
            json!({ "idempotency_key": "mgr-waive-2", "reason": "Again" }),
        ),
    )
    .await;
    assert_eq!(rewaive.status, StatusCode::CONFLICT);
    assert_eq!(rewaive.json()["error"], "fee_already_waived");
}

#[tokio::test]
async fn w4_06_api_long_appointment_deposit_blocks_confirm_and_arrive_until_collected_and_applies_to_balance()
 {
    let (app, store, cookie) = demo_app_at(2027, 1, 4, 9).await;
    free_today_afternoon(&store).await;
    let patient_id = first_patients(&store, 1).await.remove(0);

    let set_pol = send(
        &app,
        post_json(
            "/api/practice/policies",
            Some(&cookie),
            json!({
                "idempotency_key": "pol-w406",
                "late_cancel_hours": 24,
                "late_cancel_fee_cents": 0,
                "late_cancel_fee_code": "D9986",
                "long_visit_threshold_minutes": 120,
                "long_visit_deposit_cents": 20000
            }),
        ),
    )
    .await;
    assert_eq!(set_pol.status, StatusCode::OK);

    let (starts_local, chair_id, provider_id) =
        first_opening(&app, &cookie, &patient_id, 180, "2027-01-04", "2027-01-04").await;
    let visit_day = starts_local[..10].to_string();
    let book = send(
        &app,
        post_json(
            "/api/appointments",
            Some(&cookie),
            json!({
                "idempotency_key": "w406-book",
                "office_id": DEMO_OFFICE_ID,
                "patient_id": patient_id,
                "appointment_type_id": CROWN_TYPE,
                "operatory_id": chair_id,
                "provider_id": provider_id,
                "starts_local": starts_local,
                "minutes": 180,
                "exam_dentist_id": null
            }),
        ),
    )
    .await;
    assert_eq!(
        book.status,
        StatusCode::OK,
        "{:?}",
        String::from_utf8_lossy(&book.body)
    );
    let appt_id = book.json()["appointment_id"].as_str().unwrap().to_string();

    let day_before = send(
        &app,
        get(
            &format!("/api/day-book?office_id={DEMO_OFFICE_ID}&date={visit_day}"),
            Some(&cookie),
        ),
    )
    .await;
    let card_before = day_before.json()["appointments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|card| card["appointment_id"] == appt_id)
        .unwrap()
        .clone();
    assert_eq!(card_before["deposit"]["status"], "pending_deposit");
    assert_eq!(card_before["deposit"]["held"], false);
    assert!(
        !card_before["allowed_actions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|action| action == "confirm" || action == "arrive")
    );

    let confirm_blocked = send(
        &app,
        post_empty(
            &format!("/api/appointments/{appt_id}/confirm"),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(confirm_blocked.status, StatusCode::CONFLICT);
    assert_eq!(confirm_blocked.json()["error"], "deposit_required");

    insert_front_desk_user(&store).await;
    let fd_cookie = sign_in(&app, FRONT_DESK_USER).await;
    let arrive_blocked = send(
        &app,
        post_empty(
            &format!("/api/appointments/{appt_id}/arrive"),
            Some(&fd_cookie),
        ),
    )
    .await;
    assert_eq!(arrive_blocked.status, StatusCode::CONFLICT);
    assert_eq!(arrive_blocked.json()["error"], "deposit_required");

    let low_dep = send(
        &app,
        post_json(
            &format!("/api/appointments/{appt_id}/deposit"),
            Some(&fd_cookie),
            json!({
                "idempotency_key": "dep-low",
                "amount_cents": 10000,
                "method": "card"
            }),
        ),
    )
    .await;
    assert_eq!(low_dep.status, StatusCode::CONFLICT);
    assert_eq!(low_dep.json()["error"], "deposit_amount_too_low");

    let collect = send(
        &app,
        post_json(
            &format!("/api/appointments/{appt_id}/deposit"),
            Some(&fd_cookie),
            json!({
                "idempotency_key": "dep-ok",
                "amount_cents": 20000,
                "method": "card"
            }),
        ),
    )
    .await;
    assert_eq!(collect.status, StatusCode::OK);
    let dep_json = collect.json();
    assert_eq!(dep_json["status"], "held");
    assert_eq!(dep_json["held"], true);
    let confirmation = dep_json["confirmation_text"].as_str().unwrap();
    assert!(confirmation.contains("$200.00 deposit"));
    assert!(confirmation.contains("2 hours"));
    assert!(confirmation.contains("applied to your balance"));

    let patient_for_charge = patient_id.clone();
    store
        .call(move |db| {
            let chart_id: String = db
                .conn()
                .query_row(
                    "SELECT id FROM chart WHERE patient_id = ?1 LIMIT 1",
                    [&patient_for_charge],
                    |row| row.get(0),
                )
                .unwrap();
            let code_id: String = db
                .conn()
                .query_row(
                    "SELECT f.procedure_code_id \
                     FROM fee f \
                     JOIN office o ON o.id = ?1 \
                     JOIN practice p ON p.id = o.practice_id \
                       AND p.default_fee_schedule_id = f.fee_schedule_id \
                     JOIN procedurecode pc ON pc.id = f.procedure_code_id \
                     WHERE f.amount_cents >= 30000 \
                       AND f.office_id IS NULL \
                       AND f.provider_id IS NULL \
                       AND pc.treatment_area = 'tooth' \
                     ORDER BY f.procedure_code_id \
                     LIMIT 1",
                    [DEMO_OFFICE_ID],
                    |row| row.get(0),
                )
                .unwrap();
            let proc = clinical::complete_procedure(
                db,
                &CommandRequest {
                    user_id: CLINICIAN_USER,
                    idempotency_key: "w406-complete",
                    request_hash: "w406-complete",
                },
                &CompletedProcedure {
                    chart_id: &chart_id,
                    procedure_code_id: &code_id,
                    service_date: NaiveDate::from_ymd_opt(2027, 1, 4).unwrap(),
                    provider_id: DENTIST,
                    office_id: DEMO_OFFICE_ID,
                    target: AnatomicalTargetInput {
                        numbering_system: Some("universal"),
                        tooth: Some("14"),
                        surfaces: None,
                        region_kind: None,
                        region: None,
                    },
                    plan_item_id: None,
                    material: None,
                    alloy: None,
                    missing_tooth_override: None,
                    appointment_id: None,
                },
            )
            .unwrap();
            charges::post_charge(
                db,
                &CommandRequest {
                    user_id: FRONT_DESK_USER,
                    idempotency_key: "w406-charge",
                    request_hash: "w406-charge",
                },
                &proc.procedure_id,
            )
            .unwrap();
        })
        .await
        .unwrap();

    let ledger_before_apply = send(
        &app,
        get(&format!("/api/patients/{patient_id}/ledger"), Some(&cookie)),
    )
    .await;
    let balance_before_apply = ledger_before_apply.json()["balance_cents"]
        .as_i64()
        .unwrap();

    let apply = send(
        &app,
        post_json(
            &format!("/api/appointments/{appt_id}/deposit/apply"),
            Some(&fd_cookie),
            json!({ "idempotency_key": "dep-apply" }),
        ),
    )
    .await;
    assert_eq!(apply.status, StatusCode::OK);
    assert_eq!(apply.json()["applied_cents"], 20000);

    let ledger_after_apply = send(
        &app,
        get(&format!("/api/patients/{patient_id}/ledger"), Some(&cookie)),
    )
    .await;
    assert_eq!(
        ledger_after_apply.json()["balance_cents"].as_i64().unwrap(),
        balance_before_apply - 20000
    );
}

#[tokio::test]
async fn waitlist_policy_routes_refuse_unknown_fields_and_non_manager_policy_changes() {
    let (app, store, manager_cookie) = demo_app_at(2027, 1, 4, 9).await;
    insert_front_desk_user(&store).await;
    let fd_cookie = sign_in(&app, FRONT_DESK_USER).await;

    let fd_get = send(&app, get("/api/practice/policies", Some(&fd_cookie))).await;
    assert_eq!(fd_get.status, StatusCode::FORBIDDEN);
    let denied_policy_reads: i64 = store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT COUNT(*) FROM audit_event \
                     WHERE user_id = ?1 AND action = 'practice_policies' \
                       AND outcome = 'denied' AND permission = 'setup.catalog'",
                    [FRONT_DESK_USER],
                    |row| row.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(denied_policy_reads, 1);

    let unknown_collect = send(
        &app,
        post_json(
            "/api/appointments/01JD00000000000000000099ZZ/deposit",
            Some(&fd_cookie),
            json!({
                "idempotency_key": "unk-dep-col",
                "amount_cents": 20000,
                "method": "card"
            }),
        ),
    )
    .await;
    assert_eq!(unknown_collect.status, StatusCode::NOT_FOUND);
    assert_eq!(unknown_collect.json()["error"], "unknown_appointment");

    let unknown_apply = send(
        &app,
        post_json(
            "/api/appointments/01JD00000000000000000099ZZ/deposit/apply",
            Some(&fd_cookie),
            json!({
                "idempotency_key": "unk-dep-app"
            }),
        ),
    )
    .await;
    assert_eq!(unknown_apply.status, StatusCode::NOT_FOUND);
    assert_eq!(unknown_apply.json()["error"], "unknown_appointment");

    let fd_post = send(
        &app,
        post_json(
            "/api/practice/policies",
            Some(&fd_cookie),
            json!({
                "idempotency_key": "fd-pol",
                "late_cancel_hours": 24,
                "late_cancel_fee_cents": 7500,
                "late_cancel_fee_code": "D9986",
                "long_visit_threshold_minutes": 120,
                "long_visit_deposit_cents": 20000
            }),
        ),
    )
    .await;
    assert_eq!(fd_post.status, StatusCode::FORBIDDEN);

    let bad_policy = send(
        &app,
        post_json(
            "/api/practice/policies",
            Some(&manager_cookie),
            json!({
                "idempotency_key": "bad-pol",
                "late_cancel_hours": 24,
                "late_cancel_fee_cents": 7500,
                "late_cancel_fee_code": "D9986",
                "long_visit_threshold_minutes": 120,
                "long_visit_deposit_cents": 20000,
                "unexpected": true
            }),
        ),
    )
    .await;
    assert_eq!(bad_policy.status, StatusCode::BAD_REQUEST);

    let bad_waitlist = send(
        &app,
        post_json(
            "/api/waitlist",
            Some(&manager_cookie),
            json!({
                "idempotency_key": "bad-wl",
                "office_id": DEMO_OFFICE_ID,
                "patient_id": "01JD0000000000000000000001",
                "needed_minutes": 60,
                "extra": 1
            }),
        ),
    )
    .await;
    assert_eq!(bad_waitlist.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn api_office_cancelled_round_trips_and_suppresses_late_cancel_fee() {
    let (app, store, manager_cookie) = demo_app_at(2027, 1, 4, 9).await;
    free_today_afternoon(&store).await;
    let patient_id = first_patients(&store, 1).await.remove(0);

    let set_pol = send(
        &app,
        post_json(
            "/api/practice/policies",
            Some(&manager_cookie),
            json!({
                "idempotency_key": "pol-office-cancel",
                "late_cancel_hours": 24,
                "late_cancel_fee_cents": 7500,
                "late_cancel_fee_code": "D9986",
                "long_visit_threshold_minutes": 120,
                "long_visit_deposit_cents": 0
            }),
        ),
    )
    .await;
    assert_eq!(set_pol.status, StatusCode::OK);

    let (starts_local, chair_id, provider_id) = first_opening(
        &app,
        &manager_cookie,
        &patient_id,
        60,
        "2027-01-04",
        "2027-01-04",
    )
    .await;
    let book = send(
        &app,
        post_json(
            "/api/appointments",
            Some(&manager_cookie),
            json!({
                "idempotency_key": "book-office-cancel",
                "patient_id": patient_id,
                "office_id": DEMO_OFFICE_ID,
                "appointment_type_id": CROWN_TYPE,
                "starts_local": starts_local,
                "minutes": 60,
                "operatory_id": chair_id,
                "provider_id": provider_id,
                "exam_dentist_id": null
            }),
        ),
    )
    .await;
    assert_eq!(book.status, StatusCode::OK);
    let appointment_id = book.json()["appointment_id"].as_str().unwrap().to_string();

    let cancel = send(
        &app,
        post_json(
            &format!("/api/appointments/{appointment_id}/cancel"),
            Some(&manager_cookie),
            json!({ "reason": "office_cancelled" }),
        ),
    )
    .await;
    assert_eq!(cancel.status, StatusCode::OK);
    let cancel_json = cancel.json();
    assert!(cancel_json["late_cancel_fee_id"].is_null());
    assert!(cancel_json["late_cancel_fee_cents"].is_null());

    let cancelled_list = send(&app, get("/api/cancelled-visits", Some(&manager_cookie))).await;
    assert_eq!(cancelled_list.status, StatusCode::OK);
    let row = cancelled_list
        .json()
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["appointment_id"] == appointment_id)
        .cloned()
        .expect("cancelled row present");
    assert_eq!(row["cancel_reason"], "office_cancelled");
}
