use std::io::Cursor;
use std::sync::Arc;

use api::admin;
use api::app::{AppState, Mode, router};
use api::mcp::stdio::{StdioProxyOptions, run_stdio_proxy, run_stdio_proxy_with_options};
use api::startup;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto::Builder as AutoConnBuilder;
use hyper_util::service::TowerToHyperService;
use prakari::api_clients::{self, NewApiClient};
use prakari::commands::CommandRequest;
use prakari::demo::{DEMO_OFFICE_ID, DEMO_USER_ID};
use prakari::permissions::Permission;
use rustls::ServerConfig;
use rustls::pki_types::PrivateKeyDer;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;
use tower::ServiceExt;

struct Reply {
    status: StatusCode,
    headers: axum::http::HeaderMap,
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
    let headers = response.headers().clone();
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec();
    Reply {
        status,
        headers,
        body,
    }
}

fn post_mcp_with_session(
    token: Option<&str>,
    session_id: Option<&str>,
    body: Value,
) -> Request<Body> {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri("/mcp")
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(bearer) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {bearer}"));
    }
    if let Some(sid) = session_id {
        builder = builder.header("mcp-session-id", sid);
    }
    builder.body(Body::from(body.to_string())).unwrap()
}

fn post_mcp(token: Option<&str>, body: Value) -> Request<Body> {
    post_mcp_with_session(token, None, body)
}

#[allow(clippy::too_many_arguments)]
async fn create_client(
    store: &api::store::Store,
    key: &'static str,
    name: &'static str,
    scopes: Vec<&'static str>,
    office_id: Option<String>,
    acting_user_id: Option<String>,
    rate_limit: Option<i64>,
    sandbox: bool,
) -> (String, String) {
    store
        .call(move |db| {
            let owner = prakari::users::owner_user_id(db).unwrap().unwrap();
            let created = api_clients::create_api_client(
                db,
                &CommandRequest {
                    user_id: &owner,
                    idempotency_key: key,
                    request_hash: key,
                },
                &NewApiClient {
                    name,
                    scopes: &scopes,
                    office_id: office_id.as_deref(),
                    acting_user_id: acting_user_id.as_deref(),
                    rate_limit_per_minute: rate_limit,
                    sandbox,
                },
            )
            .unwrap();
            (created.id, created.token.unwrap())
        })
        .await
        .unwrap()
}

#[tokio::test]
async fn missing_invalid_and_revoked_tokens_return_401_without_touching_core() {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);

    let audits_before = store
        .call(|db| {
            db.conn()
                .query_row("SELECT COUNT(*) FROM audit_event", [], |row| {
                    row.get::<_, i64>(0)
                })
                .unwrap()
        })
        .await
        .unwrap();

    let init_body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {}
    });

    let missing = send(&app, post_mcp(None, init_body.clone())).await;
    assert_eq!(missing.status, StatusCode::UNAUTHORIZED);
    assert_eq!(missing.json()["error"], json!("unauthorized"));
    assert_eq!(
        missing.headers.get(header::WWW_AUTHENTICATE).unwrap(),
        "Bearer"
    );

    let bad = send(
        &app,
        post_mcp(Some("pk_live_not_a_real_token"), init_body.clone()),
    )
    .await;
    assert_eq!(bad.status, StatusCode::UNAUTHORIZED);
    assert_eq!(bad.json()["error"], json!("unauthorized"));
    assert_eq!(bad.headers.get(header::WWW_AUTHENTICATE).unwrap(), "Bearer");

    let audits_after_unauth = store
        .call(|db| {
            db.conn()
                .query_row("SELECT COUNT(*) FROM audit_event", [], |row| {
                    row.get::<_, i64>(0)
                })
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(audits_before, audits_after_unauth);

    let (client_id, token) = create_client(
        &store,
        "mcp-revoke-client",
        "MCP Revoke Test",
        vec!["schedule.view"],
        None,
        None,
        Some(60),
        false,
    )
    .await;

    let ok_reply = send(&app, post_mcp(Some(&token), init_body.clone())).await;
    assert_eq!(ok_reply.status, StatusCode::OK);
    assert_eq!(
        ok_reply.json()["result"]["serverInfo"]["name"],
        json!("prakari-mcp")
    );
    assert!(ok_reply.headers.contains_key("mcp-session-id"));

    // Case-insensitive Bearer scheme
    let lower_bearer = send(
        &app,
        Request::builder()
            .method(Method::POST)
            .uri("/mcp")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::AUTHORIZATION, format!("bearer {token}"))
            .body(Body::from(
                json!({ "jsonrpc": "2.0", "id": 99, "method": "ping" }).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(lower_bearer.status, StatusCode::OK);

    store
        .call(move |db| {
            let owner = prakari::users::owner_user_id(db).unwrap().unwrap();
            api_clients::revoke_api_client(
                db,
                &CommandRequest {
                    user_id: &owner,
                    idempotency_key: "mcp-revoke-action",
                    request_hash: "mcp-revoke-action",
                },
                &client_id,
            )
            .unwrap();
        })
        .await
        .unwrap();

    let revoked = send(&app, post_mcp(Some(&token), init_body)).await;
    assert_eq!(revoked.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn mcp_enforces_scopes_acting_user_permissions_unknown_fields_rate_limit_and_audit() {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);

    let zero_perm_user = "01MCPUSER00000000000000001";
    store
        .call(move |db| {
            db.conn()
                .execute(
                    "INSERT INTO user (id, name) VALUES (?1, 'No Permissions Agent')",
                    [zero_perm_user],
                )
                .unwrap();
        })
        .await
        .unwrap();

    let (_c1, token_without_scope) = create_client(
        &store,
        "mcp-no-sched",
        "Claim Only Client",
        vec!["claim.view"],
        None,
        Some(DEMO_USER_ID.to_string()),
        Some(60),
        false,
    )
    .await;

    let list_no_scope = send(
        &app,
        post_mcp(
            Some(&token_without_scope),
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
        ),
    )
    .await;
    assert_eq!(list_no_scope.status, StatusCode::OK);
    let claim_only_body = list_no_scope.json();
    let claim_only_names: Vec<&str> = claim_only_body["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert_eq!(
        claim_only_names,
        vec![
            "get_claim_followup_context",
            "list_practice_reports",
            "run_practice_report"
        ]
    );

    let call_forbidden = send(
        &app,
        post_mcp(
            Some(&token_without_scope),
            json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "list_daily_exceptions",
                    "arguments": {}
                }
            }),
        ),
    )
    .await;
    assert_eq!(call_forbidden.status, StatusCode::OK);
    assert_eq!(call_forbidden.json()["error"]["code"], json!(-32003));
    assert_eq!(
        call_forbidden.json()["error"]["data"]["code"],
        json!("forbidden")
    );

    let (_c2, token_no_user_perm) = create_client(
        &store,
        "mcp-user-denied",
        "Scope Present But Acting User Denied",
        vec!["schedule.view"],
        None,
        Some(zero_perm_user.to_string()),
        Some(60),
        false,
    )
    .await;
    let list_denied_user = send(
        &app,
        post_mcp(
            Some(&token_no_user_perm),
            json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" }),
        ),
    )
    .await;
    assert_eq!(list_denied_user.json()["result"]["tools"], json!([]));

    let (client_id, token_ok) = create_client(
        &store,
        "mcp-ok-client",
        "Demo Reader MCP",
        vec!["schedule.view"],
        Some(DEMO_OFFICE_ID.to_string()),
        Some(DEMO_USER_ID.to_string()),
        Some(10),
        false,
    )
    .await;

    let list_ok = send(
        &app,
        post_mcp(
            Some(&token_ok),
            json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/list" }),
        ),
    )
    .await;
    assert_eq!(list_ok.status, StatusCode::OK);
    let tools = list_ok.json()["result"]["tools"]
        .as_array()
        .unwrap()
        .clone();
    let tool_names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    for expected in [
        "find_recall_candidates",
        "find_openings",
        "list_daily_exceptions",
        "get_morning_huddle",
        "get_practice_overview",
        "list_practice_reports",
        "run_practice_report",
        "get_day_schedule",
        "list_staff_tasks",
        "list_schedule_queues",
    ] {
        assert!(
            tool_names.contains(&expected),
            "missing expected schedule.view tool {expected}; got {tool_names:?}"
        );
    }
    assert_eq!(tool_names.len(), 10, "got {tool_names:?}");
    assert!(
        tools
            .iter()
            .all(|t| t["annotations"]["openWorldHint"] == json!(false))
    );

    let unknown_envelope = send(
        &app,
        post_mcp(
            Some(&token_ok),
            json!({ "jsonrpc": "2.0", "id": 5, "method": "ping", "stray": true }),
        ),
    )
    .await;
    assert_eq!(unknown_envelope.status, StatusCode::BAD_REQUEST);

    let unknown_arg = send(
        &app,
        post_mcp(
            Some(&token_ok),
            json!({
                "jsonrpc": "2.0",
                "id": 6,
                "method": "tools/call",
                "params": {
                    "name": "list_daily_exceptions",
                    "arguments": { "bogus": 1 }
                }
            }),
        ),
    )
    .await;
    assert_eq!(unknown_arg.json()["error"]["code"], json!(-32602));

    let wrong_office = send(
        &app,
        post_mcp(
            Some(&token_ok),
            json!({
                "jsonrpc": "2.0",
                "id": 7,
                "method": "tools/call",
                "params": {
                    "name": "list_daily_exceptions",
                    "arguments": { "office_id": "01UNKNOWN_OFFICE0000000000" }
                }
            }),
        ),
    )
    .await;
    assert_eq!(wrong_office.json()["error"]["code"], json!(-32003));

    let call_ok = send(
        &app,
        post_mcp(
            Some(&token_ok),
            json!({
                "jsonrpc": "2.0",
                "id": 8,
                "method": "tools/call",
                "params": {
                    "name": "list_daily_exceptions",
                    "arguments": { "office_id": DEMO_OFFICE_ID }
                }
            }),
        ),
    )
    .await;
    assert_eq!(call_ok.status, StatusCode::OK);
    assert_eq!(call_ok.json()["result"]["isError"], json!(false));
    assert!(call_ok.json()["result"]["structuredContent"]["counts"]["total"].is_i64());

    let (log_count, audit_count) = store
        .call(move |db| {
            let logs: i64 = db
                .conn()
                .query_row(
                    "SELECT COUNT(*) FROM api_client_log WHERE api_client_id = ?1 AND path = '/mcp'",
                    [&client_id],
                    |row| row.get(0),
                )
                .unwrap();
            let audits: i64 = db
                .conn()
                .query_row(
                    "SELECT COUNT(*) FROM audit_event WHERE user_id = ?1 AND action = 'daily_exceptions' AND outcome = 'success'",
                    [DEMO_USER_ID],
                    |row| row.get(0),
                )
                .unwrap();
            (logs, audits)
        })
        .await
        .unwrap();
    assert!(log_count >= 5);
    assert!(audit_count >= 1);

    let (_c_rl, token_rl) = create_client(
        &store,
        "mcp-rate-limit",
        "Tiny Rate Limit",
        vec!["schedule.view"],
        None,
        Some(DEMO_USER_ID.to_string()),
        Some(1),
        false,
    )
    .await;
    let first = send(
        &app,
        post_mcp(
            Some(&token_rl),
            json!({ "jsonrpc": "2.0", "id": 9, "method": "ping" }),
        ),
    )
    .await;
    assert_eq!(first.status, StatusCode::OK);
    let second = send(
        &app,
        post_mcp(
            Some(&token_rl),
            json!({ "jsonrpc": "2.0", "id": 10, "method": "ping" }),
        ),
    )
    .await;
    assert_eq!(second.status, StatusCode::TOO_MANY_REQUESTS);
    assert!(second.headers.contains_key(header::RETRY_AFTER));
}

#[tokio::test]
async fn stdio_proxy_forwards_jsonrpc_over_http_without_opening_sqlite() {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);

    let (_cid, token) = create_client(
        &store,
        "mcp-stdio-client",
        "Stdio Proxy Client",
        vec!["schedule.view"],
        None,
        Some(DEMO_USER_ID.to_string()),
        Some(60),
        false,
    )
    .await;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let endpoint = format!("http://{addr}/mcp");
    let input = concat!(
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{}}\n",
        "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\"}\n"
    );
    let mut output = Vec::new();
    run_stdio_proxy(
        &endpoint,
        &token,
        Cursor::new(input.as_bytes()),
        &mut output,
    )
    .await
    .unwrap();
    server.abort();

    let text = String::from_utf8(output).unwrap();
    let lines: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["id"], json!(1));
    assert_eq!(
        lines[0]["result"]["serverInfo"]["name"],
        json!("prakari-mcp")
    );
    assert_eq!(lines[1]["id"], json!(2));
    let stdio_names: Vec<&str> = lines[1]["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert!(stdio_names.contains(&"list_daily_exceptions"));
}

async fn seed_all_perms_client(
    store: &api::store::Store,
    key: &'static str,
    scopes: Vec<&'static str>,
    sandbox: bool,
) -> (String, String, String) {
    store
        .call(move |db| {
            let actor = format!("01MCPQAU{key:0>18}");
            let actor: String = actor.chars().take(26).collect();
            db.conn()
                .execute(
                    "INSERT OR IGNORE INTO user (id, name) VALUES (?1, 'MCP QA Actor')",
                    [&actor],
                )
                .unwrap();
            let role_id = format!("role-qa-{key}");
            db.conn()
                .execute(
                    "INSERT OR IGNORE INTO role (id, name, assignable_by_manager) VALUES (?1, ?2, 1)",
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
            let assign_id = format!("01MCPQAA{key:0>18}");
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
async fn mcp_protocol_negotiation_instructions_meta_notifications_and_http_methods() {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);

    let (_cid, token) = create_client(
        &store,
        "mcp-proto-client",
        "Protocol Client",
        vec!["schedule.view", "report.production", "report.financial"],
        None,
        Some(DEMO_USER_ID.to_string()),
        Some(120),
        true,
    )
    .await;

    // Default initialize negotiates 2025-06-18, returns instructions, capabilities, and Mcp-Session-Id
    let init_default = send(
        &app,
        post_mcp(
            Some(&token),
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "_meta": { "progressToken": "init-1" }
                }
            }),
        ),
    )
    .await;
    assert_eq!(init_default.status, StatusCode::OK);
    let sid = init_default
        .headers
        .get("mcp-session-id")
        .expect("Mcp-Session-Id on initialize")
        .to_str()
        .unwrap()
        .to_string();
    assert!(sid.starts_with("mcps_"));
    let init_json = init_default.json();
    assert_eq!(init_json["result"]["protocolVersion"], json!("2025-06-18"));
    assert!(
        init_json["result"]["capabilities"]["prompts"]["listChanged"] == json!(false)
            && init_json["result"]["capabilities"]["resources"]["listChanged"] == json!(false)
    );
    let instructions = init_json["result"]["instructions"].as_str().unwrap();
    assert!(instructions.contains("HIPAA-sanitized"));
    assert!(instructions.contains("_cents"));
    assert!(instructions.contains("set_session_phi_mode"));

    // Client requesting 2025-03-26 gets 2025-03-26 echoed
    let init_old = send(
        &app,
        post_mcp(
            Some(&token),
            json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "initialize",
                "params": { "protocolVersion": "2025-03-26" }
            }),
        ),
    )
    .await;
    assert_eq!(
        init_old.json()["result"]["protocolVersion"],
        json!("2025-03-26")
    );

    // Unknown field on initialize still rejected
    let init_bad = send(
        &app,
        post_mcp(
            Some(&token),
            json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "initialize",
                "params": { "bogusField": true }
            }),
        ),
    )
    .await;
    assert_eq!(init_bad.json()["error"]["code"], json!(-32602));

    // _meta accepted on tools/call, prompts/get, and resources/read
    let call_meta = send(
        &app,
        post_mcp_with_session(
            Some(&token),
            Some(&sid),
            json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": {
                    "name": "get_practice_overview",
                    "arguments": {},
                    "_meta": { "progressToken": 42 }
                }
            }),
        ),
    )
    .await;
    assert_eq!(call_meta.status, StatusCode::OK);
    assert!(call_meta.json().get("error").is_none());

    let res_meta = send(
        &app,
        post_mcp_with_session(
            Some(&token),
            Some(&sid),
            json!({
                "jsonrpc": "2.0",
                "id": 5,
                "method": "resources/read",
                "params": {
                    "uri": "prakari://practice/glossary",
                    "_meta": { "progressToken": "r1" }
                }
            }),
        ),
    )
    .await;
    assert!(res_meta.json().get("error").is_none());

    let prompt_meta = send(
        &app,
        post_mcp_with_session(
            Some(&token),
            Some(&sid),
            json!({
                "jsonrpc": "2.0",
                "id": 6,
                "method": "prompts/get",
                "params": {
                    "name": "morning_huddle",
                    "arguments": {},
                    "_meta": { "progressToken": "p1" }
                }
            }),
        ),
    )
    .await;
    assert!(prompt_meta.json().get("error").is_none());

    // Any notifications/* without id returns 202 Accepted with empty body
    for method in [
        "notifications/initialized",
        "notifications/cancelled",
        "notifications/roots/list_changed",
    ] {
        let notif = send(
            &app,
            post_mcp_with_session(
                Some(&token),
                Some(&sid),
                json!({ "jsonrpc": "2.0", "method": method }),
            ),
        )
        .await;
        assert_eq!(notif.status, StatusCode::ACCEPTED, "{method}");
        assert!(notif.body.is_empty(), "{method} body should be empty");
    }

    // GET /mcp returns 405 Method Not Allowed with Allow header listing POST & DELETE
    let get_resp = send(
        &app,
        Request::builder()
            .method(Method::GET)
            .uri("/mcp")
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(get_resp.status, StatusCode::METHOD_NOT_ALLOWED);
    let allow = get_resp
        .headers
        .get(header::ALLOW)
        .unwrap()
        .to_str()
        .unwrap();
    assert!(
        allow.contains("POST") && allow.contains("DELETE"),
        "allow={allow}"
    );

    // DELETE /mcp requires auth (401 + WWW-Authenticate) and returns 204 when authenticated
    let del_unauth = send(
        &app,
        Request::builder()
            .method(Method::DELETE)
            .uri("/mcp")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(del_unauth.status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        del_unauth.headers.get(header::WWW_AUTHENTICATE).unwrap(),
        "Bearer"
    );

    let del_ok = send(
        &app,
        Request::builder()
            .method(Method::DELETE)
            .uri("/mcp")
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header("mcp-session-id", &sid)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(del_ok.status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn mcp_no_phi_preset_resources_prompts_and_redaction_work_without_leaks() {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);

    let (_cid, no_phi_token, _actor) = seed_all_perms_client(
        &store,
        "nophi",
        vec!["report.production", "report.financial"],
        true,
    )
    .await;

    let init = send(
        &app,
        post_mcp(
            Some(&no_phi_token),
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }),
        ),
    )
    .await;
    let sid = init
        .headers
        .get("mcp-session-id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();

    // tools/list hides set_session_phi_mode and write tools
    let listed = send(
        &app,
        post_mcp_with_session(
            Some(&no_phi_token),
            Some(&sid),
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
        ),
    )
    .await
    .json();
    let names: Vec<&str> = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert!(!names.contains(&"set_session_phi_mode"));
    assert!(!names.contains(&"search_patients"));
    assert!(!names.contains(&"reserve_appointment"));
    for expected in [
        "get_practice_overview",
        "list_practice_reports",
        "run_practice_report",
        "get_practice_scorecard",
        "get_day_sheet",
        "find_unscheduled_treatment",
    ] {
        assert!(names.contains(&expected), "missing {expected} in {names:?}");
    }

    // Direct call to set_session_phi_mode is forbidden for No-PHI token
    let phi_attempt = send(
        &app,
        post_mcp_with_session(
            Some(&no_phi_token),
            Some(&sid),
            json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "set_session_phi_mode",
                    "arguments": {
                        "mode": "full",
                        "confirmed_by_doctor": true,
                        "reason": "should fail"
                    }
                }
            }),
        ),
    )
    .await
    .json();
    assert_eq!(phi_attempt["error"]["code"], json!(-32003));
    assert_eq!(phi_attempt["error"]["data"]["code"], json!("forbidden"));

    // Write tool blocked by sandbox
    let write_attempt = send(
        &app,
        post_mcp_with_session(
            Some(&no_phi_token),
            Some(&sid),
            json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": {
                    "name": "create_staff_task",
                    "arguments": {
                        "idempotency_key": "nophi-write-1",
                        "office_id": DEMO_OFFICE_ID,
                        "title": "Blocked"
                    }
                }
            }),
        ),
    )
    .await
    .json();
    assert_eq!(write_attempt["error"]["code"], json!(-32003));
    assert_eq!(
        write_attempt["error"]["data"]["code"],
        json!("sandbox_write_blocked")
    );

    // Resources list, templates, and reads all work with zero PHI
    let res_list = send(
        &app,
        post_mcp_with_session(
            Some(&no_phi_token),
            Some(&sid),
            json!({ "jsonrpc": "2.0", "id": 5, "method": "resources/list" }),
        ),
    )
    .await
    .json();
    let uris: Vec<&str> = res_list["result"]["resources"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["uri"].as_str())
        .collect();
    assert!(uris.contains(&"prakari://practice/overview"));
    assert!(uris.contains(&"prakari://reports/catalog"));
    assert!(uris.contains(&"prakari://practice/glossary"));

    let tmpl = send(
        &app,
        post_mcp_with_session(
            Some(&no_phi_token),
            Some(&sid),
            json!({ "jsonrpc": "2.0", "id": 6, "method": "resources/templates/list" }),
        ),
    )
    .await
    .json();
    assert_eq!(tmpl["result"]["resourceTemplates"], json!([]));

    for uri in uris {
        let read_res = send(
            &app,
            post_mcp_with_session(
                Some(&no_phi_token),
                Some(&sid),
                json!({
                    "jsonrpc": "2.0",
                    "id": 7,
                    "method": "resources/read",
                    "params": { "uri": uri }
                }),
            ),
        )
        .await
        .json();
        assert!(
            read_res["result"]["contents"][0]["text"]
                .as_str()
                .is_some_and(|t| !t.is_empty()),
            "empty resource {uri}: {read_res}"
        );
    }

    // Prompts list hides patient_previsit_brief; prompts/get refuses it
    let prompt_list = send(
        &app,
        post_mcp_with_session(
            Some(&no_phi_token),
            Some(&sid),
            json!({ "jsonrpc": "2.0", "id": 8, "method": "prompts/list" }),
        ),
    )
    .await
    .json();
    let prompt_names: Vec<&str> = prompt_list["result"]["prompts"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|p| p["name"].as_str())
        .collect();
    assert!(prompt_names.contains(&"monthly_business_review"));
    assert!(prompt_names.contains(&"ar_and_claims_audit"));
    assert!(!prompt_names.contains(&"patient_previsit_brief"));

    let denied_prompt = send(
        &app,
        post_mcp_with_session(
            Some(&no_phi_token),
            Some(&sid),
            json!({
                "jsonrpc": "2.0",
                "id": 9,
                "method": "prompts/get",
                "params": {
                    "name": "patient_previsit_brief",
                    "arguments": { "patient_query": "Marisol" }
                }
            }),
        ),
    )
    .await
    .json();
    assert_eq!(denied_prompt["error"]["code"], json!(-32003));

    // run_practice_report on unscheduled_treatment redacts all PHI columns and patient names
    let report = send(
        &app,
        post_mcp_with_session(
            Some(&no_phi_token),
            Some(&sid),
            json!({
                "jsonrpc": "2.0",
                "id": 10,
                "method": "tools/call",
                "params": {
                    "name": "run_practice_report",
                    "arguments": { "report": "unscheduled_treatment" }
                }
            }),
        ),
    )
    .await
    .json();
    assert!(report.get("error").is_none(), "report error: {report}");
    let sc = &report["result"]["structuredContent"];
    assert_eq!(sc["phi_redacted"], json!(true));
    let serialized = sc.to_string();
    assert!(
        !serialized.contains("Marisol"),
        "No-PHI report leaked patient name: {serialized}"
    );
}

#[tokio::test]
async fn mcp_hipaa_sanitized_default_overrides_expiry_isolation_and_diagnosed_patients() {
    let store = startup::every_day_demo_store().unwrap();
    let state = AppState::new(store.clone(), Mode::Demo);
    let sessions_handle = state.mcp_sessions().clone();
    let app = router(state, None);

    let full_qa_scopes = vec![
        "patient.view",
        "schedule.view",
        "chart.view",
        "note.view",
        "money.view_ledger",
        "claim.view",
        "report.production",
        "report.financial",
        "setup.catalog",
    ];
    let (_cid1, token_a, actor_a) =
        seed_all_perms_client(&store, "hipaaqa1", full_qa_scopes.clone(), true).await;
    let (_cid2, token_b, _actor_b) =
        seed_all_perms_client(&store, "hipaaqa2", full_qa_scopes, true).await;

    // Seed a caries diagnosis today on Marisol Vega so list_clinical_findings is guaranteed non-empty
    let today_str = store
        .call(move |db| {
            let chart_id: String = db
                .conn()
                .query_row(
                    "SELECT c.id FROM chart c \
                     JOIN patient p ON p.id = c.patient_id \
                     JOIN person pe ON pe.id = p.person_id \
                     WHERE pe.first_name = 'Marisol' AND pe.last_name = 'Vega' LIMIT 1",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            let today = prakari::local_time::local_today(db, DEMO_OFFICE_ID).unwrap();
            prakari::clinical::record_finding(
                db,
                &CommandRequest {
                    user_id: &actor_a,
                    idempotency_key: "mcp-hipaa-caries-today",
                    request_hash: "mcp-hipaa-caries-today",
                },
                &prakari::clinical::RecordedFinding {
                    chart_id: &chart_id,
                    finding_type: "caries",
                    observed_on: today,
                    target: Some(prakari::clinical::AnatomicalTargetInput {
                        numbering_system: Some("universal"),
                        tooth: Some("14"),
                        surfaces: Some("MO"),
                        region_kind: None,
                        region: None,
                    }),
                    material: None,
                    alloy: None,
                    label: None,
                    missing_reason: None,
                    missing_tooth_override: None,
                },
            )
            .unwrap();
            prakari::dates::date_text(today)
        })
        .await
        .unwrap();

    // Initialize session for token_a
    let init = send(
        &app,
        post_mcp(
            Some(&token_a),
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }),
        ),
    )
    .await;
    let sid = init
        .headers
        .get("mcp-session-id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();

    // 1. Default HIPAA-sanitized mode: search_patients returns initials "M. V." & masked chart/DOB
    let search_sanitized = send(
        &app,
        post_mcp_with_session(
            Some(&token_a),
            Some(&sid),
            json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "search_patients",
                    "arguments": { "query": "Marisol" }
                }
            }),
        ),
    )
    .await
    .json();
    let sc = &search_sanitized["result"]["structuredContent"];
    assert_eq!(sc["phi_disclosure_mode"], json!("sanitized"));
    assert_eq!(sc["phi_sanitized"], json!(true));
    assert_eq!(sc["patients"][0]["display_name"], json!("M. V."));
    assert!(!sc.to_string().contains("Marisol"));

    // Default HIPAA-sanitized mode on list_clinical_findings ("patients diagnosed today")
    let findings_sanitized = send(
        &app,
        post_mcp_with_session(
            Some(&token_a),
            Some(&sid),
            json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "list_clinical_findings",
                    "arguments": { "date": today_str, "office_id": DEMO_OFFICE_ID }
                }
            }),
        ),
    )
    .await
    .json();
    let fsc = &findings_sanitized["result"]["structuredContent"];
    assert_eq!(fsc["phi_disclosure_mode"], json!("sanitized"));
    assert_eq!(fsc["phi_sanitized"], json!(true));
    assert!(
        fsc["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["patient_name"] == json!("M. V.")),
        "expected M. V. in findings: {fsc}"
    );
    assert!(!fsc.to_string().contains("Marisol"));

    // 2. Refusals on set_session_phi_mode: missing session, unconfirmed, blank reason
    let no_session = send(
        &app,
        post_mcp(
            Some(&token_a),
            json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": {
                    "name": "set_session_phi_mode",
                    "arguments": {
                        "mode": "first_last_initial",
                        "confirmed_by_doctor": true,
                        "reason": "Huddle"
                    }
                }
            }),
        ),
    )
    .await
    .json();
    assert_eq!(
        no_session["error"]["data"]["code"],
        json!("session_required")
    );

    let unconfirmed = send(
        &app,
        post_mcp_with_session(
            Some(&token_a),
            Some(&sid),
            json!({
                "jsonrpc": "2.0",
                "id": 5,
                "method": "tools/call",
                "params": {
                    "name": "set_session_phi_mode",
                    "arguments": {
                        "mode": "first_last_initial",
                        "confirmed_by_doctor": false,
                        "reason": "Huddle"
                    }
                }
            }),
        ),
    )
    .await
    .json();
    assert!(unconfirmed.get("error").is_some());

    let blank_reason = send(
        &app,
        post_mcp_with_session(
            Some(&token_a),
            Some(&sid),
            json!({
                "jsonrpc": "2.0",
                "id": 6,
                "method": "tools/call",
                "params": {
                    "name": "set_session_phi_mode",
                    "arguments": {
                        "mode": "full",
                        "confirmed_by_doctor": true,
                        "reason": "   "
                    }
                }
            }),
        ),
    )
    .await
    .json();
    assert!(blank_reason.get("error").is_some());

    // 3. Elevate to first_last_initial (allowed on sandbox: true token!)
    let set_fli = send(
        &app,
        post_mcp_with_session(
            Some(&token_a),
            Some(&sid),
            json!({
                "jsonrpc": "2.0",
                "id": 7,
                "method": "tools/call",
                "params": {
                    "name": "set_session_phi_mode",
                    "arguments": {
                        "mode": "first_last_initial",
                        "confirmed_by_doctor": true,
                        "reason": "Doctor reviewing diagnosed patients"
                    }
                }
            }),
        ),
    )
    .await
    .json();
    assert!(set_fli.get("error").is_none(), "set_fli error: {set_fli}");

    let findings_fli = send(
        &app,
        post_mcp_with_session(
            Some(&token_a),
            Some(&sid),
            json!({
                "jsonrpc": "2.0",
                "id": 8,
                "method": "tools/call",
                "params": {
                    "name": "list_clinical_findings",
                    "arguments": { "date": today_str, "office_id": DEMO_OFFICE_ID }
                }
            }),
        ),
    )
    .await
    .json();
    let fli_sc = &findings_fli["result"]["structuredContent"];
    assert_eq!(fli_sc["phi_disclosure_mode"], json!("first_last_initial"));
    assert_eq!(fli_sc["phi_sanitized"], json!(true));
    assert!(
        fli_sc["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["patient_name"] == json!("Marisol V."))
    );

    // 4. Elevate to full
    let set_full = send(
        &app,
        post_mcp_with_session(
            Some(&token_a),
            Some(&sid),
            json!({
                "jsonrpc": "2.0",
                "id": 9,
                "method": "tools/call",
                "params": {
                    "name": "set_session_phi_mode",
                    "arguments": {
                        "mode": "full",
                        "confirmed_by_doctor": true,
                        "reason": "Doctor chart review",
                        "duration_minutes": 15
                    }
                }
            }),
        ),
    )
    .await
    .json();
    assert!(set_full.get("error").is_none());

    let search_full = send(
        &app,
        post_mcp_with_session(
            Some(&token_a),
            Some(&sid),
            json!({
                "jsonrpc": "2.0",
                "id": 10,
                "method": "tools/call",
                "params": {
                    "name": "search_patients",
                    "arguments": { "query": "Marisol" }
                }
            }),
        ),
    )
    .await
    .json();
    assert_eq!(
        search_full["result"]["structuredContent"]["phi_disclosure_mode"],
        json!("full")
    );
    assert_eq!(
        search_full["result"]["structuredContent"]["phi_sanitized"],
        json!(false)
    );
    assert_eq!(
        search_full["result"]["structuredContent"]["patients"][0]["display_name"],
        json!("Marisol Vega")
    );

    // 5. Cross-client Mcp-Session-Id isolation (token_b cannot use or delete token_a's session)
    let cross_post = send(
        &app,
        post_mcp_with_session(
            Some(&token_b),
            Some(&sid),
            json!({
                "jsonrpc": "2.0",
                "id": 11,
                "method": "tools/call",
                "params": {
                    "name": "search_patients",
                    "arguments": { "query": "Marisol" }
                }
            }),
        ),
    )
    .await
    .json();
    assert_eq!(cross_post["error"]["code"], json!(-32003));
    assert_eq!(cross_post["error"]["data"]["code"], json!("forbidden"));

    let cross_del = send(
        &app,
        Request::builder()
            .method(Method::DELETE)
            .uri("/mcp")
            .header(header::AUTHORIZATION, format!("Bearer {token_b}"))
            .header("mcp-session-id", &sid)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(cross_del.status, StatusCode::FORBIDDEN);

    // 6. Auto-expiry reverts override back to Sanitized
    sessions_handle.expire_override_now(&sid);
    let after_expiry = send(
        &app,
        post_mcp_with_session(
            Some(&token_a),
            Some(&sid),
            json!({
                "jsonrpc": "2.0",
                "id": 12,
                "method": "tools/call",
                "params": {
                    "name": "search_patients",
                    "arguments": { "query": "Marisol" }
                }
            }),
        ),
    )
    .await
    .json();
    assert_eq!(
        after_expiry["result"]["structuredContent"]["phi_disclosure_mode"],
        json!("sanitized")
    );
    assert_eq!(
        after_expiry["result"]["structuredContent"]["patients"][0]["display_name"],
        json!("M. V.")
    );

    // 7. Re-elevate then DELETE /mcp resets session completely
    let _ = send(
        &app,
        post_mcp_with_session(
            Some(&token_a),
            Some(&sid),
            json!({
                "jsonrpc": "2.0",
                "id": 13,
                "method": "tools/call",
                "params": {
                    "name": "set_session_phi_mode",
                    "arguments": {
                        "mode": "full",
                        "confirmed_by_doctor": true,
                        "reason": "Re-elevate before delete"
                    }
                }
            }),
        ),
    )
    .await;
    let del_reply = send(
        &app,
        Request::builder()
            .method(Method::DELETE)
            .uri("/mcp")
            .header(header::AUTHORIZATION, format!("Bearer {token_a}"))
            .header("mcp-session-id", &sid)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(del_reply.status, StatusCode::NO_CONTENT);

    let after_delete = send(
        &app,
        post_mcp_with_session(
            Some(&token_a),
            Some(&sid),
            json!({
                "jsonrpc": "2.0",
                "id": 14,
                "method": "tools/call",
                "params": {
                    "name": "search_patients",
                    "arguments": { "query": "Marisol" }
                }
            }),
        ),
    )
    .await
    .json();
    assert_eq!(
        after_delete["result"]["structuredContent"]["phi_disclosure_mode"],
        json!("sanitized")
    );
    assert_eq!(
        after_delete["result"]["structuredContent"]["patients"][0]["display_name"],
        json!("M. V.")
    );
}

#[tokio::test]
async fn stdio_proxy_supports_https_custom_ca_session_propagation_error_id_and_admin_cli() {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);

    let (_cid, token, _actor) = seed_all_perms_client(
        &store,
        "stdiotls",
        vec!["patient.view", "schedule.view"],
        true,
    )
    .await;

    // Spin up local HTTPS server with self-signed cert for 127.0.0.1
    let cert = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_string()]).unwrap();
    let cert_pem = cert.cert.pem();
    let cert_der = cert.cert.der().clone();
    let key_der = PrivateKeyDer::Pkcs8(cert.key_pair.serialize_der().into());
    let server_config =
        ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![cert_der], key_der)
            .unwrap();
    let acceptor = TlsAcceptor::from(Arc::new(server_config));

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app_for_tls = app.clone();
    let server = tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            let acceptor = acceptor.clone();
            let svc_app = app_for_tls.clone();
            tokio::spawn(async move {
                let Ok(tls_stream) = acceptor.accept(stream).await else {
                    return;
                };
                let service = TowerToHyperService::new(svc_app);
                let _ = AutoConnBuilder::new(TokioExecutor::new())
                    .serve_connection(TokioIo::new(tls_stream), service)
                    .await;
            });
        }
    });

    let ca_file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(ca_file.path(), cert_pem.as_bytes()).unwrap();
    let endpoint = format!("https://{addr}/mcp");

    // 1. HTTPS with --ca-cert: initialize -> notification -> elevate session -> search_patients (proves Mcp-Session-Id propagated!)
    let input = concat!(
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-06-18\"}}\n",
        "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"set_session_phi_mode\",\"arguments\":{\"mode\":\"first_last_initial\",\"confirmed_by_doctor\":true,\"reason\":\"stdio review\"}}}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/call\",\"params\":{\"name\":\"search_patients\",\"arguments\":{\"query\":\"Marisol\"}}}\n"
    );
    let mut output = Vec::new();
    let options = StdioProxyOptions {
        ca_cert: Some(ca_file.path().to_path_buf()),
        ..StdioProxyOptions::default()
    };
    run_stdio_proxy_with_options(
        &endpoint,
        &token,
        &options,
        Cursor::new(input.as_bytes()),
        &mut output,
    )
    .await
    .unwrap();

    let text = String::from_utf8(output).unwrap();
    let lines: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        lines.len(),
        3,
        "expected 3 responses (notification suppressed): {lines:?}"
    );
    assert_eq!(lines[0]["id"], json!(1));
    assert_eq!(lines[0]["result"]["protocolVersion"], json!("2025-06-18"));
    assert_eq!(lines[1]["id"], json!(2));
    assert!(
        lines[1].get("error").is_none(),
        "set_session_phi_mode failed: {}",
        lines[1]
    );
    assert_eq!(lines[2]["id"], json!(3));
    assert_eq!(
        lines[2]["result"]["structuredContent"]["patients"][0]["display_name"],
        json!("Marisol V.")
    );

    // 2. HTTPS WITHOUT custom CA rejects untrusted cert, echoes request id (42), and suppresses notification error
    let fail_input = concat!(
        "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":42,\"method\":\"ping\"}\n"
    );
    let mut fail_out = Vec::new();
    run_stdio_proxy_with_options(
        &endpoint,
        &token,
        &StdioProxyOptions::default(),
        Cursor::new(fail_input.as_bytes()),
        &mut fail_out,
    )
    .await
    .unwrap();
    let fail_lines: Vec<Value> = String::from_utf8(fail_out)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(fail_lines.len(), 1);
    assert_eq!(fail_lines[0]["id"], json!(42));
    assert_eq!(fail_lines[0]["error"]["code"], json!(-32603));

    server.abort();

    // 3. prakari-admin mcp-stdio CLI parsing & round-trip
    let parsed = admin::parse(
        [
            "mcp-stdio",
            "--url",
            "https://office.lan.prakari.com/mcp",
            "--token",
            "pk_sandbox_test",
            "--ca-cert",
            "/tmp/ca.pem",
        ]
        .into_iter()
        .map(String::from),
    )
    .unwrap();
    assert!(!parsed.is_write());
    assert!(!parsed.needs_password());
    let roundtrip = admin::parse(parsed.to_arguments()).unwrap();
    assert_eq!(parsed, roundtrip);
    assert!(admin::parse(["mcp-stdio", "--bogus", "1"].into_iter().map(String::from)).is_err());
}
