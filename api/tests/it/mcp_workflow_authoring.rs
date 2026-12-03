use api::app::{AppState, Mode, router};
use api::startup;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use prakari::api_clients::{self, NewApiClient};
use prakari::commands::CommandRequest;
use prakari::demo::DEMO_OFFICE_ID;
use prakari::history::{self, EntryDetails, HistoryAction};
use prakari::permissions::Permission;
use prakari::schedule;
use prakari::workflows;
use serde_json::{Value, json};
use tower::ServiceExt;

async fn mcp_call(app: &Router, token: &str, method: &str, params: Value) -> Value {
    let req = Request::builder()
        .method(Method::POST)
        .uri("/mcp")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::from(
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": method,
                "params": params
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
    mcp_call(
        app,
        token,
        "tools/call",
        json!({ "name": name, "arguments": arguments }),
    )
    .await
}

fn tool_json(envelope: &Value) -> Value {
    assert!(
        envelope.get("error").is_none(),
        "unexpected error: {envelope}"
    );
    let text = envelope["result"]["content"][0]["text"]
        .as_str()
        .expect("tool content text");
    serde_json::from_str(text).expect("tool JSON content")
}

async fn seed_mcp_client(
    store: &api::store::Store,
    key: &'static str,
    scopes: Vec<&'static str>,
    grant_perms: Vec<Permission>,
    sandbox: bool,
) -> (String, String, String) {
    store
        .call(move |db| {
            let actor = format!("01MCPWFUSR{key:0>16}");
            let actor: String = actor.chars().take(26).collect();
            db.conn()
                .execute(
                    "INSERT OR IGNORE INTO user (id, name) VALUES (?1, 'MCP Workflow Agent')",
                    [&actor],
                )
                .unwrap();
            let role_id = format!("role-wf-{key}");
            db.conn()
                .execute(
                    "INSERT OR IGNORE INTO role (id, name, assignable_by_manager) VALUES (?1, ?2, 1)",
                    [&role_id, &role_id],
                )
                .unwrap();
            for perm in grant_perms {
                db.conn()
                    .execute(
                        "INSERT OR IGNORE INTO role_permission (role_id, permission) VALUES (?1, ?2)",
                        [&role_id, perm.as_str()],
                    )
                    .unwrap();
            }
            let assign_id = format!("01MCPWFASG{key:0>16}");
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
            (created.id, created.token.unwrap(), actor)
        })
        .await
        .unwrap()
}

#[tokio::test]
async fn mcp_agent_drafts_validates_previews_proposes_and_requires_human_approval_before_firing() {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);

    let (client_id, token, actor_id) = seed_mcp_client(
        &store,
        "wf-author-live",
        vec![Permission::SetupOffice.as_str()],
        vec![Permission::SetupOffice],
        false,
    )
    .await;

    let tools_list = mcp_call(&app, &token, "tools/list", json!({})).await;
    let tool_names: Vec<&str> = tools_list["result"]["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    for required in [
        "list_workflow_recipes",
        "validate_workflow_rule_draft",
        "preview_workflow_rule_draft",
        "propose_workflow_rule_version",
        "inspect_workflow_runs",
    ] {
        assert!(tool_names.contains(&required), "missing tool {required}");
    }
    assert!(
        !tool_names
            .iter()
            .any(|n| n.contains("activate") || n.contains("approve")),
        "MCP must never expose direct activation or approval tools"
    );

    let recipes = tool_json(&call_tool(&app, &token, "list_workflow_recipes", json!({})).await);
    assert_eq!(recipes["governance"]["direct_activation_over_mcp"], false);
    assert!(recipes["recipes"].as_array().unwrap().len() >= 5);

    let invalid_check = tool_json(
        &call_tool(
            &app,
            &token,
            "validate_workflow_rule_draft",
            json!({
                "slug": "  ",
                "name": "Bad Rule",
                "spec": {
                    "trigger": { "kind": "domain_event", "event_types": ["appointment.arrived"] },
                    "criteria": {
                        "all": [{ "field": "not_whitelisted_field", "op": "eq", "value": true }]
                    },
                    "actions": [
                        {
                            "kind": "in_app_alert",
                            "severity": "urgent",
                            "title": "Test",
                            "body": "Body"
                        }
                    ]
                }
            }),
        )
        .await,
    );
    assert_eq!(invalid_check["valid"], false);
    assert!(invalid_check["diagnostics"].as_array().unwrap().len() >= 2);

    let premed_spec = json!({
        "trigger": { "kind": "domain_event", "event_types": ["appointment.arrived"] },
        "criteria": {
            "all": [{ "field": "has_premed_flag", "op": "eq", "value": true }]
        },
        "actions": [
            {
                "kind": "in_app_alert",
                "severity": "urgent",
                "title": "MCP Premed Alert",
                "body": "Confirm premedication before seating."
            }
        ]
    });

    let valid_check = tool_json(
        &call_tool(
            &app,
            &token,
            "validate_workflow_rule_draft",
            json!({
                "slug": "mcp-premed-alert",
                "name": "MCP Premedication Alert",
                "office_id": DEMO_OFFICE_ID,
                "spec": premed_spec
            }),
        )
        .await,
    );
    assert_eq!(valid_check["valid"], true);
    assert_eq!(valid_check["requires_human_approval"], true);

    let counts_before: (i64, i64, i64) = store
        .call(|db| {
            let rules: i64 = db
                .conn()
                .query_row("SELECT COUNT(*) FROM workflow_rule", [], |r| r.get(0))
                .unwrap();
            let runs: i64 = db
                .conn()
                .query_row("SELECT COUNT(*) FROM workflow_run", [], |r| r.get(0))
                .unwrap();
            let alerts: i64 = db
                .conn()
                .query_row("SELECT COUNT(*) FROM workflow_in_app_alert", [], |r| {
                    r.get(0)
                })
                .unwrap();
            (rules, runs, alerts)
        })
        .await
        .unwrap();

    let preview = tool_json(
        &call_tool(
            &app,
            &token,
            "preview_workflow_rule_draft",
            json!({
                "office_id": DEMO_OFFICE_ID,
                "spec": premed_spec,
                "sample_limit": 5
            }),
        )
        .await,
    );
    assert!(preview["summary"].as_str().unwrap().contains("zero writes"));

    let counts_after_preview: (i64, i64, i64) = store
        .call(|db| {
            let rules: i64 = db
                .conn()
                .query_row("SELECT COUNT(*) FROM workflow_rule", [], |r| r.get(0))
                .unwrap();
            let runs: i64 = db
                .conn()
                .query_row("SELECT COUNT(*) FROM workflow_run", [], |r| r.get(0))
                .unwrap();
            let alerts: i64 = db
                .conn()
                .query_row("SELECT COUNT(*) FROM workflow_in_app_alert", [], |r| {
                    r.get(0)
                })
                .unwrap();
            (rules, runs, alerts)
        })
        .await
        .unwrap();
    assert_eq!(counts_before, counts_after_preview);

    let direct_activate = call_tool(
        &app,
        &token,
        "propose_workflow_rule_version",
        json!({
            "idempotency_key": "mcp-no-direct-activate",
            "slug": "mcp-premed-alert",
            "name": "MCP Premedication Alert",
            "office_id": DEMO_OFFICE_ID,
            "spec": premed_spec,
            "activate": true
        }),
    )
    .await;
    assert_eq!(
        direct_activate["error"]["data"]["code"],
        "mcp_direct_activation_forbidden"
    );

    let proposed_payload = json!({
        "idempotency_key": "mcp-propose-premed-1",
        "slug": "mcp-premed-alert",
        "name": "MCP Premedication Alert",
        "description": "Drafted by agent",
        "office_id": DEMO_OFFICE_ID,
        "spec": premed_spec,
        "stage_for_approval": true
    });
    let proposed = tool_json(
        &call_tool(
            &app,
            &token,
            "propose_workflow_rule_version",
            proposed_payload.clone(),
        )
        .await,
    );
    let rule_id = proposed["rule"]["id"].as_str().unwrap().to_string();
    assert_eq!(proposed["rule"]["status"], "pending_approval");
    assert_eq!(proposed["requires_human_approval"], true);
    assert!(
        proposed["rule"]["description"]
            .as_str()
            .unwrap()
            .contains("MCP dry-run preview:")
    );

    let replayed = tool_json(
        &call_tool(
            &app,
            &token,
            "propose_workflow_rule_version",
            proposed_payload,
        )
        .await,
    );
    assert_eq!(replayed["rule"]["id"], rule_id);
    assert_eq!(replayed["rule"]["status"], "pending_approval");

    let conflict = call_tool(
        &app,
        &token,
        "propose_workflow_rule_version",
        json!({
            "idempotency_key": "mcp-propose-premed-1",
            "slug": "mcp-premed-alert-changed",
            "name": "Different Name",
            "office_id": DEMO_OFFICE_ID,
            "spec": premed_spec
        }),
    )
    .await;
    assert_eq!(conflict["error"]["data"]["code"], "idempotency_key_reused");

    let (appt1_id, appt2_id): (String, String) = store
        .call(move |db| {
            let today = prakari::local_time::local_today(db, DEMO_OFFICE_ID)
                .unwrap()
                .format("%Y-%m-%d")
                .to_string();
            let like_today = format!("{today}%");
            let mut stmt = db
                .conn()
                .prepare(
                    "SELECT a.id, a.chart_id FROM appointment a \
                     WHERE a.status = 'scheduled' AND a.office_id = ?1 \
                     AND a.starts_local LIKE ?2 \
                     AND NOT EXISTS (SELECT 1 FROM appointment_event e WHERE e.appointment_id = a.id AND e.type IN ('arrived', 'seated', 'checked out')) \
                     ORDER BY a.id LIMIT 2",
                )
                .unwrap();
            let rows: Vec<(String, String)> = stmt
                .query_map([DEMO_OFFICE_ID, like_today.as_str()], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .unwrap()
                .map(|r| r.unwrap())
                .collect();
            assert_eq!(rows.len(), 2, "expected two unarrived visits in demo DB");
            let clinician: String = db
                .conn()
                .query_row(
                    "SELECT user_id FROM user_role ur JOIN role r ON r.id = ur.role_id \
                     WHERE r.name LIKE '%Clinician%' OR r.id = 'role_clinician' LIMIT 1",
                    [],
                    |r| r.get(0),
                )
                .unwrap_or_else(|_| "01JD0000000000000000000012".to_string());
            for (idx, (_, chart_id)) in rows.iter().enumerate() {
                let key = format!("premed-flag-{idx}");
                let _ = history::record_risk_flag(
                    db,
                    &CommandRequest {
                        user_id: &clinician,
                        idempotency_key: &key,
                        request_hash: &key,
                    },
                    &HistoryAction::Record {
                        chart_id,
                        details: EntryDetails {
                            name: "premedication",
                            detail: Some("Prophylactic regimen"),
                            source: None,
                        },
                    },
                );
            }
            let front_desk = "01JD0000000000000000000010";
            schedule::mark_arrived(
                db,
                &CommandRequest {
                    user_id: front_desk,
                    idempotency_key: "arrive-before-approval",
                    request_hash: "arrive-before-approval",
                },
                &rows[0].0,
            )
            .unwrap();
            (rows[0].0.clone(), rows[1].0.clone())
        })
        .await
        .unwrap();
    let _ = appt1_id;

    let runs_before_approval = tool_json(
        &call_tool(
            &app,
            &token,
            "inspect_workflow_runs",
            json!({ "rule_id": rule_id }),
        )
        .await,
    );
    assert_eq!(
        runs_before_approval["count"], 0,
        "pending_approval rule must not fire before human activation"
    );

    let rule_id_for_approve = rule_id.clone();
    store
        .call(move |db| {
            let owner = prakari::users::owner_user_id(db).unwrap().unwrap();
            let activated = workflows::approve_and_activate_rule_version(
                db,
                &CommandRequest {
                    user_id: &owner,
                    idempotency_key: "human-owner-approve-mcp-rule",
                    request_hash: "human-owner-approve-mcp-rule",
                },
                &rule_id_for_approve,
                None,
            )
            .unwrap();
            assert_eq!(activated.active_version_number, Some(1));
            assert!(activated.allowed_actions.contains(&"pause"));
            let front_desk = "01JD0000000000000000000010";
            schedule::mark_arrived(
                db,
                &CommandRequest {
                    user_id: front_desk,
                    idempotency_key: "arrive-after-approval",
                    request_hash: "arrive-after-approval",
                },
                &appt2_id,
            )
            .unwrap();
        })
        .await
        .unwrap();

    let runs_after_approval = tool_json(
        &call_tool(
            &app,
            &token,
            "inspect_workflow_runs",
            json!({ "rule_id": rule_id, "status": "completed" }),
        )
        .await,
    );
    assert_eq!(runs_after_approval["count"], 1);
    let run_id = runs_after_approval["runs"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let single_run = tool_json(
        &call_tool(
            &app,
            &token,
            "inspect_workflow_runs",
            json!({ "run_id": run_id }),
        )
        .await,
    );
    assert_eq!(single_run["run"]["status"], "completed");
    assert_eq!(
        single_run["run"]["trace"]["initial_evaluation"]["matched"],
        true
    );
    assert_eq!(
        single_run["run"]["trace"]["initial_evaluation"]["predicates"][0]["field"],
        "has_premed_flag"
    );

    let expected_actor = actor_id.clone();
    let (authored_by, audit_rows, client_logs): (String, i64, i64) = store
        .call(move |db| {
            let authored: String = db
                .conn()
                .query_row(
                    "SELECT authored_by FROM workflow_rule_version WHERE rule_id = ?1 AND version_number = 1",
                    [&rule_id],
                    |r| r.get(0),
                )
                .unwrap();
            let audits: i64 = db
                .conn()
                .query_row(
                    "SELECT COUNT(*) FROM audit_event WHERE user_id = ?1 AND action = 'create_workflow_rule_draft' AND outcome = 'success'",
                    [&actor_id],
                    |r| r.get(0),
                )
                .unwrap();
            let logs: i64 = db
                .conn()
                .query_row(
                    "SELECT COUNT(*) FROM api_client_log WHERE api_client_id = ?1 AND path = '/mcp'",
                    [&client_id],
                    |r| r.get(0),
                )
                .unwrap();
            (authored, audits, logs)
        })
        .await
        .unwrap();
    assert_eq!(authored_by, expected_actor);
    assert_eq!(audit_rows, 1);
    assert!(client_logs >= 6);
}

#[tokio::test]
async fn mcp_workflow_tools_enforce_rbac_and_sandbox_write_blocks() {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);

    let (_, no_setup_token, _) = seed_mcp_client(
        &store,
        "wf-no-setup",
        vec![Permission::ScheduleView.as_str()],
        vec![Permission::ScheduleView],
        false,
    )
    .await;
    let denied = call_tool(&app, &no_setup_token, "list_workflow_recipes", json!({})).await;
    assert_eq!(denied["error"]["data"]["code"], "forbidden");

    let (_, sandbox_token, _) = seed_mcp_client(
        &store,
        "wf-sandbox",
        vec![Permission::SetupOffice.as_str()],
        vec![Permission::SetupOffice],
        true,
    )
    .await;
    let recipes_ok = call_tool(&app, &sandbox_token, "list_workflow_recipes", json!({})).await;
    assert!(recipes_ok.get("error").is_none());

    let blocked_write = call_tool(
        &app,
        &sandbox_token,
        "propose_workflow_rule_version",
        json!({
            "idempotency_key": "sandbox-attempt",
            "slug": "sandbox-rule",
            "name": "Sandbox Rule",
            "spec": {
                "trigger": { "kind": "domain_event", "event_types": ["appointment.arrived"] },
                "criteria": { "all": [{ "field": "has_premed_flag", "op": "eq", "value": true }] },
                "actions": [
                    {
                        "kind": "in_app_alert",
                        "severity": "fyi",
                        "title": "Hi",
                        "body": "Body"
                    }
                ]
            }
        }),
    )
    .await;
    assert_eq!(
        blocked_write["error"]["data"]["code"],
        "sandbox_write_blocked"
    );
}
