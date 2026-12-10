pub mod auth;
pub mod events;
pub mod practice_tools;
pub mod prompts;
pub mod protocol;
pub mod resources;
pub mod session;
pub mod stdio;
pub mod tools;
pub mod workflow_tools;

use axum::Json;
use axum::extract::State;
use axum::extract::rejection::JsonRejection;
use axum::http::header::HeaderName;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use prakari::api_clients::AuthenticatedApiClient;
use prakari::db::DbError;
use serde_json::{Value, json};

use crate::app::AppState;
use crate::mcp::auth::{authenticate_mcp, log_mcp_call};
use crate::mcp::protocol::{
    CODE_FORBIDDEN, CODE_INTERNAL_ERROR, CODE_INVALID_PARAMS, CODE_INVALID_REQUEST,
    CODE_METHOD_NOT_FOUND, InitializeParams, JSONRPC_VERSION, JsonRpcRequest, JsonRpcResponse,
    McpToolSpec, PromptsGetParams, ResourcesReadParams, ToolsCallParams,
    negotiate_protocol_version, tool_result_json,
};
use crate::mcp::session::{
    MCP_SESSION_ID_HEADER, McpSessionContext, McpSessionError, PhiDisclosureMode,
};
use crate::mcp::tools::{execute_tool_async, is_tool_visible, registered_tools};

const MCP_PATH: &str = "/mcp";
const SERVER_NAME: &str = "prakari-mcp";
const SERVER_VERSION: &str = "1.0.0";
const SERVER_INSTRUCTIONS: &str = "\
Prakari is an offline-first dental practice management system. Follow these rules when answering practice questions:\n\
- Patient data is HIPAA-sanitized by default in every session (initials only such as \"J. S.\", birth year only, masked chart numbers, redacted contact/address details, and withheld clinical note bodies).\n\
- NEVER call set_session_phi_mode on your own initiative. Only call set_session_phi_mode (with mode \"first_last_initial\" or \"full\", confirmed_by_doctor: true, and a clear reason) when the doctor or clinician explicitly asks to unmask patient names or PHI for the current session.\n\
- Monetary amounts in fields ending with _cents are integer US cents; divide by 100 and format as dollars (e.g., 12500 -> $125.00). Basis points (_bp) are hundredths of a percent (e.g., 9550 -> 95.5%).\n\
- Never guess ULIDs. Call get_practice_overview first to resolve office, provider, operatory, and appointment type IDs, and search_patients to resolve patient or chart IDs.\n\
- Insurance figures carry a basis kind: Estimate (projected from plan terms), From EOB (adjudicated payer amount), or Unknown (missing plan terms). Always distinguish estimates from adjudicated amounts.\n\
- Dates distinguish building day (the office's local timezone date, used for schedules, day sheets, and posted money) from practice day (the practice timezone date, used for period close and multi-office reports).\n\
- Honor read-only and PHI boundaries: when a field or section is omitted, masked, or marked withheld or phi_redacted, state that access is restricted rather than assuming zero or empty.";

fn header_session_id(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(MCP_SESSION_ID_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty())
}

pub(crate) async fn handle_mcp_delete(State(app): State<AppState>, headers: HeaderMap) -> Response {
    let client = match authenticate_mcp(&app, &headers, "DELETE", MCP_PATH).await {
        Ok(client) => client,
        Err(response) => return *response,
    };
    if let Some(session_id) = header_session_id(&headers)
        && let Err(McpSessionError::ClientMismatch) =
            app.mcp_sessions.delete_session(session_id, &client.id)
    {
        log_mcp_call(&app, client.id, "DELETE", MCP_PATH, 403).await;
        return (StatusCode::FORBIDDEN, Json(json!({ "error": "forbidden" }))).into_response();
    }
    log_mcp_call(&app, client.id, "DELETE", MCP_PATH, 204).await;
    StatusCode::NO_CONTENT.into_response()
}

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
    if req.method == "initialize" {
        let id = req.id.unwrap_or(Value::Null);
        let response = handle_initialize(id, req.params);
        if response.error.is_some() {
            log_mcp_call(&app, client.id.clone(), "POST", MCP_PATH, 200).await;
            return (StatusCode::OK, Json(response)).into_response();
        }
        let session_id = app.mcp_sessions.create_session(&client.id);
        log_mcp_call(&app, client.id.clone(), "POST", MCP_PATH, 200).await;
        let mut http_resp = (StatusCode::OK, Json(response)).into_response();
        if let Ok(header_val) = HeaderValue::from_str(&session_id) {
            http_resp
                .headers_mut()
                .insert(HeaderName::from_static(MCP_SESSION_ID_HEADER), header_val);
        }
        return http_resp;
    }

    let session_ctx = if let Some(sid) = header_session_id(&headers) {
        match app.mcp_sessions.get_mode(sid, &client.id) {
            Ok(mode) => McpSessionContext {
                store: app.mcp_sessions.clone(),
                session_id: Some(sid.to_string()),
                mode,
            },
            Err(McpSessionError::ClientMismatch) => {
                log_mcp_call(&app, client.id.clone(), "POST", MCP_PATH, 403).await;
                let id = req.id.unwrap_or(Value::Null);
                return (
                    StatusCode::OK,
                    Json(JsonRpcResponse::err(
                        id,
                        CODE_FORBIDDEN,
                        "MCP session does not belong to this API client.",
                        "forbidden",
                    )),
                )
                    .into_response();
            }
            Err(McpSessionError::SessionNotFound | McpSessionError::SessionRequired) => {
                McpSessionContext {
                    store: app.mcp_sessions.clone(),
                    session_id: None,
                    mode: PhiDisclosureMode::Sanitized,
                }
            }
        }
    } else {
        McpSessionContext {
            store: app.mcp_sessions.clone(),
            session_id: None,
            mode: PhiDisclosureMode::Sanitized,
        }
    };

    if req.method.starts_with("notifications/") && req.id.is_none() {
        log_mcp_call(&app, client.id.clone(), "POST", MCP_PATH, 202).await;
        return StatusCode::ACCEPTED.into_response();
    }
    if req.method == "events/stream" {
        log_mcp_call(&app, client.id.clone(), "POST", MCP_PATH, 200).await;
        return events::handle_events_stream(&app, &headers, &client, req.params).await;
    }
    let id = req.id.unwrap_or(Value::Null);
    let response = match req.method.as_str() {
        "ping" => JsonRpcResponse::ok(id, json!({})),
        "tools/list" => handle_tools_list(&app, id, &client).await,
        "tools/call" => handle_tools_call(&app, id, &client, session_ctx, req.params).await,
        "prompts/list" => handle_prompts_list(&app, id, &client).await,
        "prompts/get" => handle_prompts_get(&app, id, &client, req.params).await,
        "resources/list" => handle_resources_list(&app, id, &client).await,
        "resources/templates/list" => JsonRpcResponse::ok(id, json!({ "resourceTemplates": [] })),
        "resources/read" => handle_resources_read(&app, id, &client, req.params).await,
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
    let requested_version = match params {
        Some(raw) => match serde_json::from_value::<InitializeParams>(raw) {
            Ok(parsed) => parsed.protocol_version,
            Err(_) => {
                return JsonRpcResponse::err(
                    id,
                    CODE_INVALID_PARAMS,
                    "Invalid initialize params.",
                    "invalid_params",
                );
            }
        },
        None => None,
    };
    let negotiated = negotiate_protocol_version(requested_version.as_deref());
    JsonRpcResponse::ok(
        id,
        json!({
            "protocolVersion": negotiated,
            "capabilities": {
                "tools": {
                    "listChanged": false
                },
                "prompts": {
                    "listChanged": false
                },
                "resources": {
                    "subscribe": false,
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
            },
            "instructions": SERVER_INSTRUCTIONS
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
                if is_tool_visible(db, &client, &tool)? {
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
    session: McpSessionContext,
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
    match execute_tool_async(
        &app.store,
        client.clone(),
        session,
        call_params.name,
        call_params.arguments,
    )
    .await
    {
        Ok(payload) => JsonRpcResponse::ok(id, tool_result_json(&payload)),
        Err(tool_err) => tool_err.into_response(id),
    }
}

async fn handle_prompts_list(
    app: &AppState,
    id: Value,
    client: &AuthenticatedApiClient,
) -> JsonRpcResponse {
    let client = client.clone();
    let outcome = app
        .store
        .call(move |db| prompts::list_prompts(db, &client))
        .await;
    match outcome {
        Ok(Ok(list)) => JsonRpcResponse::ok(id, json!({ "prompts": list })),
        Ok(Err(err)) => JsonRpcResponse::err(
            id,
            CODE_INTERNAL_ERROR,
            format!("Database error: {err}"),
            "internal_error",
        ),
        Err(_) => JsonRpcResponse::err(id, CODE_INTERNAL_ERROR, "Store stopped.", "internal_error"),
    }
}

async fn handle_prompts_get(
    app: &AppState,
    id: Value,
    client: &AuthenticatedApiClient,
    params: Option<Value>,
) -> JsonRpcResponse {
    let Some(raw) = params else {
        return JsonRpcResponse::err(
            id,
            CODE_INVALID_PARAMS,
            "prompts/get requires params.",
            "invalid_params",
        );
    };
    let parsed: PromptsGetParams = match serde_json::from_value(raw) {
        Ok(p) => p,
        Err(_) => {
            return JsonRpcResponse::err(
                id,
                CODE_INVALID_PARAMS,
                "Invalid prompts/get params.",
                "invalid_params",
            );
        }
    };
    let client = client.clone();
    let name = parsed.name;
    let arguments = parsed.arguments.unwrap_or_default();
    let outcome = app
        .store
        .call(move |db| prompts::get_prompt(db, &client, &name, &arguments))
        .await;
    match outcome {
        Ok(Ok(result)) => match serde_json::to_value(result) {
            Ok(value) => JsonRpcResponse::ok(id, value),
            Err(err) => JsonRpcResponse::err(
                id,
                CODE_INTERNAL_ERROR,
                format!("Serialization error: {err}"),
                "internal_error",
            ),
        },
        Ok(Err(tool_err)) => tool_err.into_response(id),
        Err(_) => JsonRpcResponse::err(id, CODE_INTERNAL_ERROR, "Store stopped.", "internal_error"),
    }
}

async fn handle_resources_list(
    app: &AppState,
    id: Value,
    client: &AuthenticatedApiClient,
) -> JsonRpcResponse {
    let client = client.clone();
    let outcome = app
        .store
        .call(move |db| resources::list_resources(db, &client))
        .await;
    match outcome {
        Ok(Ok(list)) => JsonRpcResponse::ok(id, json!({ "resources": list })),
        Ok(Err(err)) => JsonRpcResponse::err(
            id,
            CODE_INTERNAL_ERROR,
            format!("Database error: {err}"),
            "internal_error",
        ),
        Err(_) => JsonRpcResponse::err(id, CODE_INTERNAL_ERROR, "Store stopped.", "internal_error"),
    }
}

async fn handle_resources_read(
    app: &AppState,
    id: Value,
    client: &AuthenticatedApiClient,
    params: Option<Value>,
) -> JsonRpcResponse {
    let Some(raw) = params else {
        return JsonRpcResponse::err(
            id,
            CODE_INVALID_PARAMS,
            "resources/read requires params.",
            "invalid_params",
        );
    };
    let parsed: ResourcesReadParams = match serde_json::from_value(raw) {
        Ok(p) => p,
        Err(_) => {
            return JsonRpcResponse::err(
                id,
                CODE_INVALID_PARAMS,
                "Invalid resources/read params.",
                "invalid_params",
            );
        }
    };
    match resources::read_resource(&app.store, client.clone(), parsed.uri).await {
        Ok(result) => match serde_json::to_value(result) {
            Ok(value) => JsonRpcResponse::ok(id, value),
            Err(err) => JsonRpcResponse::err(
                id,
                CODE_INTERNAL_ERROR,
                format!("Serialization error: {err}"),
                "internal_error",
            ),
        },
        Err(tool_err) => tool_err.into_response(id),
    }
}
