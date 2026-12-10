use std::io::Cursor;

use api::app::{AppState, Mode, router};
use api::mcp::stdio::run_stdio_proxy;
use api::startup;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use prakari::api_clients::{self, NewApiClient};
use prakari::commands::CommandRequest;
use prakari::demo::{DEMO_OFFICE_ID, DEMO_USER_ID};
use serde_json::{Value, json};
use tokio::net::TcpListener;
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

fn post_mcp(token: Option<&str>, body: Value) -> Request<Body> {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri("/mcp")
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(bearer) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {bearer}"));
    }
    builder.body(Body::from(body.to_string())).unwrap()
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

    let bad = send(
        &app,
        post_mcp(Some("pk_live_not_a_real_token"), init_body.clone()),
    )
    .await;
    assert_eq!(bad.status, StatusCode::UNAUTHORIZED);
    assert_eq!(bad.json()["error"], json!("unauthorized"));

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
    assert_eq!(claim_only_names, vec!["get_claim_followup_context"]);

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
    assert_eq!(tool_names.len(), 4);
    assert!(tool_names.contains(&"find_recall_candidates"));
    assert!(tool_names.contains(&"find_openings"));
    assert!(tool_names.contains(&"list_daily_exceptions"));
    assert!(tool_names.contains(&"get_morning_huddle"));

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
