pub mod auth;
pub mod protocol;
pub mod stdio;

use axum::Json;
use axum::extract::State;
use axum::extract::rejection::JsonRejection;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use prakari::api_clients::AuthenticatedApiClient;
use prakari::commands::{CommandError, Reader};
use prakari::db::{Db, DbError};
use prakari::exceptions::{self, DailyExceptionsFilter, ExceptionKind, ExceptionSeverity};
use prakari::permissions::Permission;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::app::AppState;
use crate::mcp::auth::{authenticate_mcp, caller_holds_all, log_mcp_call};
use crate::mcp::protocol::{
    CODE_DOMAIN_REFUSAL, CODE_FORBIDDEN, CODE_INTERNAL_ERROR, CODE_INVALID_PARAMS,
    CODE_INVALID_REQUEST, CODE_METHOD_NOT_FOUND, InitializeParams, JSONRPC_VERSION, JsonRpcRequest,
    JsonRpcResponse, MCP_PROTOCOL_VERSION, McpToolAnnotations, McpToolSpec, ToolsCallParams,
    tool_result_json,
};

const MCP_PATH: &str = "/mcp";
const SERVER_NAME: &str = "prakari-mcp";
const SERVER_VERSION: &str = "1.0.0";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListDailyExceptionsArgs {
    #[serde(default)]
    office_id: Option<String>,
    #[serde(default)]
    severity: Option<String>,
    #[serde(default)]
    kind: Option<String>,
}

struct RegisteredTool {
    spec: McpToolSpec,
    required: &'static [Permission],
    writes: bool,
}

fn registered_tools() -> Vec<RegisteredTool> {
    vec![RegisteredTool {
        spec: McpToolSpec {
            name: "list_daily_exceptions",
            description: "List active daily operational exceptions scoped by office and caller permissions.",
            input_schema: json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "office_id": { "type": "string" },
                    "severity": { "type": "string", "enum": ["fyi", "important", "urgent"] },
                    "kind": { "type": "string" }
                }
            }),
            annotations: McpToolAnnotations {
                read_only_hint: true,
                destructive_hint: false,
                idempotent_hint: true,
            },
        },
        required: &[Permission::ScheduleView],
        writes: false,
    }]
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
    if req.method == "notifications/initialized" && req.id.is_none() {
        log_mcp_call(&app, client.id.clone(), "POST", MCP_PATH, 202).await;
        return StatusCode::ACCEPTED.into_response();
    }
    let id = req.id.unwrap_or(Value::Null);
    let response = match req.method.as_str() {
        "initialize" => handle_initialize(id, req.params),
        "ping" => JsonRpcResponse::ok(id, json!({})),
        "tools/list" => handle_tools_list(&app, id, &client).await,
        "tools/call" => handle_tools_call(&app, id, &client, req.params).await,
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

pub enum ToolCallError {
    InvalidParams(String),
    Forbidden(String),
    DomainRefusal { code: &'static str, message: String },
    Internal(String),
}

impl ToolCallError {
    fn into_response(self, id: Value) -> JsonRpcResponse {
        match self {
            Self::InvalidParams(message) => {
                JsonRpcResponse::err(id, CODE_INVALID_PARAMS, message, "invalid_params")
            }
            Self::Forbidden(message) => {
                JsonRpcResponse::err(id, CODE_FORBIDDEN, message, "forbidden")
            }
            Self::DomainRefusal { code, message } => {
                JsonRpcResponse::err(id, CODE_DOMAIN_REFUSAL, message, code)
            }
            Self::Internal(message) => {
                JsonRpcResponse::err(id, CODE_INTERNAL_ERROR, message, "internal_error")
            }
        }
    }
}

fn execute_tool(
    db: &Db,
    client: &AuthenticatedApiClient,
    tool_name: &str,
    arguments: Value,
) -> Result<Value, ToolCallError> {
    match tool_name {
        "list_daily_exceptions" => run_list_daily_exceptions(db, client, arguments),
        _ => Err(ToolCallError::InvalidParams(format!(
            "Unknown MCP tool '{tool_name}'."
        ))),
    }
}

fn run_list_daily_exceptions(
    db: &Db,
    client: &AuthenticatedApiClient,
    arguments: Value,
) -> Result<Value, ToolCallError> {
    let args_value = if arguments.is_null() {
        json!({})
    } else {
        arguments
    };
    let args: ListDailyExceptionsArgs = serde_json::from_value(args_value).map_err(|_| {
        ToolCallError::InvalidParams("Invalid arguments for list_daily_exceptions.".to_string())
    })?;
    let target_office = args.office_id.as_deref().or(client.office_id.as_deref());
    let allowed = caller_holds_all(db, client, &[Permission::ScheduleView], target_office)
        .map_err(|err| ToolCallError::Internal(err.to_string()))?;
    if !allowed {
        return Err(ToolCallError::Forbidden(
            "Caller lacks schedule.view permission for the requested scope.".to_string(),
        ));
    }
    let severity =
        match args.severity.as_deref() {
            None => None,
            Some(raw) => Some(ExceptionSeverity::parse(raw).ok_or_else(|| {
                ToolCallError::InvalidParams(format!("Invalid severity '{raw}'."))
            })?),
        };
    let kind = match args.kind.as_deref() {
        None => None,
        Some(raw) => Some(
            ExceptionKind::parse(raw)
                .ok_or_else(|| ToolCallError::InvalidParams(format!("Invalid kind '{raw}'.")))?,
        ),
    };
    let reader = Reader {
        user_id: &client.acting_user_id,
    };
    let filter = DailyExceptionsFilter {
        office_id: target_office,
        severity,
        kind,
    };
    let feed = exceptions::daily_exceptions(db, &reader, &filter).map_err(map_command_error)?;
    let total = feed.fyi_count + feed.important_count + feed.urgent_count;
    let items: Vec<Value> = feed
        .items
        .into_iter()
        .map(|item| {
            json!({
                "kind": item.kind.as_str(),
                "severity": item.severity.as_str(),
                "office_id": item.office_id,
                "patient_id": item.patient_id,
                "target_kind": item.target_kind.as_str(),
                "target_id": item.target_id,
                "summary": item.summary,
                "age_days": item.age_days,
            })
        })
        .collect();
    Ok(json!({
        "counts": {
            "fyi": feed.fyi_count,
            "important": feed.important_count,
            "urgent": feed.urgent_count,
            "total": total,
        },
        "items": items,
    }))
}

fn map_command_error(err: CommandError) -> ToolCallError {
    match err {
        CommandError::Forbidden { permission } => ToolCallError::Forbidden(format!(
            "Forbidden: missing permission '{}'.",
            permission.as_str()
        )),
        CommandError::SystemUser | CommandError::UnknownUser | CommandError::Deactivated => {
            ToolCallError::Forbidden("Acting user is unavailable.".to_string())
        }
        other => ToolCallError::DomainRefusal {
            code: "domain_refusal",
            message: format!("{other:?}"),
        },
    }
}
