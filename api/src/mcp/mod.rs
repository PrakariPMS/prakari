pub mod auth;
pub mod events;
pub mod protocol;
pub mod stdio;
pub mod tools;
pub mod workflow_tools;

use axum::Json;
use axum::extract::State;
use axum::extract::rejection::JsonRejection;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use prakari::api_clients::AuthenticatedApiClient;
use prakari::db::DbError;
use serde_json::{Value, json};

use crate::app::AppState;
use crate::mcp::auth::{authenticate_mcp, caller_holds_all, log_mcp_call};
use crate::mcp::protocol::{
    CODE_FORBIDDEN, CODE_INTERNAL_ERROR, CODE_INVALID_PARAMS, CODE_INVALID_REQUEST,
    CODE_METHOD_NOT_FOUND, InitializeParams, JSONRPC_VERSION, JsonRpcRequest, JsonRpcResponse,
    MCP_PROTOCOL_VERSION, McpToolSpec, ToolsCallParams, tool_result_json,
};
use crate::mcp::tools::{execute_tool, registered_tools};

const MCP_PATH: &str = "/mcp";
const SERVER_NAME: &str = "prakari-mcp";
const SERVER_VERSION: &str = "1.0.0";

pub(crate) async fn handle_mcp(
    State(app): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<JsonRpcRequest>, JsonRejection>,
) -> Response {
    let client = match authenticate_mcp(&app, &headers, "POST", MCP_PATH).await {
        Ok(client) => client,
        Err(response) => return *response,
    };
    let Json(req) = match body {
        Ok(parsed) => parsed,
        Err(_) => {
            log_mcp_call(&app, client.id.clone(), "POST", MCP_PATH, 400).await;
            return (
                StatusCode::BAD_REQUEST,
                Json(JsonRpcResponse::err(
                    Value::Null,
                    CODE_INVALID_REQUEST,
                    "Invalid JSON-RPC request body.",
                    "invalid_request",
                )),
            )
                .into_response();
        }
    };
    if req.jsonrpc != JSONRPC_VERSION {
        log_mcp_call(&app, client.id.clone(), "POST", MCP_PATH, 400).await;
        return (
            StatusCode::BAD_REQUEST,
            Json(JsonRpcResponse::err(
                req.id.unwrap_or(Value::Null),
                CODE_INVALID_REQUEST,
                "jsonrpc must be '2.0'.",
                "invalid_request",
            )),
        )
            .into_response();
    }
    if req.method == "notifications/initialized" && req.id.is_none() {
        log_mcp_call(&app, client.id.clone(), "POST", MCP_PATH, 202).await;
        return StatusCode::ACCEPTED.into_response();
    }
    if req.method == "events/stream" {
        log_mcp_call(&app, client.id.clone(), "POST", MCP_PATH, 200).await;
        return events::handle_events_stream(&app, &headers, &client, req.params).await;
    }
    let id = req.id.unwrap_or(Value::Null);
    let response = match req.method.as_str() {
        "initialize" => handle_initialize(id, req.params),
        "ping" => JsonRpcResponse::ok(id, json!({})),
        "tools/list" => handle_tools_list(&app, id, &client).await,
        "tools/call" => handle_tools_call(&app, id, &client, req.params).await,
        "events/catalog" => events::handle_events_catalog(id),
        "events/subscribe" => events::handle_events_subscribe(&app, id, &client, req.params).await,
        "events/unsubscribe" => {
            events::handle_events_unsubscribe(&app, id, &client, req.params).await
        }
        "events/list" => events::handle_events_list(&app, id, &client).await,
        "events/poll" => events::handle_events_poll(&app, id, &client, req.params).await,
        _ => JsonRpcResponse::err(
            id,
            CODE_METHOD_NOT_FOUND,
            format!("Unknown MCP method '{}'.", req.method),
            "method_not_found",
        ),
    };
    let http_status = if response
        .error
        .as_ref()
        .is_some_and(|err| err.code == CODE_FORBIDDEN)
    {
        403
    } else {
        200
    };
    log_mcp_call(&app, client.id.clone(), "POST", MCP_PATH, http_status).await;
    (StatusCode::OK, Json(response)).into_response()
}

fn handle_initialize(id: Value, params: Option<Value>) -> JsonRpcResponse {
    if let Some(raw) = params
        && serde_json::from_value::<InitializeParams>(raw).is_err()
    {
        return JsonRpcResponse::err(
            id,
            CODE_INVALID_PARAMS,
            "Invalid initialize params.",
            "invalid_params",
        );
    }
    JsonRpcResponse::ok(
        id,
        json!({
            "protocolVersion": MCP_PROTOCOL_VERSION,
            "capabilities": {
                "tools": {
                    "listChanged": false
                },
                "events": {
                    "modes": ["poll", "sse", "webhook"],
                    "cursorResumption": true
                }
            },
            "serverInfo": {
                "name": SERVER_NAME,
                "version": SERVER_VERSION
            }
        }),
    )
}

async fn handle_tools_list(
    app: &AppState,
    id: Value,
    client: &AuthenticatedApiClient,
) -> JsonRpcResponse {
    let client = client.clone();
    let outcome = app
        .store
        .call(move |db| -> Result<Vec<McpToolSpec>, DbError> {
            let mut permitted = Vec::new();
            for tool in registered_tools() {
                if client.sandbox && tool.writes {
                    continue;
                }
                if caller_holds_all(db, &client, tool.required, None)? {
                    permitted.push(tool.spec);
                }
            }
            Ok(permitted)
        })
        .await;
    match outcome {
        Ok(Ok(tools)) => JsonRpcResponse::ok(id, json!({ "tools": tools })),
        Ok(Err(err)) => JsonRpcResponse::err(
            id,
            CODE_INTERNAL_ERROR,
            format!("Database error: {err}"),
            "internal_error",
        ),
        Err(_) => JsonRpcResponse::err(id, CODE_INTERNAL_ERROR, "Store stopped.", "internal_error"),
    }
}

async fn handle_tools_call(
    app: &AppState,
    id: Value,
    client: &AuthenticatedApiClient,
    params: Option<Value>,
) -> JsonRpcResponse {
    let Some(raw_params) = params else {
        return JsonRpcResponse::err(
            id,
            CODE_INVALID_PARAMS,
            "tools/call requires params.",
            "invalid_params",
        );
    };
    let call_params: ToolsCallParams = match serde_json::from_value(raw_params) {
        Ok(parsed) => parsed,
        Err(_) => {
            return JsonRpcResponse::err(
                id,
                CODE_INVALID_PARAMS,
                "Invalid tools/call params.",
                "invalid_params",
            );
        }
    };
    let client = client.clone();
    let tool_name = call_params.name;
    let arguments = call_params.arguments;
    let outcome = app
        .store
        .call(move |db| execute_tool(db, &client, &tool_name, arguments))
        .await;
    match outcome {
        Ok(Ok(payload)) => JsonRpcResponse::ok(id, tool_result_json(&payload)),
        Ok(Err(tool_err)) => tool_err.into_response(id),
        Err(_) => JsonRpcResponse::err(id, CODE_INTERNAL_ERROR, "Store stopped.", "internal_error"),
    }
}
