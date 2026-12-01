use api::app::{AppState, Mode, router};
use api::store::Store;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use chrono::{FixedOffset, NaiveDate, TimeZone};
use prakari::clinical::{self, AnatomicalTargetInput, CompletedProcedure};
use prakari::commands::CommandRequest;
use prakari::db::{Clock, Db};
use prakari::demo::{self, DEMO_BILLING_USER_ID, DEMO_OFFICE_ID};
use serde_json::{Value, json};
use tower::ServiceExt;

const CLINICIAN: &str = "01JD0000000000000000000012";
const UNKNOWN_ID: &str = "01JA00000000000000000000FE";
const DUE: &str = "2026-11-30";
const DENTIST: &str = "01JD0000000000000000000030";

struct Reply {
    status: StatusCode,
    body: Vec<u8>,
    set_cookie: Option<String>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }
}

struct Office {
    app: Router,
    store: Store,
    chart_id: String,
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
        body,
        set_cookie,
    }
}

async fn office() -> Office {
    let instant = FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(2026, 11, 3, 12, 0, 0)
        .unwrap();
    let db = Db::create_prakari_in_memory(Clock::Fixed(instant)).unwrap();
    demo::seed_demo(&db, instant.date_naive(), &demo::EVERY_WEEKDAY).unwrap();
    let store = Store::spawn(db);
    let chart_id = text(
        &store,
        "SELECT chart.id FROM chart JOIN patient ON patient.id = chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         WHERE person.last_name = 'Vega' AND chart.role = 'office'",
        "",
    )
    .await;
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    Office {
        app,
        store,
        chart_id,
    }
}

async fn text(store: &Store, sql: &str, bound: &str) -> String {
    let sql = sql.to_string();
    let bound = bound.to_string();
    store
        .call(move |db| {
            if bound.is_empty() {
                db.conn().query_row(&sql, [], |row| row.get(0)).unwrap()
            } else {
                db.conn()
                    .query_row(&sql, [&bound], |row| row.get(0))
                    .unwrap()
            }
        })
        .await
        .unwrap()
}

async fn cookie(app: &Router, user_id: &str) -> String {
    let reply = send(
        app,
        Request::builder()
            .method(Method::POST)
            .uri("/api/session")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json!({ "user_id": user_id }).to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    reply
        .set_cookie
        .as_deref()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

async fn post(office: &Office, cookie: &str, chart_id: &str, key: &str, command: Value) -> Reply {
    send(
        &office.app,
        Request::builder()
            .method(Method::POST)
            .uri(format!("/api/charts/{chart_id}/commands"))
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::COOKIE, cookie)
            .body(Body::from(
                json!({ "idempotency_key": key, "commands": [command] }).to_string(),
            ))
            .unwrap(),
    )
    .await
}

async fn summary(office: &Office, cookie: &str) -> Value {
    send(
        &office.app,
        Request::builder()
            .method(Method::GET)
            .uri(format!("/api/charts/{}/summary", office.chart_id))
            .header(header::COOKIE, cookie)
            .body(Body::empty())
            .unwrap(),
    )
    .await
    .json()
}

async fn item_on_tooth(office: &Office, tooth: &str) -> String {
    text(
        &office.store,
        "SELECT item.id FROM treatment_plan_item item \
         JOIN treatment_plan_version version ON version.id = item.version_id \
         JOIN anatomical_target target ON target.plan_item_id = item.id \
         WHERE version.status = 'current' AND target.tooth = ?1",
        tooth,
    )
    .await
}

async fn send_command(office: &Office, item: &str) -> Value {
    let lab_id = text(
        &office.store,
        "SELECT id FROM lab WHERE name = 'Dental Arts'",
        "",
    )
    .await;
    json!({
        "command": "send_lab_case",
        "plan_item_ids": [item],
        "lab_id": lab_id,
        "provider_id": DENTIST,
        "material": "Zirconia",
        "shade": "A2",
        "impression_on": "2026-11-03",
        "impression_method": "scan",
        "due_on": DUE,
    })
}

fn advance_command(lab_case_id: &str, stage: &str) -> Value {
    json!({ "command": "advance_lab_case", "lab_case_id": lab_case_id, "stage": stage })
}

fn receive_command(lab_case_id: &str) -> Value {
    json!({ "command": "receive_lab_case", "lab_case_id": lab_case_id })
}

fn invoice_command(lab_case_id: &str, amount_cents: i64, invoice_number: Option<&str>) -> Value {
    match invoice_number {
        Some(number) => json!({
            "command": "record_lab_invoice",
            "lab_case_id": lab_case_id,
            "amount_cents": amount_cents,
            "invoice_number": number,
        }),
        None => json!({
            "command": "record_lab_invoice",
            "lab_case_id": lab_case_id,
            "amount_cents": amount_cents,
        }),
    }
}

async fn lab_case_of(office: &Office, item: &str) -> String {
    text(
        &office.store,
        "SELECT lab_case_id FROM lab_case_item WHERE plan_item_id = ?1",
        item,
    )
    .await
}

fn refusal_of(reply: &Reply) -> (String, String) {
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.json());
    let body = reply.json();
    (
        body["error"].as_str().unwrap().to_string(),
        body["message"].as_str().unwrap().to_string(),
    )
}

async fn complete_item(office: &Office, item: &str) {
    let chart_id = office.chart_id.clone();
    let item = item.to_string();
    office
        .store
        .call(move |db| {
            let (code_id, provider_id): (String, String) = db
                .conn()
                .query_row(
                    "SELECT item.procedure_code_id, (SELECT id FROM provider LIMIT 1) \
                     FROM treatment_plan_item item WHERE item.id = ?1",
                    [&item],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            clinical::complete_procedure(
                db,
                &CommandRequest {
                    user_id: CLINICIAN,
                    idempotency_key: "complete",
                    request_hash: "complete",
                },
                &CompletedProcedure {
                    chart_id: &chart_id,
                    procedure_code_id: &code_id,
                    service_date: NaiveDate::from_ymd_opt(2026, 11, 3).unwrap(),
                    provider_id: &provider_id,
                    office_id: DEMO_OFFICE_ID,
                    target: AnatomicalTargetInput {
                        numbering_system: Some("universal"),
                        tooth: Some("22"),
                        surfaces: None,
                        region_kind: None,
                        region: None,
                    },
                    plan_item_id: Some(&item),
                    material: None,
                    alloy: None,
                    missing_tooth_override: None,
                    appointment_id: None,
                },
            )
            .unwrap();
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn sending_then_receiving_a_lab_case_shows_in_the_summary_and_is_not_undoable() {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    let item = item_on_tooth(&office, "21").await;
    let sent = post(
        &office,
        &session,
        &office.chart_id,
        "send",
        send_command(&office, &item).await,
    )
    .await;
    assert_eq!(sent.status, StatusCode::OK, "{}", sent.json());
    assert_eq!(sent.json()["undoable"], json!(false));
    let id = lab_case_of(&office, &item).await;
    let listed = summary(&office, &session).await["lab_cases"].clone();
    let ours = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["id"] == json!(id))
        .unwrap();
    assert_eq!(ours["stage"], "sent");
    assert_eq!(ours["lab_name"], "Dental Arts");
    assert_eq!(ours["due_on"], DUE);
    assert_eq!(ours["visit_date"], Value::Null);
    let received = post(
        &office,
        &session,
        &office.chart_id,
        "receive",
        receive_command(&id),
    )
    .await;
    assert_eq!(received.status, StatusCode::OK, "{}", received.json());
    assert_eq!(received.json()["undoable"], json!(false));
    let listed = summary(&office, &session).await["lab_cases"].clone();
    let ours = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["id"] == json!(id))
        .unwrap();
    assert_eq!(ours["stage"], "received");
    assert_eq!(ours["received_on"], "2026-11-03");
}

#[tokio::test]
async fn a_lab_case_already_out_returns_its_staff_sentence() {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    let item = item_on_tooth(&office, "21").await;
    post(
        &office,
        &session,
        &office.chart_id,
        "send",
        send_command(&office, &item).await,
    )
    .await;
    let again = post(
        &office,
        &session,
        &office.chart_id,
        "again",
        send_command(&office, &item).await,
    )
    .await;
    assert_eq!(
        refusal_of(&again),
        (
            "lab_case_already_out".to_string(),
            "That lab case is already out at the lab. Mark it received when it comes back."
                .to_string()
        )
    );
}

#[tokio::test]
async fn a_lab_case_already_back_returns_its_staff_sentence() {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    let item = item_on_tooth(&office, "21").await;
    post(
        &office,
        &session,
        &office.chart_id,
        "send",
        send_command(&office, &item).await,
    )
    .await;
    let id = lab_case_of(&office, &item).await;
    post(
        &office,
        &session,
        &office.chart_id,
        "receive",
        receive_command(&id),
    )
    .await;
    let again = post(
        &office,
        &session,
        &office.chart_id,
        "again",
        receive_command(&id),
    )
    .await;
    assert_eq!(
        refusal_of(&again),
        (
            "lab_case_already_back".to_string(),
            "That lab case is already back. Send it again to record a remake.".to_string()
        )
    );
}

#[tokio::test]
async fn receiving_with_no_lab_case_returns_its_staff_sentence() {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    let reply = post(
        &office,
        &session,
        &office.chart_id,
        "receive",
        receive_command(UNKNOWN_ID),
    )
    .await;
    assert_eq!(
        refusal_of(&reply),
        (
            "no_lab_case".to_string(),
            "There is no lab case to mark as received. Send one first.".to_string()
        )
    );
}

#[tokio::test]
async fn a_completed_plan_item_returns_the_completed_sentence_when_sent() {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    let completed = item_on_tooth(&office, "22").await;
    complete_item(&office, &completed).await;
    let reply = post(
        &office,
        &session,
        &office.chart_id,
        "send",
        send_command(&office, &completed).await,
    )
    .await;
    assert_eq!(
        refusal_of(&reply),
        (
            "plan_item_already_completed".to_string(),
            "That plan item is already completed.".to_string()
        )
    );
}

#[tokio::test]
async fn a_plan_item_from_another_chart_is_a_chart_mismatch() {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    let other_chart = text(
        &office.store,
        "SELECT chart.id FROM chart WHERE chart.role = 'office' AND chart.id <> ?1 ORDER BY chart.id LIMIT 1",
        &office.chart_id,
    )
    .await;
    let item = item_on_tooth(&office, "21").await;
    let reply = post(
        &office,
        &session,
        &other_chart,
        "send",
        send_command(&office, &item).await,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.json()["error"], "chart_mismatch");
}

#[tokio::test]
async fn a_user_without_chart_record_is_forbidden_from_sending_and_receiving() {
    let office = office().await;
    let session = cookie(&office.app, DEMO_BILLING_USER_ID).await;
    let item = item_on_tooth(&office, "21").await;
    for (key, command) in [
        ("send", send_command(&office, &item).await),
        ("advance", advance_command(UNKNOWN_ID, "shipped")),
        ("receive", receive_command(UNKNOWN_ID)),
        ("invoice", invoice_command(UNKNOWN_ID, 78_000, Some("DA-1"))),
    ] {
        let reply = post(&office, &session, &office.chart_id, key, command).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{key}");
    }
}

#[tokio::test]
async fn a_completed_item_whose_case_is_still_out_returns_the_completed_sentence_when_sent_again() {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    let item = item_on_tooth(&office, "22").await;
    let first = post(
        &office,
        &session,
        &office.chart_id,
        "send",
        send_command(&office, &item).await,
    )
    .await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.json());
    complete_item(&office, &item).await;
    let again = post(
        &office,
        &session,
        &office.chart_id,
        "again",
        send_command(&office, &item).await,
    )
    .await;
    assert_eq!(
        refusal_of(&again),
        (
            "plan_item_already_completed".to_string(),
            "That plan item is already completed.".to_string()
        )
    );
}

#[tokio::test]
async fn undoing_a_plan_entry_whose_item_has_a_lab_case_returns_its_staff_sentence() {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    let code = text(
        &office.store,
        "SELECT id FROM procedurecode ORDER BY id LIMIT 1",
        "",
    )
    .await;
    let planned = post(
        &office,
        &session,
        &office.chart_id,
        "plan",
        json!({
            "command": "plan_items",
            "items": [{
                "procedure_code_id": code,
                "phase": 1,
                "target": null,
                "material": null,
                "alloy": null,
            }],
        }),
    )
    .await;
    assert_eq!(planned.status, StatusCode::OK, "{}", planned.json());
    let plan_command = planned.json()["command_id"].as_str().unwrap().to_string();
    let item = text(
        &office.store,
        "SELECT item.id FROM treatment_plan_item item \
         JOIN chart_event event ON event.id = item.last_event_id WHERE event.command_id = ?1 \
         AND item.id NOT IN (SELECT json_extract(payload, '$.item_id') FROM chart_event \
                             WHERE type = 'item_added' AND command_id <> ?1)",
        &plan_command,
    )
    .await;
    let sent = post(
        &office,
        &session,
        &office.chart_id,
        "send",
        send_command(&office, &item).await,
    )
    .await;
    assert_eq!(sent.status, StatusCode::OK, "{}", sent.json());
    let undo = post(
        &office,
        &session,
        &office.chart_id,
        "undo",
        json!({ "command": "undo", "undone_command_id": plan_command, "reason": "mistake" }),
    )
    .await;
    assert_eq!(
        refusal_of(&undo),
        (
            "plan_item_has_lab_case".to_string(),
            "A lab case was sent for this plan item, so the plan entry can't be undone."
                .to_string()
        )
    );
}

#[tokio::test]
async fn sending_a_declined_item_returns_a_conflict_with_the_exact_staff_sentence() {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    let item = item_on_tooth(&office, "21").await;
    let declined = post(
        &office,
        &session,
        &office.chart_id,
        "decline",
        json!({"command": "decline_plan_item", "plan_item_id": item}),
    )
    .await;
    assert_eq!(declined.status, StatusCode::OK, "{}", declined.json());
    let reply = post(
        &office,
        &session,
        &office.chart_id,
        "send",
        send_command(&office, &item).await,
    )
    .await;
    assert_eq!(
        refusal_of(&reply),
        (
            "plan_item_declined".to_string(),
            "That plan item was declined. Accept it before sending lab work.".to_string()
        )
    );
}

#[tokio::test]
async fn advancing_a_lab_case_through_at_lab_and_shipped_updates_summary_and_refuses_repeat_steps()
{
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    let item = item_on_tooth(&office, "21").await;
    post(
        &office,
        &session,
        &office.chart_id,
        "send",
        send_command(&office, &item).await,
    )
    .await;
    let id = lab_case_of(&office, &item).await;
    let other_chart = text(
        &office.store,
        "SELECT chart.id FROM chart WHERE chart.role = 'office' AND chart.id <> ?1 ORDER BY chart.id LIMIT 1",
        &office.chart_id,
    )
    .await;
    let wrong_chart = post(
        &office,
        &session,
        &other_chart,
        "wrong-chart",
        advance_command(&id, "at_lab"),
    )
    .await;
    assert_eq!(wrong_chart.status, StatusCode::CONFLICT);
    assert_eq!(wrong_chart.json()["error"], "chart_mismatch");

    let at_lab = post(
        &office,
        &session,
        &office.chart_id,
        "at-lab",
        advance_command(&id, "at_lab"),
    )
    .await;
    assert_eq!(at_lab.status, StatusCode::OK, "{}", at_lab.json());
    assert_eq!(at_lab.json()["undoable"], json!(false));
    let listed = summary(&office, &session).await["lab_cases"].clone();
    let ours = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["id"] == json!(id))
        .unwrap();
    assert_eq!(ours["stage"], "at_lab");
    assert_eq!(ours["at_lab_on"], "2026-11-03");
    assert_eq!(ours["shipped_on"], Value::Null);
    assert_eq!(
        ours["allowed_actions"],
        json!(["ship", "receive", "invoice", "link_visit"])
    );

    let repeat = post(
        &office,
        &session,
        &office.chart_id,
        "at-lab-again",
        advance_command(&id, "at_lab"),
    )
    .await;
    assert_eq!(
        refusal_of(&repeat),
        (
            "lab_case_already_reached".to_string(),
            "That lab case has already reached that step.".to_string()
        )
    );

    let shipped = post(
        &office,
        &session,
        &office.chart_id,
        "shipped",
        advance_command(&id, "shipped"),
    )
    .await;
    assert_eq!(shipped.status, StatusCode::OK, "{}", shipped.json());
    assert_eq!(shipped.json()["undoable"], json!(false));
    let listed = summary(&office, &session).await["lab_cases"].clone();
    let ours = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["id"] == json!(id))
        .unwrap();
    assert_eq!(ours["stage"], "shipped");
    assert_eq!(ours["at_lab_on"], "2026-11-03");
    assert_eq!(ours["shipped_on"], "2026-11-03");
    assert_eq!(
        ours["allowed_actions"],
        json!(["receive", "invoice", "link_visit"])
    );

    let received = post(
        &office,
        &session,
        &office.chart_id,
        "receive",
        receive_command(&id),
    )
    .await;
    assert_eq!(received.status, StatusCode::OK, "{}", received.json());
    let after_back = post(
        &office,
        &session,
        &office.chart_id,
        "ship-after-back",
        advance_command(&id, "shipped"),
    )
    .await;
    assert_eq!(
        refusal_of(&after_back),
        (
            "lab_case_already_back".to_string(),
            "That lab case is already back. Send it again to record a remake.".to_string()
        )
    );
}

#[tokio::test]
async fn recording_a_lab_invoice_updates_cost_and_margin_without_posting_to_the_journal() {
    let office = office().await;
    let session = cookie(&office.app, CLINICIAN).await;
    let tooth_21 = item_on_tooth(&office, "21").await;
    let tooth_22 = item_on_tooth(&office, "22").await;
    let lab_id = text(
        &office.store,
        "SELECT id FROM lab WHERE name = 'Dental Arts'",
        "",
    )
    .await;
    let sent = post(
        &office,
        &session,
        &office.chart_id,
        "send-bridge",
        json!({
            "command": "send_lab_case",
            "plan_item_ids": [tooth_21, tooth_22],
            "lab_id": lab_id,
            "provider_id": DENTIST,
            "material": "Zirconia",
            "shade": "A2",
            "impression_on": "2026-11-03",
            "impression_method": "scan",
            "due_on": DUE,
        }),
    )
    .await;
    assert_eq!(sent.status, StatusCode::OK, "{}", sent.json());
    let case_id = lab_case_of(&office, &tooth_21).await;

    let before_summary = summary(&office, &session).await;
    let plan_items = before_summary["plan"]["items"].as_array().unwrap();
    let expected_fee: i64 = [tooth_21.as_str(), tooth_22.as_str()]
        .into_iter()
        .map(|item_id| {
            plan_items
                .iter()
                .find(|entry| entry["plan_item_id"] == json!(item_id))
                .unwrap()["fee_cents"]
                .as_i64()
                .unwrap()
        })
        .sum();
    let journal_before: i64 = office
        .store
        .call(|db| {
            db.conn()
                .query_row("SELECT COUNT(*) FROM journal_entry", [], |row| row.get(0))
                .unwrap()
        })
        .await
        .unwrap();

    let other_chart = text(
        &office.store,
        "SELECT chart.id FROM chart WHERE chart.role = 'office' AND chart.id <> ?1 ORDER BY chart.id LIMIT 1",
        &office.chart_id,
    )
    .await;
    let wrong_chart = post(
        &office,
        &session,
        &other_chart,
        "inv-wrong-chart",
        invoice_command(&case_id, 78_000, Some("DA-5531")),
    )
    .await;
    assert_eq!(wrong_chart.status, StatusCode::CONFLICT);
    assert_eq!(wrong_chart.json()["error"], "chart_mismatch");

    let missing = post(
        &office,
        &session,
        &office.chart_id,
        "inv-missing",
        invoice_command(UNKNOWN_ID, 78_000, Some("DA-5531")),
    )
    .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);

    let negative = post(
        &office,
        &session,
        &office.chart_id,
        "inv-negative",
        invoice_command(&case_id, -1, Some("DA-5531")),
    )
    .await;
    assert_eq!(
        refusal_of(&negative),
        (
            "lab_case_invoice_negative".to_string(),
            "The lab invoice amount cannot be less than zero.".to_string()
        )
    );

    let recorded = post(
        &office,
        &session,
        &office.chart_id,
        "inv-first",
        invoice_command(&case_id, 78_000, Some("  DA-5531  ")),
    )
    .await;
    assert_eq!(recorded.status, StatusCode::OK, "{}", recorded.json());
    assert_eq!(recorded.json()["undoable"], json!(false));

    let after_first = summary(&office, &session).await;
    let ours = after_first["lab_cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["id"] == json!(case_id))
        .unwrap();
    assert_eq!(ours["cost_cents"], json!(78_000));
    assert_eq!(ours["invoice_number"], json!("DA-5531"));
    assert_eq!(ours["invoiced_on"], json!("2026-11-03"));
    assert_eq!(ours["fee_cents"], json!(expected_fee));
    assert_eq!(ours["margin_cents"], json!(expected_fee - 78_000));

    let replaced = post(
        &office,
        &session,
        &office.chart_id,
        "inv-zero",
        invoice_command(&case_id, 0, Some("   ")),
    )
    .await;
    assert_eq!(replaced.status, StatusCode::OK, "{}", replaced.json());
    let after_zero = summary(&office, &session).await;
    let ours_zero = after_zero["lab_cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["id"] == json!(case_id))
        .unwrap();
    assert_eq!(ours_zero["cost_cents"], json!(0));
    assert_eq!(ours_zero["invoice_number"], Value::Null);
    assert_eq!(ours_zero["invoiced_on"], json!("2026-11-03"));
    assert_eq!(ours_zero["margin_cents"], json!(expected_fee));

    let over_fee = post(
        &office,
        &session,
        &office.chart_id,
        "inv-over",
        invoice_command(&case_id, expected_fee + 4_500, None),
    )
    .await;
    assert_eq!(over_fee.status, StatusCode::OK, "{}", over_fee.json());
    let after_over = summary(&office, &session).await;
    let ours_over = after_over["lab_cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["id"] == json!(case_id))
        .unwrap();
    assert_eq!(ours_over["cost_cents"], json!(expected_fee + 4_500));
    assert_eq!(ours_over["margin_cents"], json!(-4_500));

    let (journal_after, invoice_events, invoice_audits): (i64, i64, i64) = office
        .store
        .call({
            let case_id = case_id.clone();
            move |db| {
                let journal_after: i64 = db
                    .conn()
                    .query_row("SELECT COUNT(*) FROM journal_entry", [], |row| row.get(0))
                    .unwrap();
                let invoice_events: i64 = db
                    .conn()
                    .query_row(
                        "SELECT COUNT(*) FROM chart_event \
                         WHERE stream_type = 'lab_case' AND stream_id = ?1 \
                           AND type = 'lab_case_invoiced'",
                        [&case_id],
                        |row| row.get(0),
                    )
                    .unwrap();
                let invoice_audits: i64 = db
                    .conn()
                    .query_row(
                        "SELECT COUNT(*) FROM audit_event \
                         WHERE action = 'record_lab_invoice' AND outcome = 'success' \
                           AND target_id = ?1",
                        [&case_id],
                        |row| row.get(0),
                    )
                    .unwrap();
                (journal_after, invoice_events, invoice_audits)
            }
        })
        .await
        .unwrap();
    assert_eq!(journal_after, journal_before);
    assert_eq!(invoice_events, 3);
    assert_eq!(invoice_audits, 3);

    office
        .store
        .call({
            let case_id = case_id.clone();
            move |db| {
                let reader = prakari::commands::Reader { user_id: CLINICIAN };
                let stored = prakari::lab_cases::stored_lab_case(db, &reader, &case_id)
                    .unwrap()
                    .unwrap();
                let replayed = prakari::lab_cases::replay_lab_case(db, &reader, &case_id)
                    .unwrap()
                    .unwrap();
                assert_eq!(replayed, stored);
            }
        })
        .await
        .unwrap();

    office
        .store
        .call(move |db| {
            db.conn()
                .execute(
                    "DELETE FROM fee WHERE procedure_code_id = \
                     (SELECT procedure_code_id FROM treatment_plan_item WHERE id = ?1)",
                    [&tooth_22],
                )
                .unwrap();
        })
        .await
        .unwrap();
    let without_fee = summary(&office, &session).await;
    let ours_unpriced = without_fee["lab_cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["id"] == json!(case_id))
        .unwrap();
    assert_eq!(ours_unpriced["cost_cents"], json!(expected_fee + 4_500));
    assert_eq!(ours_unpriced["fee_cents"], Value::Null);
    assert_eq!(ours_unpriced["margin_cents"], Value::Null);
}

#[tokio::test]
async fn try_in_patient_contact_and_seat_relink_routes_enforce_strict_payloads_refusals_and_day_book_state()
 {
    const TC_USER: &str = "01JD0000000000000000000020";
    let office = office().await;
    let tc = cookie(&office.app, TC_USER).await;
    let clinician = cookie(&office.app, CLINICIAN).await;

    let (maren_chart, late_case_id, seat_visit_id): (String, String, String) = office
        .store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT lab_case.chart_id, lab_case.id, lab_case.appointment_id \
                     FROM lab_case \
                     JOIN chart ON chart.id = lab_case.chart_id \
                     JOIN patient ON patient.id = chart.patient_id \
                     JOIN person ON person.id = patient.person_id \
                     WHERE person.last_name = 'Solberg'",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .unwrap()
        })
        .await
        .unwrap();

    let day_before = send(
        &office.app,
        Request::builder()
            .method(Method::GET)
            .uri(format!(
                "/api/day-book?office_id={DEMO_OFFICE_ID}&date=2026-11-04"
            ))
            .header(header::COOKIE, &tc)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(day_before.status, StatusCode::OK);
    let maren_card = day_before.json()["appointments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|card| card["appointment_id"] == json!(seat_visit_id))
        .unwrap()
        .clone();
    assert_eq!(
        maren_card["lab"],
        json!({
            "lab_case_id": late_case_id,
            "items_text": "#12 #13 #14",
            "lab_name": "Dental Arts",
            "lab_phone": "312-555-0142",
            "stage": "shipped",
            "overdue": true,
            "due_on": "2026-11-03",
            "is_try_in": false,
            "call_name": "Maren Solberg",
            "call_phone": "3125550199",
            "allowed_actions": ["try_in", "record_contact"]
        })
    );

    let stray_try_in = send(
        &office.app,
        Request::builder()
            .method(Method::POST)
            .uri(format!("/api/lab-cases/{late_case_id}/try-in"))
            .header(header::COOKIE, &tc)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({
                    "idempotency_key": "stray-try-in",
                    "appointment_id": seat_visit_id,
                    "stray": true
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(stray_try_in.status, StatusCode::BAD_REQUEST);

    let wrong_visit = send(
        &office.app,
        Request::builder()
            .method(Method::POST)
            .uri(format!("/api/lab-cases/{late_case_id}/try-in"))
            .header(header::COOKIE, &tc)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({
                    "idempotency_key": "wrong-visit",
                    "appointment_id": UNKNOWN_ID
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(wrong_visit.status, StatusCode::CONFLICT);
    assert_eq!(
        wrong_visit.json(),
        json!({
            "error": "lab_case_visit_not_seat",
            "message": "That visit is not the seat visit for this lab case."
        })
    );

    let converted = send(
        &office.app,
        Request::builder()
            .method(Method::POST)
            .uri(format!("/api/lab-cases/{late_case_id}/try-in"))
            .header(header::COOKIE, &tc)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({
                    "idempotency_key": "make-try-in",
                    "appointment_id": seat_visit_id
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(converted.status, StatusCode::OK, "{}", converted.json());
    assert_eq!(converted.json(), json!({ "lab_case_id": late_case_id }));

    let day_after = send(
        &office.app,
        Request::builder()
            .method(Method::GET)
            .uri(format!(
                "/api/day-book?office_id={DEMO_OFFICE_ID}&date=2026-11-04"
            ))
            .header(header::COOKIE, &tc)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    let try_in_card = day_after.json()["appointments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|card| card["appointment_id"] == json!(seat_visit_id))
        .unwrap()
        .clone();
    assert_eq!(try_in_card["lab"]["is_try_in"], json!(true));
    assert_eq!(
        try_in_card["lab"]["allowed_actions"],
        json!(["record_contact"])
    );

    let stray_contact = send(
        &office.app,
        Request::builder()
            .method(Method::POST)
            .uri(format!("/api/lab-cases/{late_case_id}/patient-contacts"))
            .header(header::COOKIE, &tc)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({
                    "idempotency_key": "stray-contact",
                    "appointment_id": seat_visit_id,
                    "outcome": "told",
                    "extra": 1
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(stray_contact.status, StatusCode::BAD_REQUEST);

    let unlinked_contact = send(
        &office.app,
        Request::builder()
            .method(Method::POST)
            .uri(format!("/api/lab-cases/{late_case_id}/patient-contacts"))
            .header(header::COOKIE, &tc)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({
                    "idempotency_key": "unlinked-contact",
                    "appointment_id": UNKNOWN_ID,
                    "outcome": "told"
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(unlinked_contact.status, StatusCode::CONFLICT);
    assert_eq!(
        unlinked_contact.json(),
        json!({
            "error": "lab_case_visit_not_linked",
            "message": "That visit is not linked to this lab case."
        })
    );

    let contacted = send(
        &office.app,
        Request::builder()
            .method(Method::POST)
            .uri(format!("/api/lab-cases/{late_case_id}/patient-contacts"))
            .header(header::COOKIE, &tc)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({
                    "idempotency_key": "told-maren",
                    "appointment_id": seat_visit_id,
                    "outcome": "told"
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(contacted.status, StatusCode::OK, "{}", contacted.json());
    assert!(contacted.json()["contact_id"].as_str().is_some());

    let chart_mismatch = send(
        &office.app,
        Request::builder()
            .method(Method::POST)
            .uri(format!("/api/charts/{}/commands", office.chart_id))
            .header(header::COOKIE, &clinician)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({
                    "idempotency_key": "relink-wrong-chart",
                    "commands": [{
                        "command": "link_lab_case_visit",
                        "lab_case_id": late_case_id,
                        "appointment_id": null
                    }]
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(chart_mismatch.status, StatusCode::CONFLICT);
    assert_eq!(chart_mismatch.json()["error"], json!("chart_mismatch"));

    let relink_try_in = send(
        &office.app,
        Request::builder()
            .method(Method::POST)
            .uri(format!("/api/charts/{maren_chart}/commands"))
            .header(header::COOKIE, &clinician)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({
                    "idempotency_key": "relink-same-try-in",
                    "commands": [{
                        "command": "link_lab_case_visit",
                        "lab_case_id": late_case_id,
                        "appointment_id": seat_visit_id
                    }]
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(relink_try_in.status, StatusCode::CONFLICT);
    assert_eq!(
        relink_try_in.json(),
        json!({
            "error": "lab_case_visit_is_try_in",
            "message": "That visit is already the try-in for this lab case. Choose a different visit as the seat visit."
        })
    );

    let received_case_id = text(
        &office.store,
        "SELECT lab_case.id FROM lab_case WHERE chart_id = ?1 LIMIT 1",
        &office.chart_id,
    )
    .await;
    let received_seat_id = text(
        &office.store,
        "SELECT appointment_id FROM lab_case WHERE id = ?1",
        &received_case_id,
    )
    .await;
    let received_try_in = send(
        &office.app,
        Request::builder()
            .method(Method::POST)
            .uri(format!("/api/lab-cases/{received_case_id}/try-in"))
            .header(header::COOKIE, &tc)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({
                    "idempotency_key": "received-try-in",
                    "appointment_id": received_seat_id
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(received_try_in.status, StatusCode::CONFLICT);
    assert_eq!(
        received_try_in.json(),
        json!({
            "error": "lab_case_already_back",
            "message": "That lab case is already back."
        })
    );
}
