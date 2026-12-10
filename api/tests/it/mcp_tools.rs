use api::app::{AppState, Mode, router};
use api::startup;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use chrono::Days;
use prakari::api_clients::{self, NewApiClient};
use prakari::commands::CommandRequest;
use prakari::demo::DEMO_OFFICE_ID;
use prakari::local_time;
use prakari::messaging::{
    ConsentSource, ConsentStatus, MessagingChannel, MessagingPurpose, NewMessagingConsent,
    record_messaging_consent,
};
use prakari::permissions::Permission;
use serde_json::{Value, json};
use tower::ServiceExt;

async fn call_tool_with_session(
    app: &Router,
    token: &str,
    session_id: Option<&str>,
    name: &str,
    arguments: Value,
) -> Value {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri("/mcp")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {token}"));
    if let Some(sid) = session_id {
        builder = builder.header("mcp-session-id", sid);
    }
    let req = builder
        .body(Body::from(
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {
                    "name": name,
                    "arguments": arguments,
                }
            })
            .to_string(),
        ))
        .unwrap();
    let response = app.clone().oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    serde_json::from_slice(&body).unwrap()
}

async fn call_tool(app: &Router, token: &str, name: &str, arguments: Value) -> Value {
    call_tool_with_session(app, token, None, name, arguments).await
}

async fn init_session(app: &Router, token: &str) -> String {
    let req = Request::builder()
        .method(Method::POST)
        .uri("/mcp")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::from(
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": { "protocolVersion": "2025-06-18" }
            })
            .to_string(),
        ))
        .unwrap();
    let response = app.clone().oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    response
        .headers()
        .get("mcp-session-id")
        .expect("Mcp-Session-Id header")
        .to_str()
        .unwrap()
        .to_string()
}

async fn seed_full_mcp_token(
    store: &api::store::Store,
    key: &'static str,
    scopes: Vec<&'static str>,
    sandbox: bool,
) -> (String, String) {
    store
        .call(move |db| {
            let actor = format!("01MCPTOOLUSER{key:0>13}");
            let actor: String = actor.chars().take(26).collect();
            db.conn()
                .execute(
                    "INSERT OR IGNORE INTO user (id, name) VALUES (?1, 'MCP Tool Agent')",
                    [&actor],
                )
                .unwrap();
            let role_id = format!("role-{key}");
            db.conn()
                .execute(
                    "INSERT OR IGNORE INTO role (id, name, assignable_by_manager) \
                     VALUES (?1, ?2, 1)",
                    [&role_id, &role_id],
                )
                .unwrap();
            for perm in Permission::ALL {
                db.conn()
                    .execute(
                        "INSERT OR IGNORE INTO role_permission (role_id, permission) VALUES (?1, ?2)",
                        [&role_id, perm.as_str()],
                    )
                    .unwrap();
            }
            let assign_id = format!("01MCPASGN{key:0>17}");
            let assign_id: String = assign_id.chars().take(26).collect();
            db.conn()
                .execute(
                    "INSERT OR IGNORE INTO user_role (id, user_id, role_id, office_id, effective_from) \
                     VALUES (?1, ?2, ?3, NULL, '2020-01-01')",
                    [&assign_id, &actor, &role_id],
                )
                .unwrap();
            let owner = prakari::users::owner_user_id(db).unwrap().unwrap();
            let created = api_clients::create_api_client(
                db,
                &CommandRequest {
                    user_id: &owner,
                    idempotency_key: key,
                    request_hash: key,
                },
                &NewApiClient {
                    name: key,
                    scopes: &scopes,
                    office_id: None,
                    acting_user_id: Some(&actor),
                    rate_limit_per_minute: Some(200),
                    sandbox,
                },
            )
            .unwrap();
            (actor, created.token.unwrap())
        })
        .await
        .unwrap()
}

#[tokio::test]
async fn concurrent_reserve_appointment_allows_at_most_one_booking_and_refuses_conflict() {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    let (_actor, token) = seed_full_mcp_token(
        &store,
        "concbook",
        vec!["schedule.book", "schedule.view"],
        false,
    )
    .await;

    let (patient_a, patient_b, operatory_id, dentist_id, slot_day) = store
        .call(|db| {
            let mut stmt = db
                .conn()
                .prepare("SELECT id FROM patient WHERE record_state = 'active' ORDER BY id LIMIT 2")
                .unwrap();
            let patients: Vec<String> = stmt
                .query_map([], |r| r.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect();
            let operatory_id: String = db
                .conn()
                .query_row(
                    "SELECT id FROM operatory WHERE office_id = ?1 AND kind = 'chair' ORDER BY id LIMIT 1",
                    [DEMO_OFFICE_ID],
                    |r| r.get(0),
                )
                .unwrap();
            let dentist_id: String = db
                .conn()
                .query_row(
                    "SELECT id FROM provider WHERE provider_role = 'dentist' ORDER BY id LIMIT 1",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            let day = local_time::local_today(db, DEMO_OFFICE_ID)
                .unwrap()
                .checked_add_days(Days::new(14))
                .unwrap();
            (
                patients[0].clone(),
                patients[1].clone(),
                operatory_id,
                dentist_id,
                day.to_string(),
            )
        })
        .await
        .unwrap();

    let starts = format!("{slot_day}T10:00:00");
    let ends = format!("{slot_day}T10:30:00");

    let req_a = call_tool(
        &app,
        &token,
        "reserve_appointment",
        json!({
            "idempotency_key": "race-key-a",
            "patient_id": patient_a,
            "office_id": DEMO_OFFICE_ID,
            "starts_local": starts,
            "ends_local": ends,
            "operatory_id": operatory_id,
            "dentist_id": dentist_id,
        }),
    );
    let req_b = call_tool(
        &app,
        &token,
        "reserve_appointment",
        json!({
            "idempotency_key": "race-key-b",
            "patient_id": patient_b,
            "office_id": DEMO_OFFICE_ID,
            "starts_local": starts,
            "ends_local": ends,
            "operatory_id": operatory_id,
            "dentist_id": dentist_id,
        }),
    );
    let (res_a, res_b) = tokio::join!(req_a, req_b);
    let ok_count = [res_a.get("result").is_some(), res_b.get("result").is_some()]
        .into_iter()
        .filter(|b| *b)
        .count();
    let conflict_count = [res_a.get("error"), res_b.get("error")]
        .into_iter()
        .flatten()
        .filter(|err| err["data"]["code"] == json!("slot_conflict"))
        .count();
    assert_eq!(ok_count, 1, "res_a={res_a} res_b={res_b}");
    assert_eq!(conflict_count, 1, "res_a={res_a} res_b={res_b}");
}

#[tokio::test]
async fn mcp_read_and_write_tools_enforce_idempotency_sandbox_consent_masking_and_audit() {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);

    let all_scopes: Vec<&'static str> = Permission::ALL.iter().map(|p| p.as_str()).collect();
    let (actor, full_token) = seed_full_mcp_token(&store, "fullmcp", all_scopes, false).await;
    let (_no_exp_actor, no_export_token) = seed_full_mcp_token(
        &store,
        "noexport",
        vec!["patient.view", "chart.view", "schedule.view"],
        false,
    )
    .await;
    let (_sb_actor, sandbox_token) = seed_full_mcp_token(
        &store,
        "sbmcp",
        vec!["schedule.view", "patient.edit", "money.adjust"],
        true,
    )
    .await;

    let (patient_id, person_id, chart_id, claim_id, appt_type_id, today) = store
        .call(|db| {
            let (patient_id, person_id, chart_id): (String, String, String) = db
                .conn()
                .query_row(
                    "SELECT p.id, p.person_id, c.id \
                     FROM patient p \
                     JOIN chart c ON c.patient_id = p.id \
                     JOIN coverage cov ON cov.chart_id = c.id AND cov.member_id IS NOT NULL \
                     ORDER BY p.id LIMIT 1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .unwrap();
            let claim_id: String = db
                .conn()
                .query_row("SELECT id FROM claim ORDER BY id LIMIT 1", [], |r| r.get(0))
                .unwrap();
            let appt_type_id: String = db
                .conn()
                .query_row(
                    "SELECT id FROM appointment_type ORDER BY id LIMIT 1",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            let today = local_time::local_today(db, DEMO_OFFICE_ID).unwrap();
            (
                patient_id,
                person_id,
                chart_id,
                claim_id,
                appt_type_id,
                today,
            )
        })
        .await
        .unwrap();

    let recall = call_tool(
        &app,
        &full_token,
        "find_recall_candidates",
        json!({ "limit": 5 }),
    )
    .await;
    assert!(recall["result"]["structuredContent"]["candidates"].is_array());

    let unscheduled = call_tool(
        &app,
        &full_token,
        "find_unscheduled_treatment",
        json!({ "office_id": DEMO_OFFICE_ID, "limit": 5 }),
    )
    .await;
    assert!(unscheduled["result"]["structuredContent"]["rows"].is_array());

    let summary_masked = call_tool(
        &app,
        &no_export_token,
        "get_patient_summary",
        json!({ "patient_id": patient_id }),
    )
    .await;
    assert_eq!(
        summary_masked["result"]["structuredContent"]["identifiers_masked"],
        json!(true)
    );
    let masked_member =
        summary_masked["result"]["structuredContent"]["chart"]["coverages"][0]["member_id"]
            .as_str()
            .unwrap();
    assert!(masked_member.starts_with("****"));

    // Stateless call defaults to HIPAA-sanitized even with phi.export
    let summary_full_sanitized = call_tool(
        &app,
        &full_token,
        "get_patient_summary",
        json!({ "patient_id": patient_id }),
    )
    .await;
    assert_eq!(
        summary_full_sanitized["result"]["structuredContent"]["phi_disclosure_mode"],
        json!("sanitized")
    );
    assert_eq!(
        summary_full_sanitized["result"]["structuredContent"]["identifiers_masked"],
        json!(true)
    );

    // Elevating the session to full reveals unmasked identifiers for phi.export holders
    let session_id = init_session(&app, &full_token).await;
    let elevated = call_tool_with_session(
        &app,
        &full_token,
        Some(&session_id),
        "set_session_phi_mode",
        json!({
            "mode": "full",
            "confirmed_by_doctor": true,
            "reason": "Doctor chart review"
        }),
    )
    .await;
    assert!(
        elevated.get("error").is_none(),
        "elevate failed: {elevated}"
    );

    let summary_full = call_tool_with_session(
        &app,
        &full_token,
        Some(&session_id),
        "get_patient_summary",
        json!({ "patient_id": patient_id }),
    )
    .await;
    assert_eq!(
        summary_full["result"]["structuredContent"]["phi_disclosure_mode"],
        json!("full")
    );
    assert_eq!(
        summary_full["result"]["structuredContent"]["identifiers_masked"],
        json!(false)
    );

    let est = call_tool(
        &app,
        &full_token,
        "calculate_treatment_estimate",
        json!({ "chart_id": chart_id }),
    )
    .await;
    assert!(est["result"]["structuredContent"]["lines"].is_array());

    let openings = call_tool(
        &app,
        &full_token,
        "find_openings",
        json!({
            "office_id": DEMO_OFFICE_ID,
            "appointment_type_id": appt_type_id,
            "patient_id": patient_id,
            "minutes": 30,
            "from": today.to_string(),
            "through": today.checked_add_days(Days::new(7)).unwrap().to_string(),
            "limit": 5,
        }),
    )
    .await;
    assert!(openings["result"]["structuredContent"]["slots"].is_array());

    let claim_ctx = call_tool(
        &app,
        &full_token,
        "get_claim_followup_context",
        json!({ "patient_id": patient_id }),
    )
    .await;
    assert!(claim_ctx["result"]["structuredContent"]["claims"].is_array());

    let prep_claim = call_tool(
        &app,
        &full_token,
        "prepare_claim_submission",
        json!({
            "idempotency_key": "prep-claim-1",
            "claim_id": claim_id,
        }),
    )
    .await;
    assert!(prep_claim["result"]["structuredContent"]["ready_to_submit"].is_boolean());

    let task_args = json!({
        "idempotency_key": "mcp-task-idem-1",
        "office_id": DEMO_OFFICE_ID,
        "patient_id": patient_id,
        "entity_kind": "patient",
        "entity_id": patient_id,
        "title": "Follow up on MCP workflow",
        "priority": "important",
    });
    let task_1 = call_tool(&app, &full_token, "create_staff_task", task_args.clone()).await;
    let task_id_1 = task_1["result"]["structuredContent"]["task_id"]
        .as_str()
        .unwrap()
        .to_string();
    let task_2 = call_tool(&app, &full_token, "create_staff_task", task_args).await;
    assert_eq!(
        task_2["result"]["structuredContent"]["task_id"],
        json!(task_id_1)
    );
    let task_conflict = call_tool(
        &app,
        &full_token,
        "create_staff_task",
        json!({
            "idempotency_key": "mcp-task-idem-1",
            "office_id": DEMO_OFFICE_ID,
            "title": "Different title same key",
        }),
    )
    .await;
    assert_eq!(task_conflict["error"]["code"], json!(-32009));
    assert_eq!(
        task_conflict["error"]["data"]["code"],
        json!("idempotency_key_reused")
    );

    let sandbox_write = call_tool(
        &app,
        &sandbox_token,
        "create_staff_task",
        json!({
            "idempotency_key": "sandbox-task-1",
            "office_id": DEMO_OFFICE_ID,
            "title": "Blocked in sandbox",
        }),
    )
    .await;
    assert_eq!(sandbox_write["error"]["code"], json!(-32003));
    assert_eq!(
        sandbox_write["error"]["data"]["code"],
        json!("sandbox_write_blocked")
    );

    let recall_contact = call_tool(
        &app,
        &full_token,
        "record_recall_contact",
        json!({
            "idempotency_key": "mcp-contact-1",
            "patient_id": patient_id,
            "purpose": "recall",
            "outcome": "left_message",
        }),
    )
    .await;
    assert!(recall_contact["result"]["structuredContent"]["contact_id"].is_string());

    let msg_blocked = call_tool(
        &app,
        &full_token,
        "queue_patient_message",
        json!({
            "idempotency_key": "mcp-msg-blocked",
            "person_id": person_id,
            "channel": "sms",
            "purpose": "marketing",
            "payload": "Promo text",
        }),
    )
    .await;
    assert_eq!(
        msg_blocked["error"]["data"]["code"],
        json!("messaging_refused")
    );

    let person_for_consent = person_id.clone();
    let actor_for_consent = actor.clone();
    store
        .call(move |db| {
            record_messaging_consent(
                db,
                &CommandRequest {
                    user_id: &actor_for_consent,
                    idempotency_key: "mcp-consent-1",
                    request_hash: "mcp-consent-1",
                },
                &NewMessagingConsent {
                    person_id: &person_for_consent,
                    channel: MessagingChannel::Sms,
                    purpose: MessagingPurpose::Recall,
                    status: ConsentStatus::Granted,
                    source: ConsentSource::VerbalFrontDesk,
                },
            )
            .unwrap();
        })
        .await
        .unwrap();

    let msg_ok = call_tool(
        &app,
        &full_token,
        "queue_patient_message",
        json!({
            "idempotency_key": "mcp-msg-ok",
            "person_id": person_id,
            "channel": "sms",
            "purpose": "recall",
            "payload": "Time for your recall visit.",
        }),
    )
    .await;
    assert!(msg_ok["result"]["structuredContent"]["outbox_message_id"].is_string());

    let tax_adj = call_tool(
        &app,
        &full_token,
        "create_sales_tax_adjustment",
        json!({
            "idempotency_key": "mcp-tax-1",
            "patient_id": patient_id,
            "office_id": DEMO_OFFICE_ID,
            "amount_cents": 450,
            "reason": "State sales tax on whitening kit",
        }),
    )
    .await;
    assert_eq!(
        tax_adj["result"]["structuredContent"]["amount_cents"],
        json!(450)
    );

    let disc_adj = call_tool(
        &app,
        &full_token,
        "create_discount_plan_adjustment",
        json!({
            "idempotency_key": "mcp-disc-1",
            "patient_id": patient_id,
            "office_id": DEMO_OFFICE_ID,
            "amount_cents": 1500,
            "reason": "In-house membership plan 15% discount",
        }),
    )
    .await;
    assert_eq!(
        disc_adj["result"]["structuredContent"]["amount_cents"],
        json!(-1500)
    );

    let audit_rows: i64 = store
        .call(move |db| {
            db.conn()
                .query_row(
                    "SELECT COUNT(*) FROM audit_event WHERE user_id = ?1 AND outcome = 'success'",
                    [&actor],
                    |r| r.get(0),
                )
                .unwrap()
        })
        .await
        .unwrap();
    assert!(audit_rows >= 8);
}
