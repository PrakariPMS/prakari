use prakari::adjustments::{self, NewPatientAdjustment};
use prakari::analytics::{self, ScorecardRequest};
use prakari::api_clients::AuthenticatedApiClient;
use prakari::chart_summary;
use prakari::claims;
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::dates::{SqlDate, date_text, local_datetime_text, parse_date};
use prakari::day_book::DayBookError;
use prakari::db::{Db, DbError};
use prakari::estimates;
use prakari::exceptions::{self, DailyExceptionsFilter, ExceptionKind, ExceptionSeverity};
use prakari::lists;
use prakari::local_time::{LocalRange, ZoneError};
use prakari::messaging::{self, MessagingChannel, MessagingPurpose, NewPatientMessage};
use prakari::outreach::{self, ContactOutcome, ContactPurpose};
use prakari::patients;
use prakari::permissions::Permission;
use prakari::reports::catalog;
use prakari::reports::model::{Cell, PeriodName, ReportError, ReportRequest};
use prakari::schedule::{
    self, BookingError, BookingOpeningsQuery, ExamDentistChoice, NewAppointment, ProviderChoice,
    ResourceSegment,
};
use prakari::sha256::sha256_hex;
use prakari::tasks::{self, NewStaffTask, TaskEntityKind, TaskPriority};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::mcp::auth::{caller_holds_all, caller_holds_any};
use crate::mcp::practice_tools;
use crate::mcp::protocol::{
    CODE_CONFLICT, CODE_DOMAIN_REFUSAL, CODE_FORBIDDEN, CODE_INTERNAL_ERROR, CODE_INVALID_PARAMS,
    JsonRpcResponse, McpToolAnnotations, McpToolSpec,
};
use crate::mcp::session::{
    McpSessionContext, PhiDisclosureMode, attach_phi_metadata, format_name_for_mode,
    mask_birth_date, mask_chart_number, mask_identifier, sanitize_phi_value,
};
use crate::payload::{MorningHuddlePayload, PracticeScorecardPayload};
use crate::store::Store;

pub struct RegisteredTool {
    pub spec: McpToolSpec,
    pub required: &'static [Permission],
    pub writes: bool,
}

pub enum ToolCallError {
    InvalidParams(String),
    Forbidden(String),
    SandboxBlocked,
    Conflict { code: &'static str, message: String },
    DomainRefusal { code: &'static str, message: String },
    Internal(String),
}

impl ToolCallError {
    pub fn into_response(self, id: Value) -> JsonRpcResponse {
        match self {
            Self::InvalidParams(message) => {
                JsonRpcResponse::err(id, CODE_INVALID_PARAMS, message, "invalid_params")
            }
            Self::Forbidden(message) => {
                JsonRpcResponse::err(id, CODE_FORBIDDEN, message, "forbidden")
            }
            Self::SandboxBlocked => JsonRpcResponse::err(
                id,
                CODE_FORBIDDEN,
                "Sandbox tokens cannot execute mutating tools.",
                "sandbox_write_blocked",
            ),
            Self::Conflict { code, message } => {
                JsonRpcResponse::err(id, CODE_CONFLICT, message, code)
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

pub(crate) fn read_annotations() -> McpToolAnnotations {
    McpToolAnnotations {
        read_only_hint: true,
        destructive_hint: false,
        idempotent_hint: true,
        open_world_hint: false,
    }
}

pub(crate) fn write_annotations() -> McpToolAnnotations {
    McpToolAnnotations {
        read_only_hint: false,
        destructive_hint: false,
        idempotent_hint: true,
        open_world_hint: false,
    }
}

pub fn is_tool_visible(
    db: &Db,
    client: &AuthenticatedApiClient,
    tool: &RegisteredTool,
) -> Result<bool, DbError> {
    if client.sandbox && tool.writes {
        return Ok(false);
    }
    if !tool.required.is_empty() && !caller_holds_all(db, client, tool.required, None)? {
        return Ok(false);
    }
    let any_perms = practice_tools::practice_tool_any_permissions(tool.spec.name);
    Ok(any_perms.is_empty() || caller_holds_any(db, client, any_perms, None)?)
}

pub fn registered_tools() -> Vec<RegisteredTool> {
    let mut tools = vec![
        RegisteredTool {
            spec: McpToolSpec {
                name: "find_recall_candidates",
                description: "List due recall candidates within the caller's permitted offices.",
                input_schema: json!({
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "limit": { "type": "integer", "minimum": 1, "maximum": 200 }
                    }
                }),
                annotations: read_annotations(),
            },
            required: &[Permission::ScheduleView],
            writes: false,
        },
        RegisteredTool {
            spec: McpToolSpec {
                name: "find_unscheduled_treatment",
                description: "List patients with open accepted unscheduled treatment plan items, with optional provider, procedure code, and age filters. Patient names are redacted without patient.view.",
                input_schema: json!({
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "office_id": { "type": "string" },
                        "provider_id": { "type": "string" },
                        "procedure_code_id": { "type": "string" },
                        "min_days": { "type": "integer", "minimum": 0, "maximum": 3650 },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 200 }
                    }
                }),
                annotations: read_annotations(),
            },
            required: &[Permission::ReportProduction],
            writes: false,
        },
        RegisteredTool {
            spec: McpToolSpec {
                name: "get_claim_followup_context",
                description: "Read a patient's active claims, scrub problems, and allowed follow-up actions.",
                input_schema: json!({
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["patient_id"],
                    "properties": {
                        "patient_id": { "type": "string" },
                        "claim_id": { "type": "string" }
                    }
                }),
                annotations: read_annotations(),
            },
            required: &[Permission::ClaimView],
            writes: false,
        },
        RegisteredTool {
            spec: McpToolSpec {
                name: "get_patient_summary",
                description: "Read a permission-scoped patient summary with identifiers masked unless phi.export is held.",
                input_schema: json!({
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["patient_id"],
                    "properties": {
                        "patient_id": { "type": "string" }
                    }
                }),
                annotations: read_annotations(),
            },
            required: &[Permission::PatientView],
            writes: false,
        },
        RegisteredTool {
            spec: McpToolSpec {
                name: "calculate_treatment_estimate",
                description: "Calculate open treatment plan estimates with structured Estimate / From EOB / Unknown basis and assumptions.",
                input_schema: json!({
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["chart_id"],
                    "properties": {
                        "chart_id": { "type": "string" }
                    }
                }),
                annotations: read_annotations(),
            },
            required: &[Permission::ChartView],
            writes: false,
        },
        RegisteredTool {
            spec: McpToolSpec {
                name: "find_openings",
                description: "Find available appointment openings respecting provider/operatory availability and appointment types.",
                input_schema: json!({
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["office_id", "appointment_type_id", "patient_id", "minutes", "from", "through"],
                    "properties": {
                        "office_id": { "type": "string" },
                        "appointment_type_id": { "type": "string" },
                        "patient_id": { "type": "string" },
                        "minutes": { "type": "integer", "minimum": 5, "maximum": 480 },
                        "from": { "type": "string" },
                        "through": { "type": "string" },
                        "provider_id": { "type": "string" },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 100 }
                    }
                }),
                annotations: read_annotations(),
            },
            required: &[Permission::ScheduleView],
            writes: false,
        },
        RegisteredTool {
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
                annotations: read_annotations(),
            },
            required: &[Permission::ScheduleView],
            writes: false,
        },
        RegisteredTool {
            spec: McpToolSpec {
                name: "get_morning_huddle",
                description: "Read the daily morning huddle summary for an office including scheduled production, utilization, yesterday's outcomes, and visit highlights.",
                input_schema: json!({
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "office_id": { "type": "string" },
                        "date": { "type": "string" }
                    }
                }),
                annotations: read_annotations(),
            },
            required: &[Permission::ScheduleView],
            writes: false,
        },
        RegisteredTool {
            spec: McpToolSpec {
                name: "get_practice_scorecard",
                description: "Read the practice KPI scorecard comparing the selected period against the equal-length prior period and practice targets.",
                input_schema: json!({
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "period": { "type": "string" },
                        "from": { "type": "string" },
                        "to": { "type": "string" },
                        "office_id": { "type": "string" }
                    }
                }),
                annotations: read_annotations(),
            },
            required: &[Permission::ReportProduction],
            writes: false,
        },
        RegisteredTool {
            spec: McpToolSpec {
                name: "reserve_appointment",
                description: "Atomically validate availability and book an appointment with an idempotency key.",
                input_schema: json!({
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["idempotency_key", "patient_id", "office_id", "starts_local", "ends_local"],
                    "properties": {
                        "idempotency_key": { "type": "string" },
                        "patient_id": { "type": "string" },
                        "office_id": { "type": "string" },
                        "starts_local": { "type": "string" },
                        "ends_local": { "type": "string" },
                        "operatory_id": { "type": "string" },
                        "dentist_id": { "type": "string" },
                        "hygienist_id": { "type": "string" },
                        "appointment_type_id": { "type": "string" }
                    }
                }),
                annotations: write_annotations(),
            },
            required: &[Permission::ScheduleBook],
            writes: true,
        },
        RegisteredTool {
            spec: McpToolSpec {
                name: "queue_patient_message",
                description: "Queue an outbound patient message after enforcing messaging consent and outreach-stop rules.",
                input_schema: json!({
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["idempotency_key", "person_id", "channel", "purpose", "payload"],
                    "properties": {
                        "idempotency_key": { "type": "string" },
                        "person_id": { "type": "string" },
                        "channel": { "type": "string", "enum": ["sms", "email", "phone"] },
                        "purpose": { "type": "string", "enum": ["appointment_reminders", "recall", "marketing"] },
                        "payload": { "type": "string" }
                    }
                }),
                annotations: write_annotations(),
            },
            required: &[Permission::PatientEdit],
            writes: true,
        },
        RegisteredTool {
            spec: McpToolSpec {
                name: "create_staff_task",
                description: "Create a human follow-up staff task with assignee, priority, and due date.",
                input_schema: json!({
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["idempotency_key", "office_id", "title"],
                    "properties": {
                        "idempotency_key": { "type": "string" },
                        "office_id": { "type": "string" },
                        "patient_id": { "type": "string" },
                        "entity_kind": { "type": "string", "enum": ["none", "patient", "appointment", "claim", "treatment_plan", "lab_case", "web_submission"] },
                        "entity_id": { "type": "string" },
                        "title": { "type": "string" },
                        "notes": { "type": "string" },
                        "priority": { "type": "string", "enum": ["fyi", "important", "urgent"] },
                        "assigned_user_id": { "type": "string" },
                        "assigned_role_id": { "type": "string" },
                        "due_on": { "type": "string" }
                    }
                }),
                annotations: write_annotations(),
            },
            required: &[Permission::PatientEdit],
            writes: true,
        },
        RegisteredTool {
            spec: McpToolSpec {
                name: "record_recall_contact",
                description: "Record a recall or treatment follow-up contact attempt for a patient.",
                input_schema: json!({
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["idempotency_key", "patient_id", "purpose", "outcome"],
                    "properties": {
                        "idempotency_key": { "type": "string" },
                        "patient_id": { "type": "string" },
                        "purpose": { "type": "string", "enum": ["recall", "treatment", "reactivation"] },
                        "outcome": { "type": "string", "enum": ["will_call", "left_message", "no_answer", "declined", "booked"] }
                    }
                }),
                annotations: write_annotations(),
            },
            required: &[Permission::PatientEdit, Permission::ScheduleView],
            writes: true,
        },
        RegisteredTool {
            spec: McpToolSpec {
                name: "prepare_claim_submission",
                description: "Optionally attach claim documents and run the claim scrubber, returning structured problems and readiness.",
                input_schema: json!({
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["idempotency_key", "claim_id"],
                    "properties": {
                        "idempotency_key": { "type": "string" },
                        "claim_id": { "type": "string" },
                        "document_ids": { "type": "array", "items": { "type": "string" } }
                    }
                }),
                annotations: write_annotations(),
            },
            required: &[Permission::ClaimPrepare, Permission::ClaimView],
            writes: true,
        },
        RegisteredTool {
            spec: McpToolSpec {
                name: "create_sales_tax_adjustment",
                description: "Post a positive sales-tax charge adjustment on a patient ledger.",
                input_schema: json!({
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["idempotency_key", "patient_id", "office_id", "amount_cents", "reason"],
                    "properties": {
                        "idempotency_key": { "type": "string" },
                        "patient_id": { "type": "string" },
                        "office_id": { "type": "string" },
                        "amount_cents": { "type": "integer", "minimum": 1 },
                        "reason": { "type": "string" }
                    }
                }),
                annotations: write_annotations(),
            },
            required: &[Permission::MoneyAdjust],
            writes: true,
        },
        RegisteredTool {
            spec: McpToolSpec {
                name: "create_discount_plan_adjustment",
                description: "Post a credit discount-plan adjustment on a patient ledger.",
                input_schema: json!({
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["idempotency_key", "patient_id", "office_id", "amount_cents", "reason"],
                    "properties": {
                        "idempotency_key": { "type": "string" },
                        "patient_id": { "type": "string" },
                        "office_id": { "type": "string" },
                        "amount_cents": { "type": "integer", "minimum": 1 },
                        "reason": { "type": "string" }
                    }
                }),
                annotations: write_annotations(),
            },
            required: &[Permission::MoneyAdjust],
            writes: true,
        },
    ];
    tools.extend(practice_tools::registered_practice_tools());
    tools.extend(crate::mcp::workflow_tools::registered_workflow_tools());
    tools
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FindRecallCandidatesArgs {
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FindUnscheduledTreatmentArgs {
    #[serde(default)]
    office_id: Option<String>,
    #[serde(default)]
    provider_id: Option<String>,
    #[serde(default)]
    procedure_code_id: Option<String>,
    #[serde(default)]
    min_days: Option<u32>,
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GetClaimFollowupContextArgs {
    patient_id: String,
    #[serde(default)]
    claim_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GetPatientSummaryArgs {
    patient_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CalculateTreatmentEstimateArgs {
    chart_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FindOpeningsArgs {
    office_id: String,
    appointment_type_id: String,
    patient_id: String,
    minutes: i64,
    from: String,
    through: String,
    #[serde(default)]
    provider_id: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
}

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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GetMorningHuddleArgs {
    #[serde(default)]
    office_id: Option<String>,
    #[serde(default)]
    date: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GetPracticeScorecardArgs {
    #[serde(default)]
    period: Option<String>,
    #[serde(default)]
    from: Option<String>,
    #[serde(default)]
    to: Option<String>,
    #[serde(default)]
    office_id: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ReserveAppointmentArgs {
    idempotency_key: String,
    patient_id: String,
    office_id: String,
    starts_local: String,
    ends_local: String,
    #[serde(default)]
    operatory_id: Option<String>,
    #[serde(default)]
    dentist_id: Option<String>,
    #[serde(default)]
    hygienist_id: Option<String>,
    #[serde(default)]
    appointment_type_id: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct QueuePatientMessageArgs {
    idempotency_key: String,
    person_id: String,
    channel: String,
    purpose: String,
    payload: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CreateStaffTaskArgs {
    idempotency_key: String,
    office_id: String,
    #[serde(default)]
    patient_id: Option<String>,
    #[serde(default)]
    entity_kind: Option<String>,
    #[serde(default)]
    entity_id: Option<String>,
    title: String,
    #[serde(default)]
    notes: Option<String>,
    #[serde(default)]
    priority: Option<String>,
    #[serde(default)]
    assigned_user_id: Option<String>,
    #[serde(default)]
    assigned_role_id: Option<String>,
    #[serde(default)]
    due_on: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RecordRecallContactArgs {
    idempotency_key: String,
    patient_id: String,
    purpose: String,
    outcome: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PrepareClaimSubmissionArgs {
    idempotency_key: String,
    claim_id: String,
    #[serde(default)]
    document_ids: Vec<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PatientAdjustmentArgs {
    idempotency_key: String,
    patient_id: String,
    office_id: String,
    amount_cents: i64,
    reason: String,
}

pub async fn execute_tool_async(
    store: &Store,
    client: AuthenticatedApiClient,
    session: McpSessionContext,
    tool_name: String,
    arguments: Value,
) -> Result<Value, ToolCallError> {
    let args_value = if arguments.is_null() {
        json!({})
    } else {
        arguments
    };
    if let Some(res) = practice_tools::execute_practice_tool_async(
        store,
        client.clone(),
        &session,
        &tool_name,
        args_value.clone(),
    )
    .await
    {
        return res;
    }
    store
        .call(move |db| execute_tool_with_session(db, &client, &session, &tool_name, args_value))
        .await
        .map_err(|_| ToolCallError::Internal("Store stopped.".to_string()))?
}

pub fn execute_tool(
    db: &Db,
    client: &AuthenticatedApiClient,
    tool_name: &str,
    arguments: Value,
) -> Result<Value, ToolCallError> {
    let session = McpSessionContext::stateless();
    execute_tool_with_session(db, client, &session, tool_name, arguments)
}

pub fn execute_tool_with_session(
    db: &Db,
    client: &AuthenticatedApiClient,
    session: &McpSessionContext,
    tool_name: &str,
    arguments: Value,
) -> Result<Value, ToolCallError> {
    let args_value = if arguments.is_null() {
        json!({})
    } else {
        arguments
    };
    let mode = session.mode;
    match tool_name {
        "find_recall_candidates" => run_find_recall_candidates(db, client, mode, args_value),
        "find_unscheduled_treatment" => {
            run_find_unscheduled_treatment(db, client, mode, args_value)
        }
        "get_claim_followup_context" => {
            run_get_claim_followup_context(db, client, mode, args_value)
        }
        "get_patient_summary" => run_get_patient_summary(db, client, mode, args_value),
        "calculate_treatment_estimate" => {
            run_calculate_treatment_estimate(db, client, mode, args_value)
        }
        "find_openings" => run_find_openings(db, client, args_value),
        "list_daily_exceptions" => run_list_daily_exceptions(db, client, mode, args_value),
        "get_morning_huddle" => run_get_morning_huddle(db, client, mode, args_value),
        "get_practice_scorecard" => run_get_practice_scorecard(db, client, args_value),
        "reserve_appointment" => run_reserve_appointment(db, client, args_value),
        "queue_patient_message" => run_queue_patient_message(db, client, args_value),
        "create_staff_task" => run_create_staff_task(db, client, args_value),
        "record_recall_contact" => run_record_recall_contact(db, client, args_value),
        "prepare_claim_submission" => run_prepare_claim_submission(db, client, args_value),
        "create_sales_tax_adjustment" => run_patient_adjustment(db, client, args_value, true),
        "create_discount_plan_adjustment" => run_patient_adjustment(db, client, args_value, false),
        other => {
            if let Some(res) = practice_tools::execute_practice_tool(
                db,
                client,
                session,
                other,
                args_value.clone(),
            ) {
                return res;
            }
            if let Some(res) =
                crate::mcp::workflow_tools::execute_workflow_tool(db, client, other, args_value)
            {
                return res;
            }
            Err(ToolCallError::InvalidParams(format!(
                "Unknown MCP tool '{tool_name}'."
            )))
        }
    }
}

pub(crate) fn require_gate(
    db: &Db,
    client: &AuthenticatedApiClient,
    required: &[Permission],
    office_id: Option<&str>,
    writes: bool,
) -> Result<(), ToolCallError> {
    if writes && client.sandbox {
        return Err(ToolCallError::SandboxBlocked);
    }
    let allowed = caller_holds_all(db, client, required, office_id)
        .map_err(|err| ToolCallError::Internal(err.to_string()))?;
    if !allowed {
        return Err(ToolCallError::Forbidden(
            "Caller lacks required permission or office scope.".to_string(),
        ));
    }
    Ok(())
}

fn require_idempotency_key(raw: &str) -> Result<&str, ToolCallError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ToolCallError::InvalidParams(
            "idempotency_key must not be empty.".to_string(),
        ));
    }
    Ok(trimmed)
}

fn request_hash_of<T: Serialize>(tool_name: &str, value: &T) -> Result<String, ToolCallError> {
    let serialized = serde_json::to_string(value)
        .map_err(|err| ToolCallError::Internal(format!("serialize hash: {err}")))?;
    Ok(sha256_hex(format!("{tool_name}:{serialized}").as_bytes()))
}

pub(crate) fn parse_args<T: for<'de> Deserialize<'de>>(
    tool_name: &str,
    value: Value,
) -> Result<T, ToolCallError> {
    serde_json::from_value(value).map_err(|err| {
        ToolCallError::InvalidParams(format!("Invalid arguments for {tool_name}: {err}"))
    })
}

fn run_find_recall_candidates(
    db: &Db,
    client: &AuthenticatedApiClient,
    mode: PhiDisclosureMode,
    args_value: Value,
) -> Result<Value, ToolCallError> {
    let args: FindRecallCandidatesArgs = parse_args("find_recall_candidates", args_value)?;
    require_gate(db, client, &[Permission::ScheduleView], None, false)?;
    let can_view_patient = caller_holds_all(db, client, &[Permission::PatientView], None)
        .map_err(|err| ToolCallError::Internal(err.to_string()))?;
    let reader = Reader {
        user_id: &client.acting_user_id,
    };
    let rows = lists::due_recall(db, &reader).map_err(map_command_error)?;
    let limit = args.limit.unwrap_or(50).clamp(1, 200);
    let candidates: Vec<Value> = rows
        .into_iter()
        .take(limit)
        .map(|row| {
            let mut obj = json!({
                "due_date": row.due_date.to_string(),
                "months_overdue": row.months_overdue,
                "interval_months": row.interval_months,
                "bookable": row.bookable,
                "next_visit_withheld": row.next_visit_withheld,
            });
            if can_view_patient {
                obj["chart_id"] = Value::String(row.chart_id);
                obj["patient_id"] = Value::String(row.patient_id);
                obj["patient_name"] = Value::String(format_name_for_mode(&row.patient_name, mode));
            }
            obj
        })
        .collect();
    let mut payload = json!({
        "candidates": candidates,
        "phi_redacted": !can_view_patient,
    });
    attach_phi_metadata(&mut payload, mode);
    Ok(payload)
}

fn run_find_unscheduled_treatment(
    db: &Db,
    client: &AuthenticatedApiClient,
    mode: PhiDisclosureMode,
    args_value: Value,
) -> Result<Value, ToolCallError> {
    let args: FindUnscheduledTreatmentArgs = parse_args("find_unscheduled_treatment", args_value)?;
    let target_office = args.office_id.as_deref().or(client.office_id.as_deref());
    require_gate(
        db,
        client,
        &[Permission::ReportProduction],
        target_office,
        false,
    )?;
    let can_view_patient = caller_holds_all(db, client, &[Permission::PatientView], target_office)
        .map_err(|err| ToolCallError::Internal(err.to_string()))?;
    let reader = Reader {
        user_id: &client.acting_user_id,
    };
    let req = ReportRequest {
        office_id: target_office.map(ToString::to_string),
        provider_id: args.provider_id,
        procedure_code_id: args.procedure_code_id,
        min_days: args.min_days,
        ..ReportRequest::default()
    };
    let pending = db
        .in_transaction(|db| catalog::read_for_audit(db, &reader, "unscheduled_treatment", &req))
        .map_err(|err| match err {
            ReportError::Command(cmd) => map_command_error(cmd),
            other => ToolCallError::DomainRefusal {
                code: "report_refused",
                message: format!("{other:?}"),
            },
        })?;
    let report = pending.finish(db).map_err(|err| match err {
        ReportError::Command(cmd) => map_command_error(cmd),
        other => ToolCallError::DomainRefusal {
            code: "report_refused",
            message: format!("{other:?}"),
        },
    })?;
    let kept_indices: Vec<usize> = report
        .columns
        .iter()
        .enumerate()
        .filter(|(_, col)| can_view_patient || !col.phi)
        .map(|(idx, _)| idx)
        .collect();
    let columns: Vec<String> = kept_indices
        .iter()
        .map(|&idx| report.columns[idx].label.clone())
        .collect();
    let limit = args.limit.unwrap_or(50).clamp(1, 200);
    let rows: Vec<Value> = report
        .rows
        .into_iter()
        .take(limit)
        .enumerate()
        .map(|(idx, row)| {
            let cells: Vec<Value> = kept_indices
                .iter()
                .map(|&col_idx| match row.cells.get(col_idx) {
                    None | Some(Cell::Empty) => Value::Null,
                    Some(Cell::Text(text)) => {
                        if report.columns[col_idx].phi && mode.is_sanitized() {
                            Value::String(format_name_for_mode(text, mode))
                        } else {
                            Value::String(text.clone())
                        }
                    }
                    Some(Cell::Number(num)) => json!(num),
                })
                .collect();
            let key = if can_view_patient {
                row.key
            } else {
                format!("row-{}", idx + 1)
            };
            json!({
                "key": key,
                "cells": cells,
            })
        })
        .collect();
    let mut payload = json!({
        "title": report.title,
        "columns": columns,
        "rows": rows,
        "phi_redacted": !can_view_patient,
    });
    attach_phi_metadata(&mut payload, mode);
    Ok(payload)
}

fn run_get_claim_followup_context(
    db: &Db,
    client: &AuthenticatedApiClient,
    mode: PhiDisclosureMode,
    args_value: Value,
) -> Result<Value, ToolCallError> {
    let args: GetClaimFollowupContextArgs = parse_args("get_claim_followup_context", args_value)?;
    require_gate(db, client, &[Permission::ClaimView], None, false)?;
    let reader = Reader {
        user_id: &client.acting_user_id,
    };
    let patient_claims =
        claims::patient_claims(db, &reader, &args.patient_id).map_err(map_command_error)?;
    let claims_json: Vec<Value> = patient_claims
        .claims
        .into_iter()
        .filter(|card| {
            args.claim_id
                .as_deref()
                .is_none_or(|cid| cid == card.claim_id)
        })
        .map(|card| {
            let problems: Vec<Value> = card
                .problems
                .into_iter()
                .map(|p| {
                    json!({
                        "code": p.code.as_str(),
                        "severity": p.severity.as_str(),
                        "message": p.message,
                    })
                })
                .collect();
            let allowed_actions: Vec<&'static str> = card
                .allowed_actions
                .into_iter()
                .map(|a| a.as_str())
                .collect();
            json!({
                "claim_id": card.claim_id,
                "status": card.status,
                "carrier": card.carrier,
                "plan": card.plan,
                "submitted_at": card.submitted_at,
                "fee_cents": card.fee_cents,
                "allowed_cents": card.allowed_cents,
                "held_write_off_cents": card.held_write_off_cents,
                "problems": problems,
                "allowed_actions": allowed_actions,
                "refusal": card.refusal.map(|r| json!({
                    "code": r.code,
                    "appeal_due_on": r.appeal_due_on.map(|d| d.to_string()),
                })),
            })
        })
        .collect();
    let mut payload = json!({
        "patient_id": args.patient_id,
        "claims": claims_json,
    });
    sanitize_phi_value(&mut payload, mode);
    attach_phi_metadata(&mut payload, mode);
    Ok(payload)
}

fn run_get_patient_summary(
    db: &Db,
    client: &AuthenticatedApiClient,
    mode: PhiDisclosureMode,
    args_value: Value,
) -> Result<Value, ToolCallError> {
    let args: GetPatientSummaryArgs = parse_args("get_patient_summary", args_value)?;
    require_gate(db, client, &[Permission::PatientView], None, false)?;
    let reader = Reader {
        user_id: &client.acting_user_id,
    };
    let Some(patient) =
        patients::patient_by_id(db, &reader, &args.patient_id).map_err(map_command_error)?
    else {
        return Err(ToolCallError::DomainRefusal {
            code: "unknown_patient",
            message: "Patient not found.".to_string(),
        });
    };
    if let Some(bound_office) = client.office_id.as_deref()
        && bound_office != patient.home_office_id
    {
        return Err(ToolCallError::Forbidden(
            "Patient belongs to an office outside the caller's scope.".to_string(),
        ));
    }
    let can_export = caller_holds_all(db, client, &[Permission::PhiExport], None)
        .map_err(|err| ToolCallError::Internal(err.to_string()))?;
    let reveal_identifiers = can_export && mode == PhiDisclosureMode::Full;
    let can_view_chart = caller_holds_all(
        db,
        client,
        &[Permission::ChartView],
        Some(&patient.home_office_id),
    )
    .map_err(|err| ToolCallError::Internal(err.to_string()))?;
    let can_view_schedule = caller_holds_all(
        db,
        client,
        &[Permission::ScheduleView],
        Some(&patient.home_office_id),
    )
    .map_err(|err| ToolCallError::Internal(err.to_string()))?;
    let can_view_money = caller_holds_all(
        db,
        client,
        &[Permission::MoneyViewLedger],
        Some(&patient.home_office_id),
    )
    .map_err(|err| ToolCallError::Internal(err.to_string()))?;

    let mut chart_section = Value::Null;
    let mut schedule_section = Value::Null;
    let mut money_section = Value::Null;

    if can_view_chart && let Some(chart_id) = patient.chart_id.as_deref() {
        let summary =
            chart_summary::chart_summary(db, &reader, chart_id).map_err(map_command_error)?;
        let estimate =
            estimates::patient_estimate(db, &reader, chart_id).map_err(map_command_error)?;
        let coverages: Vec<Value> = estimate
            .coverages
            .into_iter()
            .map(|cov| {
                let member_id = cov.member_id.map(|mid| {
                    if reveal_identifiers {
                        mid
                    } else {
                        mask_identifier(&mid)
                    }
                });
                json!({
                    "coverage_id": cov.coverage_id,
                    "carrier_name": cov.carrier_name,
                    "plan_name": cov.plan_name,
                    "member_id": member_id,
                })
            })
            .collect();
        if can_view_schedule {
            schedule_section = json!({
                "today_visit": summary.visit.map(|v| json!({
                    "appointment_id": v.appointment_id,
                    "office_id": v.office_id,
                    "starts_local": local_datetime_text(v.starts_local),
                    "ends_local": local_datetime_text(v.ends_local),
                    "operatory": v.operatory,
                    "appointment_type": v.appointment_type,
                    "procedure_codes": v.procedure_codes,
                })),
                "visit_withheld": summary.visit_withheld,
                "next_visit": summary.next_visit.map(|nv| json!({
                    "appointment_id": nv.appointment_id,
                    "office_id": nv.office_id,
                    "date": date_text(nv.date),
                    "starts_local": local_datetime_text(nv.starts_local),
                })),
                "next_visit_withheld": summary.next_visit_withheld,
                "recall": summary.recall.map(|r| json!({
                    "last_trigger_date": date_text(r.last_trigger_date),
                    "due_date": r.due_date.map(date_text),
                })),
            });
        }
        if can_view_money {
            money_section = summary
                .money
                .map(|m| {
                    json!({
                        "balance_cents": m.balance_cents,
                        "patient_due_cents": m.patient_due_cents,
                        "insurance_pending_cents": m.insurance_pending_cents,
                        "write_off_pending_cents": m.write_off_pending_cents,
                        "insurance_estimate_cents": m.insurance_estimate_cents,
                        "write_off_estimate_cents": m.write_off_estimate_cents,
                    })
                })
                .unwrap_or(Value::Null);
        }
        let open_plan_items = summary.plan.as_ref().map(|p| p.items.len()).unwrap_or(0);
        let plan_json = summary.plan.map(|p| {
            json!({
                "version_id": p.version_id,
                "fee_cents": p.fee_cents,
                "unaccepted_cents": p.unaccepted_cents,
                "max_note": p.max_note,
                "phases": p.phases.into_iter().map(|ph| json!({
                    "phase": ph.phase,
                    "fee_cents": ph.fee_cents,
                    "target_on": ph.target_on.map(date_text),
                    "writeoff_cents": ph.writeoff_cents,
                    "insurer_cents": ph.insurer_cents,
                    "patient_cents": ph.patient_cents,
                })).collect::<Vec<_>>(),
                "items": p.items.into_iter().take(50).map(|it| json!({
                    "plan_item_id": it.plan_item_id,
                    "code": it.code,
                    "label": it.label,
                    "phase": it.phase,
                    "status": it.status,
                    "target": it.target,
                    "fee_cents": it.fee_cents,
                    "allowed_cents": it.allowed_cents,
                    "estimate_basis": it.estimate_basis.as_ref().map(|b| b.kind()),
                })).collect::<Vec<_>>(),
            })
        });
        let latest_perio = summary.perio_exams.into_iter().next().map(|ex| {
            json!({
                "id": ex.id,
                "exam_on": ex.exam_on,
                "worst_depth_mm": ex.worst_depth_mm,
                "bleeding_pct_tenths": ex.bleeding_pct_tenths,
                "stage": ex.stage,
                "grade": ex.grade.map(|g| format!("{g:?}")),
            })
        });
        let lab_cases: Vec<Value> = summary
            .lab_cases
            .into_iter()
            .take(20)
            .map(|lc| {
                json!({
                    "id": lc.id,
                    "lab_name": lc.lab_name,
                    "provider_name": lc.provider_name,
                    "material": lc.material,
                    "stage": lc.stage,
                    "due_on": date_text(lc.due_on),
                    "overdue": lc.overdue,
                    "visit_date": if can_view_schedule { lc.visit_date.map(date_text) } else { None },
                    "visit_date_withheld": !can_view_schedule || lc.visit_date_withheld,
                })
            })
            .collect();
        let conditions_count = summary.conditions.len();
        let conditions: Vec<Value> = summary
            .conditions
            .into_iter()
            .map(|c| json!({ "name": c.name, "recorded_on": date_text(c.recorded_on) }))
            .collect();
        let outgoing_referrals: Vec<Value> = summary
            .outgoing_referrals
            .into_iter()
            .take(20)
            .map(|r| {
                json!({
                    "id": r.id,
                    "recipient_name": r.recipient_name,
                    "recipient_specialty": r.recipient_specialty,
                    "status": r.status.as_str(),
                    "sent_on": date_text(r.sent_on),
                })
            })
            .collect();
        let predeterminations: Vec<Value> = summary
            .predeterminations
            .into_iter()
            .map(|pd| {
                json!({
                    "id": pd.id,
                    "plan_name": pd.plan_name,
                    "approved_cents": pd.approved_cents,
                    "patient_portion_cents": pd.patient_portion_cents,
                    "expires_on": date_text(pd.expires_on),
                    "expired": pd.expired,
                })
            })
            .collect();
        chart_section = json!({
            "chart_id": chart_id,
            "coverages": coverages,
            "open_plan_items": open_plan_items,
            "conditions_count": conditions_count,
            "conditions": conditions,
            "plan": plan_json,
            "latest_perio_exam": latest_perio,
            "lab_cases": lab_cases,
            "outgoing_referrals": outgoing_referrals,
            "predeterminations": predeterminations,
            "missing_forms_count": summary.missing_forms_count,
            "identity": {
                "preferred_name": summary.identity.preferred_name,
                "sex": summary.identity.sex,
                "language": summary.identity.language,
                "interpreter_needed": summary.identity.interpreter_needed,
                "provider_of_record": summary.identity.provider_of_record.map(|p| json!({
                    "id": p.id,
                    "name": p.name,
                })),
            },
        });
    } else if can_view_money
        && let Ok(ledger) = prakari::receipts::patient_ledger(db, &reader, &patient.patient_id)
    {
        money_section = json!({
            "balance_cents": ledger.balance_cents,
            "patient_due_cents": ledger.patient_due_cents,
            "insurance_pending_cents": ledger.insurance_pending_cents,
            "write_off_pending_cents": ledger.write_off_pending_cents,
            "insurance_estimate_cents": ledger.insurance_estimate_cents,
            "write_off_estimate_cents": ledger.write_off_estimate_cents,
        });
    }
    let mut payload = json!({
        "patient_id": patient.patient_id,
        "display_name": format_name_for_mode(&patient.display_name, mode),
        "birth_date": patient.birth_date.map(|d| mask_birth_date(&d, mode)),
        "chart_number": patient.chart_number.map(|cn| mask_chart_number(&cn, mode)),
        "home_office_id": patient.home_office_id,
        "chart_id": patient.chart_id,
        "identifiers_masked": !reveal_identifiers,
        "schedule": schedule_section,
        "money": money_section,
        "chart": chart_section,
    });
    sanitize_phi_value(&mut payload, mode);
    attach_phi_metadata(&mut payload, mode);
    Ok(payload)
}

fn run_calculate_treatment_estimate(
    db: &Db,
    client: &AuthenticatedApiClient,
    mode: PhiDisclosureMode,
    args_value: Value,
) -> Result<Value, ToolCallError> {
    let args: CalculateTreatmentEstimateArgs =
        parse_args("calculate_treatment_estimate", args_value)?;
    require_gate(db, client, &[Permission::ChartView], None, false)?;
    let reader = Reader {
        user_id: &client.acting_user_id,
    };
    let estimate =
        estimates::patient_estimate(db, &reader, &args.chart_id).map_err(map_command_error)?;
    let lines: Vec<Value> = estimate
        .lines
        .into_iter()
        .map(|line| {
            json!({
                "plan_item_id": line.plan_item_id,
                "code": line.code,
                "label": line.label,
                "target": line.target,
                "phase": line.phase,
                "fee_cents": line.fee_cents,
                "allowed_cents": line.allowed_cents,
                "writeoff_cents": line.writeoff_cents,
                "insurer_cents": line.insurer_cents,
                "patient_cents": line.patient_cents,
                "basis_kind": line.basis.as_ref().map(|b| b.kind()),
                "basis_assumptions": line.basis.as_ref().map(|b| b.note()),
            })
        })
        .collect();
    let mut payload = json!({
        "chart_id": estimate.chart_id,
        "patient_id": estimate.patient_id,
        "calculated_at": estimate.calculated_at,
        "totals": {
            "fee_cents": estimate.totals.fee_cents,
            "writeoff_cents": estimate.totals.writeoff_cents,
            "insurer_cents": estimate.totals.insurer_cents,
            "patient_cents": estimate.totals.patient_cents,
        },
        "lines": lines,
    });
    sanitize_phi_value(&mut payload, mode);
    attach_phi_metadata(&mut payload, mode);
    Ok(payload)
}

fn run_find_openings(
    db: &Db,
    client: &AuthenticatedApiClient,
    args_value: Value,
) -> Result<Value, ToolCallError> {
    let args: FindOpeningsArgs = parse_args("find_openings", args_value)?;
    require_gate(
        db,
        client,
        &[Permission::ScheduleView],
        Some(&args.office_id),
        false,
    )?;
    let Some(from) = parse_date(&args.from) else {
        return Err(ToolCallError::InvalidParams(format!(
            "Invalid from date '{}'.",
            args.from
        )));
    };
    let Some(through) = parse_date(&args.through) else {
        return Err(ToolCallError::InvalidParams(format!(
            "Invalid through date '{}'.",
            args.through
        )));
    };
    let provider = match args.provider_id.as_deref() {
        Some(id) if !id.trim().is_empty() => ProviderChoice::Provider(id),
        _ => ProviderChoice::FirstAvailable,
    };
    let reader = Reader {
        user_id: &client.acting_user_id,
    };
    let openings = schedule::booking_openings(
        db,
        &reader,
        &BookingOpeningsQuery {
            office_id: &args.office_id,
            appointment_type_id: &args.appointment_type_id,
            patient_id: &args.patient_id,
            minutes: args.minutes,
            from,
            through,
            provider,
            exam_dentist: ExamDentistChoice::None,
            except_appointment_id: None,
        },
    )
    .map_err(map_command_error)?;
    let limit = args.limit.unwrap_or(25).clamp(1, 100);
    let slots: Vec<Value> = openings
        .slots
        .into_iter()
        .take(limit)
        .map(|slot| {
            json!({
                "starts_local": slot.starts_local,
                "provider_id": slot.provider_id,
                "operatory_id": slot.operatory_id,
                "exam_dentist_id": slot.exam_dentist_id,
                "in_matching_zone": slot.in_matching_zone,
            })
        })
        .collect();
    Ok(json!({
        "truncated": openings.truncated,
        "slots": slots,
    }))
}

fn run_list_daily_exceptions(
    db: &Db,
    client: &AuthenticatedApiClient,
    mode: PhiDisclosureMode,
    args_value: Value,
) -> Result<Value, ToolCallError> {
    let args: ListDailyExceptionsArgs = parse_args("list_daily_exceptions", args_value)?;
    let target_office = args.office_id.as_deref().or(client.office_id.as_deref());
    require_gate(
        db,
        client,
        &[Permission::ScheduleView],
        target_office,
        false,
    )?;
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
    let can_view_patient = caller_holds_all(db, client, &[Permission::PatientView], target_office)
        .map_err(|err| ToolCallError::Internal(err.to_string()))?;
    let feed = exceptions::daily_exceptions(db, &reader, &filter).map_err(map_command_error)?;
    let total = feed.fyi_count + feed.important_count + feed.urgent_count;
    let items: Vec<Value> = feed
        .items
        .into_iter()
        .map(|item| {
            let summary = match item.patient_name.as_deref() {
                Some(raw_name)
                    if !raw_name.is_empty() && (!can_view_patient || mode.is_sanitized()) =>
                {
                    let replacement = if can_view_patient {
                        format_name_for_mode(raw_name, mode)
                    } else {
                        "[redacted]".to_string()
                    };
                    item.summary.replace(raw_name, &replacement)
                }
                _ => item.summary,
            };
            let mut obj = json!({
                "kind": item.kind.as_str(),
                "severity": item.severity.as_str(),
                "office_id": item.office_id,
                "target_kind": item.target_kind.as_str(),
                "target_id": item.target_id,
                "summary": summary,
                "age_days": item.age_days,
            });
            if can_view_patient {
                obj["patient_id"] = item.patient_id.map(Value::String).unwrap_or(Value::Null);
                obj["patient_name"] = item
                    .patient_name
                    .map(|n| Value::String(format_name_for_mode(&n, mode)))
                    .unwrap_or(Value::Null);
            } else {
                obj["patient_id"] = Value::Null;
            }
            obj
        })
        .collect();
    let mut payload = json!({
        "counts": {
            "fyi": feed.fyi_count,
            "important": feed.important_count,
            "urgent": feed.urgent_count,
            "total": total,
        },
        "items": items,
        "phi_redacted": !can_view_patient,
    });
    attach_phi_metadata(&mut payload, mode);
    Ok(payload)
}

fn run_get_morning_huddle(
    db: &Db,
    client: &AuthenticatedApiClient,
    mode: PhiDisclosureMode,
    args_value: Value,
) -> Result<Value, ToolCallError> {
    let args: GetMorningHuddleArgs = parse_args("get_morning_huddle", args_value)?;
    let Some(office_id) = args
        .office_id
        .as_deref()
        .filter(|value| !value.trim().is_empty())
        .or(client.office_id.as_deref())
    else {
        return Err(ToolCallError::InvalidParams(
            "office_id is required when client is not scoped to an office.".to_string(),
        ));
    };
    require_gate(
        db,
        client,
        &[Permission::ScheduleView],
        Some(office_id),
        false,
    )?;
    let date = match args.date.as_deref() {
        None => None,
        Some(raw) => Some(
            parse_date(raw)
                .ok_or_else(|| ToolCallError::InvalidParams(format!("Invalid date '{raw}'.")))?,
        ),
    };
    let reader = Reader {
        user_id: &client.acting_user_id,
    };
    let huddle =
        analytics::morning_huddle(db, &reader, office_id, date).map_err(|err| match err {
            DayBookError::Command(cmd) => map_command_error(cmd),
            DayBookError::Zone(ZoneError::UnknownOffice) => ToolCallError::DomainRefusal {
                code: "unknown_office",
                message: format!("Unknown office '{office_id}'."),
            },
            other => ToolCallError::DomainRefusal {
                code: "huddle_refused",
                message: format!("{other:?}"),
            },
        })?;
    let can_view_patient =
        caller_holds_all(db, client, &[Permission::PatientView], Some(office_id))
            .map_err(|err| ToolCallError::Internal(err.to_string()))?;
    let mut payload = serde_json::to_value(MorningHuddlePayload::from(huddle))
        .map_err(|err| ToolCallError::Internal(err.to_string()))?;
    if !can_view_patient {
        if let Some(highlights) = payload.get_mut("highlights").and_then(Value::as_array_mut) {
            for item in highlights.iter_mut() {
                if let Some(obj) = item.as_object_mut() {
                    obj.remove("patient_id");
                    obj.remove("patient_name");
                }
            }
        }
    } else if mode.is_sanitized()
        && let Some(highlights) = payload.get_mut("highlights")
    {
        sanitize_phi_value(highlights, mode);
    }
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("phi_redacted".to_string(), Value::Bool(!can_view_patient));
    }
    attach_phi_metadata(&mut payload, mode);
    Ok(payload)
}

fn run_get_practice_scorecard(
    db: &Db,
    client: &AuthenticatedApiClient,
    args_value: Value,
) -> Result<Value, ToolCallError> {
    let args: GetPracticeScorecardArgs = parse_args("get_practice_scorecard", args_value)?;
    let target_office = args
        .office_id
        .as_deref()
        .filter(|value| !value.trim().is_empty())
        .or(client.office_id.as_deref());
    require_gate(
        db,
        client,
        &[Permission::ReportProduction],
        target_office,
        false,
    )?;
    let period = match args.period.as_deref() {
        None => None,
        Some(raw) => Some(
            PeriodName::parse(raw)
                .ok_or_else(|| ToolCallError::InvalidParams(format!("Invalid period '{raw}'.")))?,
        ),
    };
    let from =
        match args.from.as_deref() {
            None => None,
            Some(raw) => Some(parse_date(raw).ok_or_else(|| {
                ToolCallError::InvalidParams(format!("Invalid from date '{raw}'."))
            })?),
        };
    let to = match args.to.as_deref() {
        None => None,
        Some(raw) => Some(
            parse_date(raw)
                .ok_or_else(|| ToolCallError::InvalidParams(format!("Invalid to date '{raw}'.")))?,
        ),
    };
    let reader = Reader {
        user_id: &client.acting_user_id,
    };
    let scorecard = analytics::practice_scorecard(
        db,
        &reader,
        &ScorecardRequest {
            period,
            from,
            to,
            office_id: target_office.map(str::to_string),
        },
    )
    .map_err(|err| match err {
        ReportError::Command(cmd) => map_command_error(cmd),
        ReportError::InvalidDate => ToolCallError::InvalidParams("Invalid date range.".to_string()),
        ReportError::MissingDate(name) => ToolCallError::InvalidParams(format!(
            "Explicit dates require both from and to (missing {name})."
        )),
        other => ToolCallError::DomainRefusal {
            code: "scorecard_refused",
            message: format!("{other:?}"),
        },
    })?;
    serde_json::to_value(PracticeScorecardPayload::from(scorecard))
        .map_err(|err| ToolCallError::Internal(err.to_string()))
}

fn run_reserve_appointment(
    db: &Db,
    client: &AuthenticatedApiClient,
    args_value: Value,
) -> Result<Value, ToolCallError> {
    let args: ReserveAppointmentArgs = parse_args("reserve_appointment", args_value)?;
    let key = require_idempotency_key(&args.idempotency_key)?;
    require_gate(
        db,
        client,
        &[Permission::ScheduleBook],
        Some(&args.office_id),
        true,
    )?;
    let hash = request_hash_of("reserve_appointment", &args)?;
    let range = LocalRange {
        starts_local: Some(&args.starts_local),
        ends_local: Some(&args.ends_local),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    let request = CommandRequest {
        user_id: &client.acting_user_id,
        idempotency_key: key,
        request_hash: &hash,
    };
    let booking = NewAppointment {
        patient_id: &args.patient_id,
        office_id: &args.office_id,
        visit: range,
        operatory: args
            .operatory_id
            .as_deref()
            .map(|resource_id| ResourceSegment { resource_id, range }),
        dentist: args
            .dentist_id
            .as_deref()
            .map(|resource_id| ResourceSegment { resource_id, range }),
        hygienist: args
            .hygienist_id
            .as_deref()
            .map(|resource_id| ResourceSegment { resource_id, range }),
        appointment_type_id: args.appointment_type_id.as_deref(),
    };
    let booked = schedule::book_appointment(db, &request, &booking).map_err(map_command_error)?;
    Ok(json!({
        "appointment_id": booked.appointment_id,
        "event_id": booked.event_id,
    }))
}

fn run_queue_patient_message(
    db: &Db,
    client: &AuthenticatedApiClient,
    args_value: Value,
) -> Result<Value, ToolCallError> {
    let args: QueuePatientMessageArgs = parse_args("queue_patient_message", args_value)?;
    let key = require_idempotency_key(&args.idempotency_key)?;
    require_gate(db, client, &[Permission::PatientEdit], None, true)?;
    let channel = match args.channel.as_str() {
        "sms" => MessagingChannel::Sms,
        "email" => MessagingChannel::Email,
        "phone" => MessagingChannel::Phone,
        other => {
            return Err(ToolCallError::InvalidParams(format!(
                "Invalid messaging channel '{other}'."
            )));
        }
    };
    let purpose = match args.purpose.as_str() {
        "appointment_reminders" => MessagingPurpose::AppointmentReminders,
        "recall" => MessagingPurpose::Recall,
        "marketing" => MessagingPurpose::Marketing,
        other => {
            return Err(ToolCallError::InvalidParams(format!(
                "Invalid messaging purpose '{other}'."
            )));
        }
    };
    let hash = request_hash_of("queue_patient_message", &args)?;
    let request = CommandRequest {
        user_id: &client.acting_user_id,
        idempotency_key: key,
        request_hash: &hash,
    };
    let outbox_id = messaging::queue_patient_message(
        db,
        &request,
        &NewPatientMessage {
            person_id: &args.person_id,
            channel,
            purpose,
            payload: &args.payload,
        },
    )
    .map_err(map_command_error)?;
    Ok(json!({ "outbox_message_id": outbox_id }))
}

fn run_create_staff_task(
    db: &Db,
    client: &AuthenticatedApiClient,
    args_value: Value,
) -> Result<Value, ToolCallError> {
    let args: CreateStaffTaskArgs = parse_args("create_staff_task", args_value)?;
    let key = require_idempotency_key(&args.idempotency_key)?;
    let entity_kind = match args.entity_kind.as_deref() {
        None | Some("none") => TaskEntityKind::None,
        Some("patient") => TaskEntityKind::Patient,
        Some("appointment") => TaskEntityKind::Appointment,
        Some("claim") => TaskEntityKind::Claim,
        Some("treatment_plan") => TaskEntityKind::TreatmentPlan,
        Some("lab_case") => TaskEntityKind::LabCase,
        Some("web_submission") => TaskEntityKind::WebSubmission,
        Some(other) => {
            return Err(ToolCallError::InvalidParams(format!(
                "Invalid entity_kind '{other}'."
            )));
        }
    };
    let priority = match args.priority.as_deref() {
        None | Some("important") => TaskPriority::Important,
        Some("fyi") => TaskPriority::Fyi,
        Some("urgent") => TaskPriority::Urgent,
        Some(other) => {
            return Err(ToolCallError::InvalidParams(format!(
                "Invalid priority '{other}'."
            )));
        }
    };
    let due_on = match args.due_on.as_deref() {
        None => None,
        Some(raw) => Some(SqlDate(parse_date(raw).ok_or_else(|| {
            ToolCallError::InvalidParams(format!("Invalid due_on date '{raw}'."))
        })?)),
    };
    if args.patient_id.is_some() || entity_kind != TaskEntityKind::None {
        require_gate(
            db,
            client,
            &[Permission::PatientEdit, Permission::PatientView],
            Some(&args.office_id),
            true,
        )?;
    } else {
        require_gate(
            db,
            client,
            &[Permission::PatientEdit],
            Some(&args.office_id),
            true,
        )?;
    }
    let hash = request_hash_of("create_staff_task", &args)?;
    let request = CommandRequest {
        user_id: &client.acting_user_id,
        idempotency_key: key,
        request_hash: &hash,
    };
    let created = tasks::create_staff_task(
        db,
        &request,
        &NewStaffTask {
            office_id: &args.office_id,
            patient_id: args.patient_id.as_deref(),
            entity_kind,
            entity_id: args.entity_id.as_deref(),
            title: &args.title,
            notes: args.notes.as_deref(),
            priority,
            assigned_user_id: args.assigned_user_id.as_deref(),
            assigned_role_id: args.assigned_role_id.as_deref(),
            due_on,
        },
    )
    .map_err(map_command_error)?;
    Ok(json!({
        "task_id": created.task.id,
        "status": created.task.status.as_str(),
        "office_id": created.task.office_id,
    }))
}

fn run_record_recall_contact(
    db: &Db,
    client: &AuthenticatedApiClient,
    args_value: Value,
) -> Result<Value, ToolCallError> {
    let args: RecordRecallContactArgs = parse_args("record_recall_contact", args_value)?;
    let key = require_idempotency_key(&args.idempotency_key)?;
    require_gate(
        db,
        client,
        &[Permission::PatientEdit, Permission::ScheduleView],
        None,
        true,
    )?;
    let purpose = match args.purpose.as_str() {
        "recall" => ContactPurpose::Recall,
        "treatment" => ContactPurpose::Treatment,
        "reactivation" => ContactPurpose::Reactivation,
        other => {
            return Err(ToolCallError::InvalidParams(format!(
                "Invalid contact purpose '{other}'."
            )));
        }
    };
    let outcome = match args.outcome.as_str() {
        "will_call" => ContactOutcome::WillCall,
        "left_message" => ContactOutcome::LeftMessage,
        "no_answer" => ContactOutcome::NoAnswer,
        "declined" => ContactOutcome::Declined,
        "booked" => ContactOutcome::Booked,
        other => {
            return Err(ToolCallError::InvalidParams(format!(
                "Invalid contact outcome '{other}'."
            )));
        }
    };
    let hash = request_hash_of("record_recall_contact", &args)?;
    let request = CommandRequest {
        user_id: &client.acting_user_id,
        idempotency_key: key,
        request_hash: &hash,
    };
    let contact_id =
        outreach::record_recall_contact(db, &request, &args.patient_id, purpose, outcome)
            .map_err(map_command_error)?;
    Ok(json!({ "contact_id": contact_id }))
}

fn run_prepare_claim_submission(
    db: &Db,
    client: &AuthenticatedApiClient,
    args_value: Value,
) -> Result<Value, ToolCallError> {
    let args: PrepareClaimSubmissionArgs = parse_args("prepare_claim_submission", args_value)?;
    let key = require_idempotency_key(&args.idempotency_key)?;
    require_gate(
        db,
        client,
        &[Permission::ClaimPrepare, Permission::ClaimView],
        None,
        true,
    )?;
    let hash = request_hash_of("prepare_claim_submission", &args)?;
    if !args.document_ids.is_empty() {
        let request = CommandRequest {
            user_id: &client.acting_user_id,
            idempotency_key: key,
            request_hash: &hash,
        };
        let doc_refs: Vec<&str> = args.document_ids.iter().map(String::as_str).collect();
        claims::attach_claim_documents(db, &request, &args.claim_id, &doc_refs)
            .map_err(map_command_error)?;
    }
    let reader = Reader {
        user_id: &client.acting_user_id,
    };
    let Some((claim, problems)) =
        claims::scrub_claim(db, &reader, &args.claim_id).map_err(map_command_error)?
    else {
        return Err(ToolCallError::DomainRefusal {
            code: "unknown_claim",
            message: "Claim not found.".to_string(),
        });
    };
    let ready_to_submit = problems.is_empty();
    let problems_json: Vec<Value> = problems
        .into_iter()
        .map(|p| {
            json!({
                "code": p.code.as_str(),
                "severity": p.severity.as_str(),
                "line_number": p.line_number,
                "procedure_id": p.procedure_id,
                "field": p.field.map(|f| format!("{f:?}")),
                "message": p.message,
            })
        })
        .collect();
    Ok(json!({
        "claim_id": claim.id,
        "status": claim.status,
        "ready_to_submit": ready_to_submit,
        "problems": problems_json,
    }))
}

fn run_patient_adjustment(
    db: &Db,
    client: &AuthenticatedApiClient,
    args_value: Value,
    is_sales_tax: bool,
) -> Result<Value, ToolCallError> {
    let tool_name = if is_sales_tax {
        "create_sales_tax_adjustment"
    } else {
        "create_discount_plan_adjustment"
    };
    let args: PatientAdjustmentArgs = parse_args(tool_name, args_value)?;
    let key = require_idempotency_key(&args.idempotency_key)?;
    if args.amount_cents <= 0 {
        return Err(ToolCallError::InvalidParams(
            "amount_cents must be a positive integer.".to_string(),
        ));
    }
    require_gate(
        db,
        client,
        &[Permission::MoneyAdjust],
        Some(&args.office_id),
        true,
    )?;
    let signed_amount = if is_sales_tax {
        args.amount_cents
    } else {
        -args.amount_cents
    };
    let hash = request_hash_of(tool_name, &args)?;
    let request = CommandRequest {
        user_id: &client.acting_user_id,
        idempotency_key: key,
        request_hash: &hash,
    };
    let adjustment_id = adjustments::post_patient_adjustment(
        db,
        &request,
        &NewPatientAdjustment {
            patient_id: &args.patient_id,
            office_id: &args.office_id,
            amount_cents: signed_amount,
            reason: &args.reason,
        },
    )
    .map_err(map_command_error)?;
    Ok(json!({
        "adjustment_id": adjustment_id,
        "amount_cents": signed_amount,
    }))
}

pub fn map_command_error(err: CommandError) -> ToolCallError {
    match err {
        CommandError::Forbidden { permission } => ToolCallError::Forbidden(format!(
            "Forbidden: missing permission '{}'.",
            permission.as_str()
        )),
        CommandError::SystemUser | CommandError::UnknownUser | CommandError::Deactivated => {
            ToolCallError::Forbidden("Acting user is unavailable.".to_string())
        }
        CommandError::IdempotencyKeyReused { .. } => ToolCallError::Conflict {
            code: "idempotency_key_reused",
            message: "That idempotency_key was already used with a different payload.".to_string(),
        },
        CommandError::Booking(
            BookingError::ResourceAlreadyReserved { .. }
            | BookingError::ProviderBookedAtOtherOffice(_)
            | BookingError::SlotNoLongerFree { .. },
        ) => ToolCallError::DomainRefusal {
            code: "slot_conflict",
            message: "Requested slot conflicts with an existing reservation.".to_string(),
        },
        CommandError::Messaging(inner) => ToolCallError::DomainRefusal {
            code: "messaging_refused",
            message: format!("{inner:?}"),
        },
        other => ToolCallError::DomainRefusal {
            code: "domain_refusal",
            message: format!("{other:?}"),
        },
    }
}
