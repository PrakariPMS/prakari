use std::sync::{Arc, Mutex};
use std::time::Duration;

use api::app::{AppState, Mode, router};
use api::mcp::events::dispatch_pending_webhooks;
use api::startup;
use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use axum::routing::post;
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto::Builder as AutoConnBuilder;
use hyper_util::service::TowerToHyperService;
use prakari::api_clients::{self, NewApiClient};
use prakari::commands::{CommandRequest, Reader};
use prakari::demo::DEMO_OFFICE_ID;
use prakari::domain_events::DomainEventType;
use prakari::exceptions::{DailyExceptionsFilter, ExceptionKind, daily_exceptions};
use prakari::mcp_events::{hmac_sha256_hex, list_mcp_dead_letters};
use prakari::permissions::Permission;
use prakari::tasks::{NewStaffTask, TaskEntityKind, TaskPriority, create_staff_task};
use rustls::ServerConfig;
use rustls::pki_types::PrivateKeyDer;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;

use crate::common::{request_with_headers, send};

fn post_mcp(token: &str, body: Value) -> Request<Body> {
    let auth = format!("Bearer {token}");
    request_with_headers(
        Method::POST,
        "/mcp",
        &[("authorization", &auth)],
        Some(body),
    )
}

fn post_mcp_with_last_event_id(token: &str, last_event_id: i64, body: Value) -> Request<Body> {
    let auth = format!("Bearer {token}");
    let last_id = last_event_id.to_string();
    request_with_headers(
        Method::POST,
        "/mcp",
        &[("authorization", &auth), ("last-event-id", &last_id)],
        Some(body),
    )
}

async fn create_client(
    store: &api::store::Store,
    key: &'static str,
    name: &'static str,
    scopes: Vec<&'static str>,
    office_id: Option<String>,
    acting_user_id: Option<String>,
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
                    rate_limit_per_minute: Some(120),
                    sandbox: false,
                },
            )
            .unwrap();
            (created.id, created.token.unwrap())
        })
        .await
        .unwrap()
}

async fn seed_all_perms_user(store: &api::store::Store, key: &'static str) -> String {
    store
        .call(move |db| {
            let actor = format!("01MCPEVUSER{key:0>15}");
            let actor: String = actor.chars().take(26).collect();
            db.conn()
                .execute(
                    "INSERT OR IGNORE INTO user (id, name) VALUES (?1, 'MCP Events Actor')",
                    [&actor],
                )
                .unwrap();
            let role_id = format!("role-ev-{key}");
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
            let assign_id = format!("01MCPEVASGN{key:0>15}");
            let assign_id: String = assign_id.chars().take(26).collect();
            db.conn()
                .execute(
                    "INSERT OR IGNORE INTO user_role (id, user_id, role_id, office_id, effective_from) \
                     VALUES (?1, ?2, ?3, NULL, '2020-01-01')",
                    [&assign_id, &actor, &role_id],
                )
                .unwrap();
            actor
        })
        .await
        .unwrap()
}

async fn create_task_event(
    store: &api::store::Store,
    actor: &str,
    key: &'static str,
    title: &'static str,
) -> String {
    let actor = actor.to_string();
    store
        .call(move |db| {
            let created = create_staff_task(
                db,
                &CommandRequest {
                    user_id: &actor,
                    idempotency_key: key,
                    request_hash: key,
                },
                &NewStaffTask {
                    office_id: DEMO_OFFICE_ID,
                    patient_id: None,
                    entity_kind: TaskEntityKind::None,
                    entity_id: None,
                    title,
                    notes: None,
                    priority: TaskPriority::Important,
                    assigned_user_id: None,
                    assigned_role_id: None,
                    due_on: None,
                },
            )
            .unwrap();
            created.task.id
        })
        .await
        .unwrap()
}

#[tokio::test]
async fn mcp_events_catalog_subscribe_list_unsubscribe_and_scoping_enforced() {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);

    let (_, owner_token) = create_client(
        &store,
        "ev-owner",
        "Events Owner",
        vec!["schedule.view", "patient.view"],
        None,
        None,
    )
    .await;

    let init = send(
        &app,
        post_mcp(
            &owner_token,
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
        ),
    )
    .await;
    assert_eq!(init.status, StatusCode::OK);
    assert_eq!(
        init.json()["result"]["capabilities"]["events"]["modes"],
        json!(["poll", "sse", "webhook"])
    );
    assert_eq!(
        init.json()["result"]["capabilities"]["events"]["cursorResumption"],
        json!(true)
    );

    let catalog = send(
        &app,
        post_mcp(
            &owner_token,
            json!({"jsonrpc": "2.0", "id": 2, "method": "events/catalog"}),
        ),
    )
    .await;
    assert_eq!(catalog.status, StatusCode::OK);
    let catalog_events = catalog.json()["result"]["events"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(catalog_events.len(), DomainEventType::ALL.len());
    assert!(
        catalog_events
            .iter()
            .all(|item| item["phi_minimized"] == json!(true))
    );

    let limited_user = store
        .call(|db| {
            let uid = "01MCPEVLIMITED000000000001".to_string();
            db.conn()
                .execute(
                    "INSERT INTO user (id, name) VALUES (?1, 'No Schedule Perms')",
                    [&uid],
                )
                .unwrap();
            let role_id = "01MCPEVROLE000000000000001";
            db.conn()
                .execute(
                    "INSERT INTO role (id, name, assignable_by_manager) VALUES (?1, 'Chart Only', 1)",
                    [role_id],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO role_permission (role_id, permission) VALUES (?1, ?2)",
                    [role_id, Permission::ChartView.as_str()],
                )
                .unwrap();
            db.conn()
                .execute(
                    "INSERT INTO user_role (id, user_id, role_id, office_id, effective_from) \
                     VALUES ('01MCPEVLIMASGN000000000001', ?1, ?2, ?3, '2020-01-01')",
                    [&uid, role_id, DEMO_OFFICE_ID],
                )
                .unwrap();
            uid
        })
        .await
        .unwrap();

    let (_, limited_token) = create_client(
        &store,
        "ev-limited",
        "Limited Client",
        vec!["chart.view"],
        Some(DEMO_OFFICE_ID.to_string()),
        Some(limited_user),
    )
    .await;

    let denied_sub = send(
        &app,
        post_mcp(
            &limited_token,
            json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "events/subscribe",
                "params": {
                    "event_types": ["task.created"],
                    "office_id": DEMO_OFFICE_ID,
                    "delivery_mode": "poll"
                }
            }),
        ),
    )
    .await;
    assert_eq!(denied_sub.status, StatusCode::OK);
    assert_eq!(denied_sub.json()["error"]["code"], json!(-32003));
    assert_eq!(
        denied_sub.json()["error"]["data"]["code"],
        json!("forbidden")
    );

    let sub = send(
        &app,
        post_mcp(
            &owner_token,
            json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "events/subscribe",
                "params": {
                    "event_types": ["task.created"],
                    "office_id": DEMO_OFFICE_ID,
                    "delivery_mode": "poll"
                }
            }),
        ),
    )
    .await;
    assert_eq!(sub.status, StatusCode::OK);
    let sub_id = sub.json()["result"]["subscription_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(sub.json()["result"]["active"], json!(true));

    let listed = send(
        &app,
        post_mcp(
            &owner_token,
            json!({"jsonrpc": "2.0", "id": 5, "method": "events/list"}),
        ),
    )
    .await;
    assert_eq!(listed.status, StatusCode::OK);
    let subs = listed.json()["result"]["subscriptions"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(subs.len(), 1);
    assert_eq!(subs[0]["subscription_id"], json!(sub_id));

    let unsub = send(
        &app,
        post_mcp(
            &owner_token,
            json!({
                "jsonrpc": "2.0",
                "id": 6,
                "method": "events/unsubscribe",
                "params": { "subscription_id": sub_id }
            }),
        ),
    )
    .await;
    assert_eq!(unsub.status, StatusCode::OK);
    assert_eq!(unsub.json()["result"]["unsubscribed"], json!(true));
}

#[tokio::test]
async fn mcp_events_poll_and_sse_stream_resume_across_disconnect_without_gaps() {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);

    let actor = seed_all_perms_user(&store, "resume").await;
    let (_, token) = create_client(
        &store,
        "ev-resume",
        "Resume Agent",
        vec!["schedule.view", "patient.view"],
        None,
        Some(actor.clone()),
    )
    .await;

    let sub = send(
        &app,
        post_mcp(
            &token,
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "events/subscribe",
                "params": {
                    "event_types": ["task.created"],
                    "office_id": DEMO_OFFICE_ID,
                    "delivery_mode": "sse",
                    "start_cursor": 0
                }
            }),
        ),
    )
    .await;
    assert_eq!(sub.status, StatusCode::OK);
    let sub_id = sub.json()["result"]["subscription_id"]
        .as_str()
        .unwrap()
        .to_string();

    let t1 = create_task_event(&store, &actor, "ev-t1", "Task 1").await;
    let t2 = create_task_event(&store, &actor, "ev-t2", "Task 2").await;
    let t3 = create_task_event(&store, &actor, "ev-t3", "Task 3").await;

    let poll_1 = send(
        &app,
        post_mcp(
            &token,
            json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "events/poll",
                "params": {
                    "subscription_id": sub_id,
                    "limit": 1
                }
            }),
        ),
    )
    .await;
    assert_eq!(poll_1.status, StatusCode::OK);
    let p1_events = poll_1.json()["result"]["events"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(p1_events.len(), 1);
    assert_eq!(p1_events[0]["entity_id"], json!(t1));
    assert_eq!(poll_1.json()["result"]["has_more"], json!(true));
    let cursor_1 = p1_events[0]["cursor"].as_i64().unwrap();
    let event_id_1 = p1_events[0]["event_id"].as_str().unwrap().to_string();
    assert_eq!(event_id_1.len(), 26);

    let mut sse_req = post_mcp_with_last_event_id(
        &token,
        cursor_1,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "events/stream",
            "params": {
                "subscription_id": sub_id,
                "max_events": 2
            }
        }),
    );
    sse_req
        .headers_mut()
        .insert(header::ACCEPT_ENCODING, "gzip, br".parse().unwrap());
    let sse_reply = send(&app, sse_req).await;
    assert_eq!(sse_reply.status, StatusCode::OK);
    assert!(
        sse_reply
            .headers
            .get(header::CONTENT_TYPE)
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("text/event-stream")
    );
    assert_eq!(
        sse_reply.headers.get(header::CACHE_CONTROL).unwrap(),
        "no-cache"
    );
    assert!(sse_reply.headers.get(header::CONTENT_ENCODING).is_none());
    let sse_text = sse_reply.text();
    let data_lines: Vec<Value> = sse_text
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .map(|raw| serde_json::from_str::<Value>(raw).unwrap())
        .collect();
    assert_eq!(data_lines.len(), 2);
    assert_eq!(data_lines[0]["entity_id"], json!(t2));
    assert_eq!(data_lines[1]["entity_id"], json!(t3));
    let cursor_2 = data_lines[0]["cursor"].as_i64().unwrap();
    let cursor_3 = data_lines[1]["cursor"].as_i64().unwrap();
    assert!(cursor_1 < cursor_2 && cursor_2 < cursor_3);

    let replay_poll = send(
        &app,
        post_mcp(
            &token,
            json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "events/poll",
                "params": {
                    "subscription_id": sub_id,
                    "after_cursor": 0,
                    "ack_cursor": cursor_3,
                    "limit": 10
                }
            }),
        ),
    )
    .await;
    let replayed = replay_poll.json()["result"]["events"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(replayed.len(), 3);
    assert_eq!(replayed[0]["event_id"], json!(event_id_1));
    assert_eq!(replayed[1]["event_id"], data_lines[0]["event_id"]);
    assert_eq!(replayed[2]["event_id"], data_lines[1]["event_id"]);

    let after_ack = send(
        &app,
        post_mcp(
            &token,
            json!({
                "jsonrpc": "2.0",
                "id": 5,
                "method": "events/poll",
                "params": {
                    "subscription_id": sub_id,
                    "limit": 10
                }
            }),
        ),
    )
    .await;
    assert_eq!(
        after_ack.json()["result"]["events"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
}

#[derive(Clone)]
struct CapturedWebhook {
    signature: String,
    event_id: String,
    cursor: String,
    body: String,
}

#[derive(Clone)]
struct MockWebhookState {
    status: StatusCode,
    received: Arc<Mutex<Vec<CapturedWebhook>>>,
}

async fn mock_webhook_handler(
    State(state): State<MockWebhookState>,
    headers: HeaderMap,
    body: String,
) -> StatusCode {
    state.received.lock().unwrap().push(CapturedWebhook {
        signature: headers
            .get("x-prakari-signature-256")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string(),
        event_id: headers
            .get("x-prakari-event-id")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string(),
        cursor: headers
            .get("x-prakari-cursor")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string(),
        body,
    });
    state.status
}

async fn spawn_mock_webhook(status: StatusCode) -> (String, Arc<Mutex<Vec<CapturedWebhook>>>) {
    let received = Arc::new(Mutex::new(Vec::new()));
    let state = MockWebhookState {
        status,
        received: received.clone(),
    };
    let app = Router::new()
        .route("/hook", post(mock_webhook_handler))
        .with_state(state);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://127.0.0.1:{}/hook", addr.port()), received)
}

#[tokio::test]
async fn webhook_delivery_signs_with_hmac_sha256_and_dead_letters_surface_in_exceptions() {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);

    let (ok_url, ok_received) = spawn_mock_webhook(StatusCode::OK).await;
    let (fail_url, fail_received) = spawn_mock_webhook(StatusCode::INTERNAL_SERVER_ERROR).await;

    let actor = seed_all_perms_user(&store, "webhook").await;
    let (_, token) = create_client(
        &store,
        "ev-webhook",
        "Webhook Agent",
        vec!["schedule.view", "patient.view"],
        None,
        Some(actor.clone()),
    )
    .await;

    let ok_sub = send(
        &app,
        post_mcp(
            &token,
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "events/subscribe",
                "params": {
                    "event_types": ["task.created"],
                    "office_id": DEMO_OFFICE_ID,
                    "delivery_mode": "webhook",
                    "webhook_url": ok_url,
                    "start_cursor": 0,
                    "max_attempts": 3
                }
            }),
        ),
    )
    .await;
    assert_eq!(ok_sub.status, StatusCode::OK);
    let ok_secret = ok_sub.json()["result"]["webhook_secret"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(!ok_secret.is_empty());

    let fail_sub = send(
        &app,
        post_mcp(
            &token,
            json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "events/subscribe",
                "params": {
                    "event_types": ["task.created"],
                    "office_id": DEMO_OFFICE_ID,
                    "delivery_mode": "webhook",
                    "webhook_url": fail_url,
                    "start_cursor": 0,
                    "max_attempts": 2
                }
            }),
        ),
    )
    .await;
    assert_eq!(fail_sub.status, StatusCode::OK);
    let fail_sub_id = fail_sub.json()["result"]["subscription_id"]
        .as_str()
        .unwrap()
        .to_string();

    let task_id = create_task_event(&store, &actor, "ev-hook-task", "Webhook Trigger Task").await;

    let first_pass = dispatch_pending_webhooks(&store).await.unwrap();
    assert_eq!(first_pass.attempted, 2);
    assert_eq!(first_pass.delivered, 1);
    assert_eq!(first_pass.failed, 1);
    assert_eq!(first_pass.dead_lettered, 0);

    {
        let delivered = ok_received.lock().unwrap();
        assert_eq!(delivered.len(), 1);
        let expected_sig = format!(
            "sha256={}",
            hmac_sha256_hex(&ok_secret, delivered[0].body.as_bytes())
        );
        assert_eq!(delivered[0].signature, expected_sig);
        assert_eq!(delivered[0].event_id.len(), 26);
        let payload: Value = serde_json::from_str(&delivered[0].body).unwrap();
        assert_eq!(payload["entity_id"], json!(task_id));
        assert_eq!(payload["cursor"].to_string(), delivered[0].cursor);
    }

    store
        .call(move |db| {
            db.conn()
                .execute(
                    "UPDATE mcp_event_delivery SET next_attempt_at = '2000-01-01T00:00:00.000Z' \
                     WHERE subscription_id = ?1",
                    [&fail_sub_id],
                )
                .unwrap();
        })
        .await
        .unwrap();

    let second_pass = dispatch_pending_webhooks(&store).await.unwrap();
    assert_eq!(second_pass.attempted, 1);
    assert_eq!(second_pass.delivered, 0);
    assert_eq!(second_pass.failed, 0);
    assert_eq!(second_pass.dead_lettered, 1);
    assert_eq!(fail_received.lock().unwrap().len(), 2);

    let (dead_letters, exceptions_report) = store
        .call(|db| {
            let owner = prakari::users::owner_user_id(db).unwrap().unwrap();
            let reader = Reader { user_id: &owner };
            let dead = list_mcp_dead_letters(db, &reader).unwrap();
            let exc = daily_exceptions(db, &reader, &DailyExceptionsFilter::default()).unwrap();
            (dead, exc)
        })
        .await
        .unwrap();

    assert_eq!(dead_letters.len(), 1);
    assert_eq!(dead_letters[0].attempts, 2);
    assert_eq!(dead_letters[0].last_http_status, Some(500));

    assert!(
        exceptions_report.items.iter().any(|item| {
            item.kind == ExceptionKind::IntegrationSyncFailures
                && item.summary.contains("dead-lettered MCP webhook")
        }),
        "dead-lettered MCP webhook must surface loudly in daily_exceptions"
    );
}

#[tokio::test]
async fn https_webhook_uses_tls_and_never_sends_phi_in_cleartext() {
    let store = startup::every_day_demo_store().unwrap();
    let app = router(AppState::new(store.clone(), Mode::Demo), None);

    // 1. Plaintext TCP listener pretending to sit on the target port of an https:// URL.
    //    If the dispatcher sends plaintext HTTP, this listener responds 200 OK and records the leak.
    //    If the dispatcher initiates TLS properly, it receives a TLS ClientHello (0x16 0x03) and closes.
    let raw_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let raw_addr = raw_listener.local_addr().unwrap();
    let captured_wire_bytes: Arc<Mutex<Vec<u8>>> = Arc::new(Mutex::new(Vec::new()));
    let captured_clone = captured_wire_bytes.clone();
    tokio::spawn(async move {
        if let Ok((mut stream, _)) = raw_listener.accept().await {
            let mut buf = vec![0u8; 4096];
            if let Ok(Ok(n)) =
                tokio::time::timeout(Duration::from_secs(2), stream.read(&mut buf)).await
                && n > 0
            {
                let chunk = &buf[..n];
                captured_clone.lock().unwrap().extend_from_slice(chunk);
                if chunk.starts_with(b"POST ") {
                    let _ = stream
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                        .await;
                    let _ = stream.flush().await;
                }
            }
        }
    });

    // 2. Real TLS server with a self-signed cert not in webpki roots: must be rejected during TLS verification.
    let cert = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_string()]).unwrap();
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
    let untrusted_received = Arc::new(Mutex::new(Vec::new()));
    let untrusted_app = Router::new()
        .route("/hook", post(mock_webhook_handler))
        .with_state(MockWebhookState {
            status: StatusCode::OK,
            received: untrusted_received.clone(),
        });
    let tls_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let tls_addr = tls_listener.local_addr().unwrap();
    tokio::spawn(async move {
        if let Ok((stream, _)) = tls_listener.accept().await
            && let Ok(tls_stream) = acceptor.accept(stream).await
        {
            let service = TowerToHyperService::new(untrusted_app);
            let _ = AutoConnBuilder::new(TokioExecutor::new())
                .serve_connection(TokioIo::new(tls_stream), service)
                .await;
        }
    });

    let actor = seed_all_perms_user(&store, "httpshook").await;
    let (_, token) = create_client(
        &store,
        "ev-https-webhook",
        "HTTPS Webhook Agent",
        vec!["schedule.view", "patient.view"],
        None,
        Some(actor.clone()),
    )
    .await;

    let plaintext_target_url = format!("https://127.0.0.1:{}/hook", raw_addr.port());
    let sub_plain = send(
        &app,
        post_mcp(
            &token,
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "events/subscribe",
                "params": {
                    "event_types": ["task.created"],
                    "office_id": DEMO_OFFICE_ID,
                    "delivery_mode": "webhook",
                    "webhook_url": plaintext_target_url,
                    "start_cursor": 0,
                    "max_attempts": 3
                }
            }),
        ),
    )
    .await;
    assert_eq!(sub_plain.status, StatusCode::OK);
    let plain_sub_id = sub_plain.json()["result"]["subscription_id"]
        .as_str()
        .unwrap()
        .to_string();

    let untrusted_tls_url = format!("https://127.0.0.1:{}/hook", tls_addr.port());
    let sub_untrusted = send(
        &app,
        post_mcp(
            &token,
            json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "events/subscribe",
                "params": {
                    "event_types": ["task.created"],
                    "office_id": DEMO_OFFICE_ID,
                    "delivery_mode": "webhook",
                    "webhook_url": untrusted_tls_url,
                    "start_cursor": 0,
                    "max_attempts": 3
                }
            }),
        ),
    )
    .await;
    assert_eq!(sub_untrusted.status, StatusCode::OK);
    let untrusted_sub_id = sub_untrusted.json()["result"]["subscription_id"]
        .as_str()
        .unwrap()
        .to_string();

    let (patient_id, task_id) = store
        .call(move |db| {
            let pid: String = db
                .conn()
                .query_row("SELECT id FROM patient LIMIT 1", [], |row| row.get(0))
                .unwrap();
            let created = create_staff_task(
                db,
                &CommandRequest {
                    user_id: &actor,
                    idempotency_key: "ev-https-phi-task",
                    request_hash: "ev-https-phi-task",
                },
                &NewStaffTask {
                    office_id: DEMO_OFFICE_ID,
                    patient_id: Some(&pid),
                    entity_kind: TaskEntityKind::None,
                    entity_id: None,
                    title: "HTTPS PHI Webhook Task",
                    notes: None,
                    priority: TaskPriority::Important,
                    assigned_user_id: None,
                    assigned_role_id: None,
                    due_on: None,
                },
            )
            .unwrap();
            (pid, created.task.id)
        })
        .await
        .unwrap();

    let summary = dispatch_pending_webhooks(&store).await.unwrap();
    assert_eq!(summary.attempted, 2);
    assert_eq!(
        summary.delivered, 0,
        "https:// webhook must never succeed over plaintext or untrusted TLS"
    );
    assert_eq!(summary.failed, 2);
    assert_eq!(summary.dead_lettered, 0);

    // Raw TCP listener must have received a TLS ClientHello record (0x16 0x03), never cleartext HTTP or PHI.
    let wire = captured_wire_bytes.lock().unwrap().clone();
    assert!(
        wire.len() >= 2 && wire[0] == 0x16 && wire[1] == 0x03,
        "expected TLS ClientHello record (0x16 0x03) on https:// target, got: {:?}",
        String::from_utf8_lossy(&wire)
    );
    let wire_lossy = String::from_utf8_lossy(&wire);
    assert!(
        !wire_lossy.contains("POST "),
        "plaintext HTTP request leaked on https:// target"
    );
    assert!(
        !wire_lossy.contains("x-prakari-signature-256"),
        "HMAC signature leaked in cleartext on https:// target"
    );
    assert!(
        !wire_lossy.contains(&patient_id),
        "patient_id PHI leaked in cleartext on https:// target"
    );
    assert!(
        !wire_lossy.contains(&task_id),
        "event payload leaked in cleartext on https:// target"
    );

    // Untrusted TLS server must not have received any decrypted HTTP request.
    assert!(
        untrusted_received.lock().unwrap().is_empty(),
        "untrusted self-signed HTTPS webhook server must not receive payload"
    );

    // Both delivery attempts must record TLS failure with no HTTP status.
    let (plain_err, untrusted_err) = store
        .call(move |db| {
            let plain: (Option<i64>, Option<String>) = db
                .conn()
                .query_row(
                    "SELECT last_http_status, last_error FROM mcp_event_delivery WHERE subscription_id = ?1",
                    [&plain_sub_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            let untrusted: (Option<i64>, Option<String>) = db
                .conn()
                .query_row(
                    "SELECT last_http_status, last_error FROM mcp_event_delivery WHERE subscription_id = ?1",
                    [&untrusted_sub_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            (plain, untrusted)
        })
        .await
        .unwrap();
    assert_eq!(plain_err.0, None);
    assert!(
        plain_err
            .1
            .as_deref()
            .unwrap_or("")
            .to_ascii_lowercase()
            .contains("tls"),
        "expected TLS error for plaintext listener on https://, got: {:?}",
        plain_err.1
    );
    assert_eq!(untrusted_err.0, None);
    assert!(
        untrusted_err
            .1
            .as_deref()
            .unwrap_or("")
            .to_ascii_lowercase()
            .contains("tls"),
        "expected TLS error for untrusted cert on https://, got: {:?}",
        untrusted_err.1
    );
}
