use api::app::{AppState, Mode, router};
use api::startup;
use axum::Router;
use axum::http::{Method, StatusCode};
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

use crate::common::{request_with_headers, send};

async fn call_tool_with_session(
    app: &Router,
    token: &str,
    session_id: Option<&str>,
    name: &str,
    arguments: Value,
) -> Value {
    let auth = format!("Bearer {token}");
    let mut headers = vec![("authorization", auth.as_str())];
    if let Some(sid) = session_id {
        headers.push(("mcp-session-id", sid));
    }
    let req = request_with_headers(
        Method::POST,
        "/mcp",
        &headers,
        Some(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": name,
                "arguments": arguments,
            }
        })),
    );
    let reply = send(app, req).await;
    assert_eq!(reply.status, StatusCode::OK);
    reply.json()
}

async fn call_tool(app: &Router, token: &str, name: &str, arguments: Value) -> Value {
    call_tool_with_session(app, token, None, name, arguments).await
}

async fn init_session(app: &Router, token: &str) -> String {
    let auth = format!("Bearer {token}");
    let req = request_with_headers(
        Method::POST,
        "/mcp",
        &[("authorization", &auth)],
        Some(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2025-06-18" }
        })),
    );
    let reply = send(app, req).await;
    assert_eq!(reply.status, StatusCode::OK);
    reply
        .header("mcp-session-id")
        .expect("Mcp-Session-Id header")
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

#[tokio::test]
async fn mcp_sanitized_tools_preserve_allowlisted_fields_and_block_unlisted_phi() {
    use api::mcp::session::{PhiDisclosureMode, sanitize_phi_value};

    // 1. Fail-closed direct proof: newly added / unknown PHI fields are omitted in sanitized modes.
    let mut raw_payload = json!({
        "patient_id": "01PATIENT00000000000000099",
        "display_name": "Marisol Vega",
        "birth_date": "1986-09-14",
        "chart_number": "C-104299",
        "member_id": "GRP-88776655",
        "balance_cents": 24500,
        "guardian_full_name": "Mateo Vega",
        "chart_narrative": "Patient mentioned anxiety about crown prep",
        "emergency_contact_phone": "312-555-0199",
        "ssn_last4": "9876",
        "notes": "Free-text patient note",
        "body": "Raw clinical note text"
    });
    sanitize_phi_value(&mut raw_payload, PhiDisclosureMode::Sanitized);
    for unlisted in [
        "guardian_full_name",
        "chart_narrative",
        "emergency_contact_phone",
        "ssn_last4",
        "notes",
        "body",
    ] {
        assert!(
            raw_payload.get(unlisted).is_none(),
            "unlisted field '{unlisted}' leaked through sanitize_phi_value: {raw_payload}"
        );
    }
    assert_eq!(
        raw_payload["patient_id"],
        json!("01PATIENT00000000000000099")
    );
    assert_eq!(raw_payload["display_name"], json!("M. V."));
    assert_eq!(raw_payload["birth_date"], json!("1986"));
    assert_eq!(raw_payload["chart_number"], json!("****4299"));
    assert_eq!(raw_payload["member_id"], json!("****6655"));
    assert_eq!(raw_payload["balance_cents"], json!(24500));

    // 2. End-to-end verification across sanitized MCP tools against the demo database.
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);
    let all_scopes: Vec<&'static str> = Permission::ALL.iter().map(|p| p.as_str()).collect();
    let (_actor, token) = seed_full_mcp_token(&store, "allowlist", all_scopes, false).await;

    let (marisol_patient_id, marisol_chart_id) = store
        .call(|db| {
            db.conn()
                .query_row(
                    "SELECT p.id, c.id \
                     FROM patient p \
                     JOIN person pe ON pe.id = p.person_id \
                     JOIN chart c ON c.patient_id = p.id \
                     WHERE pe.first_name = 'Marisol' AND pe.last_name = 'Vega' \
                     LIMIT 1",
                    [],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
                )
                .unwrap()
        })
        .await
        .unwrap();

    // Seed one patient-linked task with notes and one practice-level (non-patient) task with notes.
    let patient_task = call_tool(
        &app,
        &token,
        "create_staff_task",
        json!({
            "idempotency_key": "allowlist-patient-task",
            "office_id": DEMO_OFFICE_ID,
            "patient_id": marisol_patient_id,
            "entity_kind": "patient",
            "entity_id": marisol_patient_id,
            "title": "Confirm crown pre-auth",
            "notes": "Patient asked to call after 4pm at personal cell",
            "priority": "important",
        }),
    )
    .await;
    assert!(patient_task.get("error").is_none(), "{patient_task}");
    let patient_task_id = patient_task["result"]["structuredContent"]["task_id"]
        .as_str()
        .unwrap()
        .to_string();

    let practice_task = call_tool(
        &app,
        &token,
        "create_staff_task",
        json!({
            "idempotency_key": "allowlist-practice-task",
            "office_id": DEMO_OFFICE_ID,
            "title": "Order nitrile gloves",
            "notes": "Medium and large boxes from supplier",
            "priority": "fyi",
        }),
    )
    .await;
    assert!(practice_task.get("error").is_none(), "{practice_task}");
    let practice_task_id = practice_task["result"]["structuredContent"]["task_id"]
        .as_str()
        .unwrap()
        .to_string();

    let session_id = init_session(&app, &token).await;

    // 2a. get_patient_summary (Sanitized): all non-PHI sections preserved, PHI masked.
    let summary = call_tool_with_session(
        &app,
        &token,
        Some(&session_id),
        "get_patient_summary",
        json!({ "patient_id": marisol_patient_id }),
    )
    .await;
    assert!(summary.get("error").is_none(), "{summary}");
    let s = &summary["result"]["structuredContent"];
    assert_eq!(s["phi_disclosure_mode"], json!("sanitized"));
    assert_eq!(s["phi_sanitized"], json!(true));
    assert_eq!(s["patient_id"], json!(marisol_patient_id));
    assert_eq!(s["chart_id"], json!(marisol_chart_id));
    assert_eq!(s["home_office_id"], json!(DEMO_OFFICE_ID));
    assert_eq!(s["display_name"], json!("M. V."));
    assert_eq!(s["identifiers_masked"], json!(true));
    assert!(s["money"]["balance_cents"].is_i64());
    assert!(s["schedule"]["visit_withheld"].is_boolean());
    assert!(
        s["chart"]["coverages"]
            .as_array()
            .is_some_and(|c| !c.is_empty())
    );
    assert!(
        s["chart"]["coverages"][0]["carrier_name"].is_string()
            && s["chart"]["coverages"][0]["plan_name"].is_string()
    );
    assert!(
        s["chart"]["plan"]["items"]
            .as_array()
            .is_some_and(|i| !i.is_empty())
    );
    assert!(
        s["chart"]["plan"]["phases"]
            .as_array()
            .is_some_and(|p| !p.is_empty())
    );
    assert!(s["chart"]["identity"]["sex"].is_string() || s["chart"]["identity"]["sex"].is_null());
    assert!(s["chart"]["identity"]["interpreter_needed"].is_boolean());
    assert!(
        !s.to_string().contains("Marisol") && !s.to_string().contains("Vega"),
        "sanitized get_patient_summary leaked patient name: {s}"
    );

    // 2b. get_patient_clinical_record (Sanitized): sections preserved, notes withheld.
    let clinical = call_tool_with_session(
        &app,
        &token,
        Some(&session_id),
        "get_patient_clinical_record",
        json!({ "patient_id": marisol_patient_id }),
    )
    .await;
    assert!(clinical.get("error").is_none(), "{clinical}");
    let c = &clinical["result"]["structuredContent"];
    assert_eq!(c["phi_disclosure_mode"], json!("sanitized"));
    assert_eq!(c["patient_id"], json!(marisol_patient_id));
    assert_eq!(c["chart_id"], json!(marisol_chart_id));
    assert!(c["sections"]["medical_history"]["allergy_status"]["status"].is_string());
    assert!(c["sections"]["procedures"]["total_count"].is_u64());
    assert!(
        c["sections"]["procedures"]["entries"]
            .as_array()
            .is_some_and(|e| !e.is_empty())
    );
    assert!(c["sections"]["perio"].is_array());
    assert!(c["sections"]["prescriptions"].is_array());
    assert!(c["sections"]["referrals"].is_array());
    assert_eq!(
        c["sections"]["notes"]["notes_withheld_by_phi_mode"],
        json!(true)
    );
    assert!(c["sections"]["notes"]["message"].is_string());
    assert!(c["sections"]["notes"].get("items").is_none());

    // 2c. get_claim_followup_context, calculate_treatment_estimate, get_morning_huddle,
    //     get_day_schedule, get_patient_ledger, list_daily_exceptions, list_staff_tasks,
    //     list_schedule_queues (all in Sanitized mode).
    let claims = call_tool_with_session(
        &app,
        &token,
        Some(&session_id),
        "get_claim_followup_context",
        json!({ "patient_id": marisol_patient_id }),
    )
    .await;
    assert!(claims.get("error").is_none(), "{claims}");
    let cl = &claims["result"]["structuredContent"];
    assert_eq!(cl["patient_id"], json!(marisol_patient_id));
    assert!(cl["claims"].as_array().is_some_and(|a| !a.is_empty()));
    assert!(cl["claims"][0]["claim_id"].is_string());
    assert!(cl["claims"][0]["status"].is_string());
    assert!(cl["claims"][0]["fee_cents"].is_i64());

    let est = call_tool_with_session(
        &app,
        &token,
        Some(&session_id),
        "calculate_treatment_estimate",
        json!({ "chart_id": marisol_chart_id }),
    )
    .await;
    assert!(est.get("error").is_none(), "{est}");
    let e = &est["result"]["structuredContent"];
    assert_eq!(e["chart_id"], json!(marisol_chart_id));
    assert!(e["totals"]["fee_cents"].is_i64());
    assert!(e["lines"].as_array().is_some_and(|l| !l.is_empty()));
    assert!(e["lines"][0]["code"].is_string());
    assert!(e["lines"][0]["fee_cents"].is_i64());

    let huddle = call_tool_with_session(
        &app,
        &token,
        Some(&session_id),
        "get_morning_huddle",
        json!({ "office_id": DEMO_OFFICE_ID }),
    )
    .await;
    assert!(huddle.get("error").is_none(), "{huddle}");
    let h = &huddle["result"]["structuredContent"];
    assert_eq!(h["office_id"], json!(DEMO_OFFICE_ID));
    assert!(h["office_name"].is_string());
    assert!(h["scheduled_count"].is_i64());
    assert!(h["utilization_pct_bp"].is_i64());
    assert!(h["yesterday"]["date"].is_string());
    assert!(h["provider_summaries"].is_array());
    assert!(h["highlights"].is_array());
    assert!(
        !h.to_string().contains("Marisol") && !h.to_string().contains("Vega"),
        "sanitized get_morning_huddle leaked patient name: {h}"
    );

    let day_sched = call_tool_with_session(
        &app,
        &token,
        Some(&session_id),
        "get_day_schedule",
        json!({ "office_id": DEMO_OFFICE_ID }),
    )
    .await;
    assert!(day_sched.get("error").is_none(), "{day_sched}");
    let ds = &day_sched["result"]["structuredContent"];
    assert_eq!(ds["office_id"], json!(DEMO_OFFICE_ID));
    assert!(ds["operatories"].as_array().is_some_and(|o| !o.is_empty()));
    assert!(ds["operatories"][0]["name"].is_string());
    assert!(ds["utilization"]["utilization_pct_bp"].is_i64());
    assert!(
        !ds.to_string().contains("Marisol") && !ds.to_string().contains("Vega"),
        "sanitized get_day_schedule leaked patient name: {ds}"
    );

    let ledger = call_tool_with_session(
        &app,
        &token,
        Some(&session_id),
        "get_patient_ledger",
        json!({ "patient_id": marisol_patient_id }),
    )
    .await;
    assert!(ledger.get("error").is_none(), "{ledger}");
    let l = &ledger["result"]["structuredContent"];
    assert_eq!(l["display_name"], json!("M. V."));
    assert!(
        l["responsible_person_id"]
            .as_str()
            .is_some_and(|id| id.starts_with("****"))
    );
    assert!(l["summary"]["balance_cents"].is_i64());
    assert!(l["recent_rows"].is_array());

    let tasks_resp = call_tool_with_session(
        &app,
        &token,
        Some(&session_id),
        "list_staff_tasks",
        json!({ "office_id": DEMO_OFFICE_ID }),
    )
    .await;
    assert!(tasks_resp.get("error").is_none(), "{tasks_resp}");
    let tasks_arr = tasks_resp["result"]["structuredContent"]["tasks"]
        .as_array()
        .unwrap();
    let p_task = tasks_arr
        .iter()
        .find(|t| t["task_id"] == json!(patient_task_id))
        .expect("patient task present");
    assert_eq!(p_task["patient_name"], json!("M. V."));
    assert_eq!(p_task["notes"], Value::Null);
    let np_task = tasks_arr
        .iter()
        .find(|t| t["task_id"] == json!(practice_task_id))
        .expect("practice task present");
    assert_eq!(
        np_task["notes"],
        json!("Medium and large boxes from supplier")
    );

    for queue in [
        "waitlist",
        "cancelled_visits",
        "short_notice",
        "lab_deliveries",
    ] {
        let q_resp = call_tool_with_session(
            &app,
            &token,
            Some(&session_id),
            "list_schedule_queues",
            json!({ "queue": queue, "office_id": DEMO_OFFICE_ID }),
        )
        .await;
        assert!(q_resp.get("error").is_none(), "{queue}: {q_resp}");
        assert_eq!(q_resp["result"]["structuredContent"]["queue"], json!(queue));
        assert!(q_resp["result"]["structuredContent"]["items"].is_array());
    }

    // 3. Elevate to Full mode and verify clinical notes body and full names are revealed.
    let elevated = call_tool_with_session(
        &app,
        &token,
        Some(&session_id),
        "set_session_phi_mode",
        json!({
            "mode": "full",
            "confirmed_by_doctor": true,
            "reason": "Doctor clinical record review"
        }),
    )
    .await;
    assert!(elevated.get("error").is_none(), "{elevated}");

    let clinical_full = call_tool_with_session(
        &app,
        &token,
        Some(&session_id),
        "get_patient_clinical_record",
        json!({ "patient_id": marisol_patient_id, "sections": ["notes"] }),
    )
    .await;
    assert!(clinical_full.get("error").is_none(), "{clinical_full}");
    let cf = &clinical_full["result"]["structuredContent"];
    assert_eq!(cf["phi_disclosure_mode"], json!("full"));
    assert_eq!(
        cf["sections"]["notes"]["notes_withheld_by_phi_mode"],
        json!(false)
    );
    assert!(cf["sections"]["notes"]["items"].is_array());
}
