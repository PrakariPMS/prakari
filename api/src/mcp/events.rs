use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use axum::body::Body as AxumBody;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use http_body_util::Full;
use hyper::body::{Body as HttpBody, Bytes, Frame};
use hyper::{Method, Request, Uri};
use hyper_util::rt::TokioIo;
use prakari::api_clients::AuthenticatedApiClient;
use prakari::commands::Reader;
use prakari::domain_events::{DomainEventRow, DomainEventType};
use prakari::mcp_events::{
    self, DueWebhookDelivery, McpDeliveryMode, McpEventsError, NewMcpSubscription, hmac_sha256_hex,
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::mpsc;

use crate::app::AppState;
use crate::mcp::protocol::{
    CODE_DOMAIN_REFUSAL, CODE_FORBIDDEN, CODE_INTERNAL_ERROR, CODE_INVALID_PARAMS, JsonRpcResponse,
};
use crate::store::Store;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SubscribeParams {
    event_types: Vec<String>,
    #[serde(default)]
    office_id: Option<String>,
    #[serde(default)]
    delivery_mode: Option<String>,
    #[serde(default)]
    webhook_url: Option<String>,
    #[serde(default)]
    start_cursor: Option<i64>,
    #[serde(default)]
    max_attempts: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UnsubscribeParams {
    subscription_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PollParams {
    subscription_id: String,
    #[serde(default)]
    after_cursor: Option<i64>,
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default)]
    ack_cursor: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StreamParams {
    subscription_id: String,
    #[serde(default)]
    after_cursor: Option<i64>,
    #[serde(default)]
    max_events: Option<usize>,
}

pub fn handle_events_catalog(id: Value) -> JsonRpcResponse {
    let items: Vec<Value> = DomainEventType::ALL
        .into_iter()
        .map(|kind| {
            json!({
                "event_type": kind.as_str(),
                "payload_schema": event_payload_schema(kind),
                "phi_minimized": true,
            })
        })
        .collect();
    JsonRpcResponse::ok(id, json!({ "events": items }))
}

fn event_payload_schema(kind: DomainEventType) -> Value {
    let props = match kind {
        DomainEventType::AppointmentBooked => json!({
            "appointment_type_id": { "type": ["string", "null"] },
            "operatory_id": { "type": ["string", "null"] },
            "provider_id": { "type": ["string", "null"] },
            "starts_at": { "type": "string" },
            "ends_at": { "type": "string" }
        }),
        DomainEventType::AppointmentConfirmed => json!({
            "confirmation": { "type": "string" }
        }),
        DomainEventType::AppointmentArrived => json!({
            "flow": { "type": "string" }
        }),
        DomainEventType::AppointmentCancelled => json!({
            "reason_code": { "type": ["string", "null"] },
            "status": { "type": "string" }
        }),
        DomainEventType::AppointmentNoShow => json!({
            "status": { "type": "string" }
        }),
        DomainEventType::ProcedureCompleted => json!({
            "chart_id": { "type": "string" },
            "procedure_code_id": { "type": "string" },
            "service_date": { "type": "string" },
            "provider_id": { "type": "string" },
            "appointment_id": { "type": ["string", "null"] }
        }),
        DomainEventType::PlanAccepted => json!({
            "chart_id": { "type": "string" },
            "plan_item_id": { "type": "string" }
        }),
        DomainEventType::ClaimSubmitted => json!({
            "chart_id": { "type": "string" },
            "coverage_id": { "type": "string" },
            "method": { "type": "string" },
            "billed_cents": { "type": "integer" }
        }),
        DomainEventType::ClaimDenied => json!({
            "chart_id": { "type": "string" },
            "coverage_id": { "type": "string" },
            "reason_code": { "type": "string" }
        }),
        DomainEventType::ClaimAdjudicated => json!({
            "chart_id": { "type": "string" },
            "coverage_id": { "type": "string" },
            "paid_cents": { "type": "integer" },
            "patient_cents": { "type": "integer" },
            "write_off_cents": { "type": "integer" }
        }),
        DomainEventType::LabCaseOverdue => json!({
            "chart_id": { "type": "string" },
            "due_on": { "type": "string" },
            "stage": { "type": "string" }
        }),
        DomainEventType::WebSubmissionStaged => json!({
            "kind": { "type": "string" },
            "source_channel": { "type": "string" }
        }),
        DomainEventType::TaskCreated => json!({
            "linked_entity_kind": { "type": "string" },
            "linked_entity_id": { "type": ["string", "null"] },
            "priority": { "type": "string" },
            "due_on": { "type": ["string", "null"] },
            "assigned_user_id": { "type": ["string", "null"] },
            "assigned_role_id": { "type": ["string", "null"] }
        }),
        DomainEventType::TaskCompleted => json!({
            "linked_entity_kind": { "type": "string" },
            "linked_entity_id": { "type": ["string", "null"] },
            "priority": { "type": "string" }
        }),
        DomainEventType::PatientMerged => json!({
            "source_patient_id": { "type": "string" },
            "surviving_patient_id": { "type": "string" }
        }),
        DomainEventType::InboxMessageReceived => json!({
            "channel": { "type": "string" },
            "kind": { "type": "string" }
        }),
    };
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": props,
    })
}

pub async fn handle_events_subscribe(
    app: &AppState,
    id: Value,
    client: &AuthenticatedApiClient,
    params: Option<Value>,
) -> JsonRpcResponse {
    let Some(raw) = params else {
        return JsonRpcResponse::err(
            id,
            CODE_INVALID_PARAMS,
            "events/subscribe requires params.",
            "invalid_params",
        );
    };
    let parsed: SubscribeParams = match serde_json::from_value(raw) {
        Ok(p) => p,
        Err(_) => {
            return JsonRpcResponse::err(
                id,
                CODE_INVALID_PARAMS,
                "Invalid events/subscribe params.",
                "invalid_params",
            );
        }
    };
    let mut types = Vec::with_capacity(parsed.event_types.len());
    for raw_type in &parsed.event_types {
        let Some(kind) = DomainEventType::parse(raw_type) else {
            return JsonRpcResponse::err(
                id,
                CODE_INVALID_PARAMS,
                format!("Unknown event type '{raw_type}'."),
                "invalid_params",
            );
        };
        types.push(kind);
    }
    let mode = match parsed.delivery_mode.as_deref() {
        None | Some("poll") => McpDeliveryMode::Poll,
        Some(raw_mode) => match McpDeliveryMode::parse(raw_mode) {
            Some(mode) => mode,
            None => {
                return JsonRpcResponse::err(
                    id,
                    CODE_INVALID_PARAMS,
                    format!("Unknown delivery_mode '{raw_mode}'."),
                    "invalid_params",
                );
            }
        },
    };
    let client = client.clone();
    let office_id = parsed.office_id;
    let webhook_url = parsed.webhook_url;
    let start_cursor = parsed.start_cursor;
    let max_attempts = parsed.max_attempts;
    let outcome = app
        .store
        .call(move |db| {
            mcp_events::mcp_subscribe_events(
                db,
                &client,
                &NewMcpSubscription {
                    event_types: &types,
                    office_id: office_id.as_deref(),
                    delivery_mode: mode,
                    webhook_url: webhook_url.as_deref(),
                    start_cursor,
                    max_attempts,
                },
            )
        })
        .await;
    match outcome {
        Ok(Ok(created)) => JsonRpcResponse::ok(
            id,
            json!({
                "subscription_id": created.subscription.id,
                "event_types": created.subscription.event_types.iter().map(|t| t.as_str()).collect::<Vec<_>>(),
                "office_id": created.subscription.office_id,
                "delivery_mode": created.subscription.delivery_mode.as_str(),
                "webhook_url": created.subscription.webhook_url,
                "webhook_secret": created.webhook_secret,
                "last_acked_cursor": created.subscription.last_acked_cursor,
                "max_attempts": created.subscription.max_attempts,
                "active": created.subscription.active,
            }),
        ),
        Ok(Err(err)) => map_events_error(id, err),
        Err(_) => JsonRpcResponse::err(id, CODE_INTERNAL_ERROR, "Store stopped.", "internal_error"),
    }
}

pub async fn handle_events_unsubscribe(
    app: &AppState,
    id: Value,
    client: &AuthenticatedApiClient,
    params: Option<Value>,
) -> JsonRpcResponse {
    let Some(raw) = params else {
        return JsonRpcResponse::err(
            id,
            CODE_INVALID_PARAMS,
            "events/unsubscribe requires params.",
            "invalid_params",
        );
    };
    let parsed: UnsubscribeParams = match serde_json::from_value(raw) {
        Ok(p) => p,
        Err(_) => {
            return JsonRpcResponse::err(
                id,
                CODE_INVALID_PARAMS,
                "Invalid events/unsubscribe params.",
                "invalid_params",
            );
        }
    };
    let client = client.clone();
    let sub_id = parsed.subscription_id;
    let outcome = app
        .store
        .call(move |db| mcp_events::mcp_unsubscribe_events(db, &client, &sub_id))
        .await;
    match outcome {
        Ok(Ok(())) => JsonRpcResponse::ok(id, json!({ "unsubscribed": true })),
        Ok(Err(err)) => map_events_error(id, err),
        Err(_) => JsonRpcResponse::err(id, CODE_INTERNAL_ERROR, "Store stopped.", "internal_error"),
    }
}

pub async fn handle_events_list(
    app: &AppState,
    id: Value,
    client: &AuthenticatedApiClient,
) -> JsonRpcResponse {
    let client = client.clone();
    let outcome = app
        .store
        .call(move |db| {
            let reader = Reader {
                user_id: &client.acting_user_id,
            };
            mcp_events::list_mcp_subscriptions(db, &reader, &client.id)
        })
        .await;
    match outcome {
        Ok(Ok(subs)) => {
            let rows: Vec<Value> = subs
                .into_iter()
                .map(|sub| {
                    json!({
                        "subscription_id": sub.id,
                        "event_types": sub.event_types.iter().map(|t| t.as_str()).collect::<Vec<_>>(),
                        "office_id": sub.office_id,
                        "delivery_mode": sub.delivery_mode.as_str(),
                        "webhook_url": sub.webhook_url,
                        "last_acked_cursor": sub.last_acked_cursor,
                        "max_attempts": sub.max_attempts,
                        "active": sub.active,
                        "created_at": sub.created_at,
                        "unsubscribed_at": sub.unsubscribed_at,
                    })
                })
                .collect();
            JsonRpcResponse::ok(id, json!({ "subscriptions": rows }))
        }
        Ok(Err(prakari::commands::CommandError::Forbidden { permission })) => JsonRpcResponse::err(
            id,
            CODE_FORBIDDEN,
            format!("Forbidden: missing permission '{}'.", permission.as_str()),
            "forbidden",
        ),
        Ok(Err(err)) => JsonRpcResponse::err(
            id,
            CODE_INTERNAL_ERROR,
            format!("{err:?}"),
            "internal_error",
        ),
        Err(_) => JsonRpcResponse::err(id, CODE_INTERNAL_ERROR, "Store stopped.", "internal_error"),
    }
}

pub async fn handle_events_poll(
    app: &AppState,
    id: Value,
    client: &AuthenticatedApiClient,
    params: Option<Value>,
) -> JsonRpcResponse {
    let Some(raw) = params else {
        return JsonRpcResponse::err(
            id,
            CODE_INVALID_PARAMS,
            "events/poll requires params.",
            "invalid_params",
        );
    };
    let parsed: PollParams = match serde_json::from_value(raw) {
        Ok(p) => p,
        Err(_) => {
            return JsonRpcResponse::err(
                id,
                CODE_INVALID_PARAMS,
                "Invalid events/poll params.",
                "invalid_params",
            );
        }
    };
    let client = client.clone();
    let sub_id = parsed.subscription_id;
    let after_cursor = parsed.after_cursor;
    let limit = parsed.limit.unwrap_or(100);
    let ack_cursor = parsed.ack_cursor;
    let outcome = app
        .store
        .call(move |db| {
            if let Some(ack) = ack_cursor {
                let _ = mcp_events::mcp_ack_events_cursor(db, &client, &sub_id, ack);
            }
            let reader = Reader {
                user_id: &client.acting_user_id,
            };
            mcp_events::poll_subscription_events(db, &reader, &client, &sub_id, after_cursor, limit)
        })
        .await;
    match outcome {
        Ok(Ok(Some(page))) => {
            let events: Vec<Value> = page.events.into_iter().map(event_row_to_json).collect();
            JsonRpcResponse::ok(
                id,
                json!({
                    "events": events,
                    "next_cursor": page.next_cursor,
                    "has_more": page.has_more,
                }),
            )
        }
        Ok(Ok(None)) => JsonRpcResponse::err(
            id,
            CODE_DOMAIN_REFUSAL,
            "Unknown or inactive subscription.",
            "unknown_subscription",
        ),
        Ok(Err(prakari::commands::CommandError::Forbidden { permission })) => JsonRpcResponse::err(
            id,
            CODE_FORBIDDEN,
            format!("Forbidden: missing permission '{}'.", permission.as_str()),
            "forbidden",
        ),
        Ok(Err(err)) => JsonRpcResponse::err(
            id,
            CODE_INTERNAL_ERROR,
            format!("{err:?}"),
            "internal_error",
        ),
        Err(_) => JsonRpcResponse::err(id, CODE_INTERNAL_ERROR, "Store stopped.", "internal_error"),
    }
}

pub async fn handle_events_stream(
    app: &AppState,
    headers: &HeaderMap,
    client: &AuthenticatedApiClient,
    params: Option<Value>,
) -> Response {
    let Some(raw) = params else {
        return (
            StatusCode::BAD_REQUEST,
            axum::Json(JsonRpcResponse::err(
                Value::Null,
                CODE_INVALID_PARAMS,
                "events/stream requires params.",
                "invalid_params",
            )),
        )
            .into_response();
    };
    let parsed: StreamParams = match serde_json::from_value(raw) {
        Ok(p) => p,
        Err(_) => {
            return (
                StatusCode::BAD_REQUEST,
                axum::Json(JsonRpcResponse::err(
                    Value::Null,
                    CODE_INVALID_PARAMS,
                    "Invalid events/stream params.",
                    "invalid_params",
                )),
            )
                .into_response();
        }
    };
    let header_cursor = headers
        .get("last-event-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<i64>().ok());
    let initial_after = parsed.after_cursor.or(header_cursor);
    let max_events = parsed.max_events;
    let sub_id = parsed.subscription_id;
    let client = client.clone();
    let store = app.store.clone();
    let mut changes = store.subscribe_changes();

    let (tx, rx) = mpsc::channel::<Bytes>(64);
    tokio::spawn(async move {
        let mut cursor = initial_after;
        let mut sent: usize = 0;
        loop {
            let poll_client = client.clone();
            let poll_sub = sub_id.clone();
            let poll_cursor = cursor;
            let page = store
                .call(move |db| {
                    let reader = Reader {
                        user_id: &poll_client.acting_user_id,
                    };
                    mcp_events::poll_subscription_events(
                        db,
                        &reader,
                        &poll_client,
                        &poll_sub,
                        poll_cursor,
                        100,
                    )
                })
                .await;
            let Ok(Ok(Some(page))) = page else {
                break;
            };
            for row in page.events {
                cursor = Some(row.cursor);
                let data = event_row_to_json(row.clone()).to_string();
                let frame = format!(
                    "id: {}\nevent: {}\ndata: {}\n\n",
                    row.cursor,
                    row.event_type.as_str(),
                    data
                );
                if tx.send(Bytes::from(frame)).await.is_err() {
                    return;
                }
                sent += 1;
                if max_events.is_some_and(|limit| sent >= limit) {
                    return;
                }
            }
            if page.has_more {
                continue;
            }
            if max_events == Some(0) {
                return;
            }
            match tokio::time::timeout(Duration::from_secs(25), changes.recv()).await {
                Ok(Ok(_)) => {}
                Ok(Err(_)) => break,
                Err(_) => {
                    if tx
                        .send(Bytes::from_static(b"event: ping\ndata: {}\n\n"))
                        .await
                        .is_err()
                    {
                        return;
                    }
                }
            }
        }
    });

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/event-stream; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-cache")
        .body(AxumBody::new(SseChannelBody { rx }))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

struct SseChannelBody {
    rx: mpsc::Receiver<Bytes>,
}

impl HttpBody for SseChannelBody {
    type Data = Bytes;
    type Error = std::convert::Infallible;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        match self.rx.poll_recv(cx) {
            Poll::Ready(Some(chunk)) => Poll::Ready(Some(Ok(Frame::data(chunk)))),
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Pending => Poll::Pending,
        }
    }
}

fn event_row_to_json(row: DomainEventRow) -> Value {
    let payload: Value = serde_json::from_str(&row.payload_json).unwrap_or_else(|_| json!({}));
    json!({
        "cursor": row.cursor,
        "event_id": row.event_id,
        "event_type": row.event_type.as_str(),
        "entity_kind": row.entity_kind,
        "entity_id": row.entity_id,
        "office_id": row.office_id,
        "patient_id": row.patient_id,
        "command_id": row.command_id,
        "occurred_at": row.occurred_at,
        "payload": payload,
    })
}

fn map_events_error(id: Value, err: McpEventsError) -> JsonRpcResponse {
    match err {
        McpEventsError::Forbidden(perm) => JsonRpcResponse::err(
            id,
            CODE_FORBIDDEN,
            format!("Forbidden: missing permission '{}'.", perm.as_str()),
            "forbidden",
        ),
        McpEventsError::EmptyEventTypes => JsonRpcResponse::err(
            id,
            CODE_INVALID_PARAMS,
            "event_types must not be empty.",
            "invalid_params",
        ),
        McpEventsError::InvalidWebhookUrl => JsonRpcResponse::err(
            id,
            CODE_INVALID_PARAMS,
            "Invalid webhook_url for the selected delivery_mode.",
            "invalid_params",
        ),
        McpEventsError::InvalidMaxAttempts => JsonRpcResponse::err(
            id,
            CODE_INVALID_PARAMS,
            "max_attempts must be between 1 and 20.",
            "invalid_params",
        ),
        McpEventsError::InvalidCursor => JsonRpcResponse::err(
            id,
            CODE_INVALID_PARAMS,
            "Cursor must be non-negative.",
            "invalid_params",
        ),
        McpEventsError::UnknownOffice => {
            JsonRpcResponse::err(id, CODE_DOMAIN_REFUSAL, "Unknown office.", "unknown_office")
        }
        McpEventsError::UnknownSubscription => JsonRpcResponse::err(
            id,
            CODE_DOMAIN_REFUSAL,
            "Unknown subscription.",
            "unknown_subscription",
        ),
        McpEventsError::Database(db_err) => JsonRpcResponse::err(
            id,
            CODE_INTERNAL_ERROR,
            format!("Database error: {db_err}"),
            "internal_error",
        ),
    }
}

pub struct WebhookDispatchSummary {
    pub attempted: usize,
    pub delivered: usize,
    pub failed: usize,
    pub dead_lettered: usize,
}

pub async fn dispatch_pending_webhooks(store: &Store) -> Result<WebhookDispatchSummary, String> {
    let due = store
        .call(mcp_events::mcp_enqueue_webhook_deliveries)
        .await
        .map_err(|_| "store stopped".to_string())?
        .map_err(|err| format!("enqueue failed: {err}"))?;

    let mut summary = WebhookDispatchSummary {
        attempted: 0,
        delivered: 0,
        failed: 0,
        dead_lettered: 0,
    };
    for delivery in due {
        summary.attempted += 1;
        let (http_status, err_msg) = post_webhook_http(&delivery).await;
        let delivery_id = delivery.delivery_id.clone();
        let next_state = store
            .call(move |db| {
                mcp_events::mcp_record_webhook_attempt(
                    db,
                    &delivery_id,
                    http_status,
                    err_msg.as_deref(),
                )
            })
            .await
            .map_err(|_| "store stopped".to_string())?
            .map_err(|err| format!("record attempt failed: {err}"))?;
        match next_state {
            prakari::mcp_delivery_lifecycle::McpDeliveryState::Delivered => summary.delivered += 1,
            prakari::mcp_delivery_lifecycle::McpDeliveryState::Failed => summary.failed += 1,
            prakari::mcp_delivery_lifecycle::McpDeliveryState::DeadLetter => {
                summary.dead_lettered += 1
            }
            prakari::mcp_delivery_lifecycle::McpDeliveryState::Pending => {}
        }
    }
    Ok(summary)
}

async fn post_webhook_http(delivery: &DueWebhookDelivery) -> (Option<i64>, Option<String>) {
    let payload_obj: Value =
        serde_json::from_str(&delivery.payload_json).unwrap_or_else(|_| json!({}));
    let body = json!({
        "cursor": delivery.event_cursor,
        "event_id": delivery.event_id,
        "event_type": delivery.event_type.as_str(),
        "entity_kind": delivery.entity_kind,
        "entity_id": delivery.entity_id,
        "office_id": delivery.office_id,
        "patient_id": delivery.patient_id,
        "occurred_at": delivery.occurred_at,
        "payload": payload_obj,
    })
    .to_string();
    let signature = format!(
        "sha256={}",
        hmac_sha256_hex(&delivery.webhook_secret, body.as_bytes())
    );
    let uri: Uri = match delivery.webhook_url.parse() {
        Ok(u) => u,
        Err(err) => return (None, Some(format!("invalid webhook url: {err}"))),
    };
    let Some(host) = uri.host() else {
        return (None, Some("webhook url missing host".to_string()));
    };
    let port = uri.port_u16().unwrap_or(80);
    let path_and_query = uri.path_and_query().map(|pq| pq.as_str()).unwrap_or("/");
    let connect =
        tokio::time::timeout(Duration::from_secs(5), TcpStream::connect((host, port))).await;
    let stream = match connect {
        Ok(Ok(s)) => s,
        Ok(Err(err)) => return (None, Some(format!("connect error: {err}"))),
        Err(_) => return (None, Some("connect timeout".to_string())),
    };
    let io = TokioIo::new(stream);
    let (mut sender, conn) = match hyper::client::conn::http1::handshake(io).await {
        Ok(pair) => pair,
        Err(err) => return (None, Some(format!("http handshake failed: {err}"))),
    };
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let host_header = match uri.port_u16() {
        Some(p) => format!("{host}:{p}"),
        None => host.to_string(),
    };
    let req = match Request::builder()
        .method(Method::POST)
        .uri(path_and_query)
        .header(header::HOST, host_header)
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-prakari-event-id", &delivery.event_id)
        .header("x-prakari-cursor", delivery.event_cursor.to_string())
        .header("x-prakari-signature-256", signature)
        .body(Full::new(Bytes::from(body.into_bytes())))
    {
        Ok(r) => r,
        Err(err) => return (None, Some(format!("request build failed: {err}"))),
    };
    let sent = tokio::time::timeout(Duration::from_secs(10), sender.send_request(req)).await;
    match sent {
        Ok(Ok(resp)) => {
            let status = i64::from(resp.status().as_u16());
            if (200..300).contains(&status) {
                (Some(status), None)
            } else {
                (
                    Some(status),
                    Some(format!("webhook returned HTTP {status}")),
                )
            }
        }
        Ok(Err(err)) => (None, Some(format!("webhook request error: {err}"))),
        Err(_) => (None, Some("webhook response timeout".to_string())),
    }
}
