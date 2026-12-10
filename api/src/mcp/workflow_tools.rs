use prakari::api_clients::AuthenticatedApiClient;
use prakari::commands::{CommandRequest, Reader};
use prakari::db::Db;
use prakari::domain_events::DomainEventType;
use prakari::permissions::Permission;
use prakari::sha256::sha256_hex;
use prakari::workflows::criteria::{ActionSpec, RuleSpec, WHITELISTED_FIELDS, validate_rule_spec};
use prakari::workflows::preview::preview_workflow_rule;
use prakari::workflows::{self, NewWorkflowRuleDraft, WorkflowRuleSummary, WorkflowRunView};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::mcp::auth::caller_holds_all;
use crate::mcp::protocol::{McpToolAnnotations, McpToolSpec};
use crate::mcp::tools::{RegisteredTool, ToolCallError, map_command_error};

fn read_annotations() -> McpToolAnnotations {
    McpToolAnnotations {
        read_only_hint: true,
        destructive_hint: false,
        idempotent_hint: true,
        open_world_hint: false,
    }
}

fn write_annotations() -> McpToolAnnotations {
    McpToolAnnotations {
        read_only_hint: false,
        destructive_hint: false,
        idempotent_hint: true,
        open_world_hint: false,
    }
}

pub fn registered_workflow_tools() -> Vec<RegisteredTool> {
    vec![
        RegisteredTool {
            spec: McpToolSpec {
                name: "list_workflow_recipes",
                description: "List supported workflow trigger types, whitelisted criteria fields, action kinds, and built-in dental automation recipes.",
                input_schema: json!({
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {}
                }),
                annotations: read_annotations(),
            },
            required: &[Permission::SetupOffice],
            writes: false,
        },
        RegisteredTool {
            spec: McpToolSpec {
                name: "validate_workflow_rule_draft",
                description: "Validate a draft workflow rule spec against the trigger, criteria field whitelist, action schema, and governance rules.",
                input_schema: json!({
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["spec"],
                    "properties": {
                        "slug": { "type": "string" },
                        "name": { "type": "string" },
                        "office_id": { "type": "string" },
                        "debounce_seconds": { "type": "integer", "minimum": 0, "maximum": 86400 },
                        "max_recursion_depth": { "type": "integer", "minimum": 1, "maximum": 10 },
                        "spec": { "type": "object" }
                    }
                }),
                annotations: read_annotations(),
            },
            required: &[Permission::SetupOffice],
            writes: false,
        },
        RegisteredTool {
            spec: McpToolSpec {
                name: "preview_workflow_rule_draft",
                description: "Run a strict read-only dry-run cohort preview for a draft workflow rule spec with zero database writes.",
                input_schema: json!({
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["spec"],
                    "properties": {
                        "spec": { "type": "object" },
                        "office_id": { "type": "string" },
                        "sample_limit": { "type": "integer", "minimum": 1, "maximum": 50 }
                    }
                }),
                annotations: read_annotations(),
            },
            required: &[Permission::SetupOffice],
            writes: false,
        },
        RegisteredTool {
            spec: McpToolSpec {
                name: "propose_workflow_rule_version",
                description: "Idempotently create a Draft or PendingApproval workflow rule version linked to a dry-run preview summary. Direct activation via MCP is refused.",
                input_schema: json!({
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["idempotency_key", "spec"],
                    "properties": {
                        "idempotency_key": { "type": "string" },
                        "rule_id": { "type": "string" },
                        "slug": { "type": "string" },
                        "name": { "type": "string" },
                        "description": { "type": "string" },
                        "office_id": { "type": "string" },
                        "debounce_seconds": { "type": "integer", "minimum": 0, "maximum": 86400 },
                        "max_recursion_depth": { "type": "integer", "minimum": 1, "maximum": 10 },
                        "spec": { "type": "object" },
                        "stage_for_approval": { "type": "boolean" },
                        "target_status": { "type": "string", "enum": ["draft", "pending_approval"] },
                        "activate": { "type": "boolean" },
                        "preview_sample_limit": { "type": "integer", "minimum": 1, "maximum": 50 }
                    }
                }),
                annotations: write_annotations(),
            },
            required: &[Permission::SetupOffice],
            writes: true,
        },
        RegisteredTool {
            spec: McpToolSpec {
                name: "inspect_workflow_runs",
                description: "Inspect recent or specific workflow runs with their stored explainability traces and step outcomes.",
                input_schema: json!({
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "run_id": { "type": "string" },
                        "rule_id": { "type": "string" },
                        "status": { "type": "string" },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 100 }
                    }
                }),
                annotations: read_annotations(),
            },
            required: &[Permission::SetupOffice],
            writes: false,
        },
    ]
}

pub fn execute_workflow_tool(
    db: &Db,
    client: &AuthenticatedApiClient,
    tool_name: &str,
    args_value: Value,
) -> Option<Result<Value, ToolCallError>> {
    match tool_name {
        "list_workflow_recipes" => Some(run_list_workflow_recipes(db, client, args_value)),
        "validate_workflow_rule_draft" => {
            Some(run_validate_workflow_rule_draft(db, client, args_value))
        }
        "preview_workflow_rule_draft" => {
            Some(run_preview_workflow_rule_draft(db, client, args_value))
        }
        "propose_workflow_rule_version" => {
            Some(run_propose_workflow_rule_version(db, client, args_value))
        }
        "inspect_workflow_runs" => Some(run_inspect_workflow_runs(db, client, args_value)),
        _ => None,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EmptyArgs {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ValidateWorkflowRuleArgs {
    #[serde(default)]
    slug: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    office_id: Option<String>,
    #[serde(default)]
    debounce_seconds: Option<i64>,
    #[serde(default)]
    max_recursion_depth: Option<i64>,
    spec: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PreviewWorkflowRuleArgs {
    spec: RuleSpec,
    #[serde(default)]
    office_id: Option<String>,
    #[serde(default)]
    sample_limit: Option<usize>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ProposeWorkflowRuleArgs {
    idempotency_key: String,
    #[serde(default)]
    rule_id: Option<String>,
    #[serde(default)]
    slug: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    office_id: Option<String>,
    #[serde(default)]
    debounce_seconds: Option<i64>,
    #[serde(default)]
    max_recursion_depth: Option<i64>,
    spec: RuleSpec,
    #[serde(default)]
    stage_for_approval: Option<bool>,
    #[serde(default)]
    target_status: Option<String>,
    #[serde(default)]
    activate: Option<bool>,
    #[serde(default)]
    preview_sample_limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InspectWorkflowRunsArgs {
    #[serde(default)]
    run_id: Option<String>,
    #[serde(default)]
    rule_id: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
}

fn require_workflow_gate(
    db: &Db,
    client: &AuthenticatedApiClient,
    office_id: Option<&str>,
    writes: bool,
) -> Result<(), ToolCallError> {
    if writes && client.sandbox {
        return Err(ToolCallError::SandboxBlocked);
    }
    let allowed = caller_holds_all(db, client, &[Permission::SetupOffice], office_id)
        .map_err(|err| ToolCallError::Internal(err.to_string()))?;
    if !allowed {
        return Err(ToolCallError::Forbidden(
            "Caller lacks required permission or office scope.".to_string(),
        ));
    }
    Ok(())
}

fn parse_workflow_args<T: for<'de> Deserialize<'de>>(
    tool_name: &str,
    value: Value,
) -> Result<T, ToolCallError> {
    serde_json::from_value(value)
        .map_err(|_| ToolCallError::InvalidParams(format!("Invalid arguments for {tool_name}.")))
}

fn is_high_impact_spec(spec: &RuleSpec) -> bool {
    spec.actions.iter().any(|action| {
        matches!(
            action,
            ActionSpec::QueuePatientMessage { .. } | ActionSpec::ProposeRecordWrite { .. }
        )
    })
}

fn required_permissions_for_spec(spec: &RuleSpec) -> Vec<&'static str> {
    let mut perms = vec![Permission::SetupOffice.as_str()];
    for action in &spec.actions {
        let perm = match action {
            ActionSpec::InAppAlert { .. } => Permission::PatientView.as_str(),
            ActionSpec::CreateStaffTask { .. } => Permission::PatientEdit.as_str(),
            ActionSpec::QueuePatientMessage { .. } => Permission::PatientEdit.as_str(),
            ActionSpec::GenerateDocument { .. } => Permission::PatientEdit.as_str(),
            ActionSpec::ProposeRecordWrite { .. } => Permission::SetupOffice.as_str(),
        };
        if !perms.contains(&perm) {
            perms.push(perm);
        }
    }
    perms
}

fn run_list_workflow_recipes(
    db: &Db,
    client: &AuthenticatedApiClient,
    args_value: Value,
) -> Result<Value, ToolCallError> {
    let _: EmptyArgs = parse_workflow_args("list_workflow_recipes", args_value)?;
    require_workflow_gate(db, client, None, false)?;
    let event_types: Vec<&'static str> = DomainEventType::ALL
        .iter()
        .map(|kind| kind.as_str())
        .collect();
    Ok(json!({
        "trigger_kinds": ["domain_event", "schedule"],
        "domain_event_types": event_types,
        "schedule_cohorts": [
            "unscheduled_accepted_plan",
            "aged_open_claim",
            "due_recall",
            "overdue_lab_case",
            "unconfirmed_visit"
        ],
        "whitelisted_fields": WHITELISTED_FIELDS,
        "criteria_operators": [
            "eq", "neq", "gt", "gte", "lt", "lte", "in", "contains", "is_missing", "is_present"
        ],
        "action_kinds": [
            "in_app_alert",
            "create_staff_task",
            "queue_patient_message",
            "generate_document",
            "propose_record_write"
        ],
        "governance": {
            "direct_activation_over_mcp": false,
            "allowed_mcp_states": ["draft", "pending_approval"]
        },
        "recipes": [
            {
                "id": "accepted-unscheduled-crown-followup",
                "name": "Accepted unscheduled crown follow-up",
                "category": "Treatment Follow-up",
                "spec": {
                    "trigger": {
                        "kind": "schedule",
                        "cohort": "unscheduled_accepted_plan",
                        "min_days_elapsed": 14
                    },
                    "criteria": {
                        "all": [
                            { "field": "days_since_accepted", "op": "gte", "value": 14 },
                            { "field": "has_future_appointment", "op": "eq", "value": false }
                        ]
                    },
                    "actions": [
                        {
                            "kind": "create_staff_task",
                            "title": "Follow up on accepted unscheduled crown",
                            "notes": "Patient accepted treatment at least 14 days ago with no future visit.",
                            "priority": "high",
                            "due_in_days": 2
                        }
                    ]
                }
            },
            {
                "id": "checkin-premedication-alert",
                "name": "Check-in premedication alert",
                "category": "Clinical Safety",
                "spec": {
                    "trigger": {
                        "kind": "domain_event",
                        "event_types": ["appointment.arrived"]
                    },
                    "criteria": {
                        "all": [
                            { "field": "has_premed_flag", "op": "eq", "value": true }
                        ]
                    },
                    "actions": [
                        {
                            "kind": "in_app_alert",
                            "severity": "urgent",
                            "title": "Premedication Required Before Seating",
                            "body": "Verify patient took prescribed prophylactic medication before seating."
                        }
                    ]
                }
            },
            {
                "id": "aged-open-claim-escalation",
                "name": "Aged open claim >30 days escalation",
                "category": "Billing",
                "spec": {
                    "trigger": {
                        "kind": "schedule",
                        "cohort": "aged_open_claim",
                        "min_days_elapsed": 30
                    },
                    "criteria": {
                        "all": [
                            { "field": "claim_age_days", "op": "gte", "value": 30 }
                        ]
                    },
                    "actions": [
                        {
                            "kind": "create_staff_task",
                            "title": "Follow up on open claim over 30 days",
                            "notes": "Review carrier status and supporting documentation.",
                            "priority": "high",
                            "due_in_days": 2
                        }
                    ]
                }
            },
            {
                "id": "overdue-lab-case-escalation",
                "name": "Overdue lab case 48h escalation",
                "category": "Lab Coordination",
                "spec": {
                    "trigger": {
                        "kind": "schedule",
                        "cohort": "overdue_lab_case",
                        "min_days_elapsed": 2
                    },
                    "criteria": {
                        "all": [
                            { "field": "lab_overdue_days", "op": "gte", "value": 2 }
                        ]
                    },
                    "actions": [
                        {
                            "kind": "create_staff_task",
                            "title": "Escalate overdue lab case",
                            "notes": "Contact lab immediately before upcoming seat appointment.",
                            "priority": "urgent",
                            "due_in_days": 1
                        }
                    ]
                }
            },
            {
                "id": "missed-appointment-recovery",
                "name": "No-show recovery outreach",
                "category": "Schedule Recovery",
                "spec": {
                    "trigger": {
                        "kind": "domain_event",
                        "event_types": ["appointment.no_show"]
                    },
                    "criteria": {
                        "all": [
                            { "field": "has_outreach_stop", "op": "eq", "value": false }
                        ]
                    },
                    "actions": [
                        {
                            "kind": "create_staff_task",
                            "title": "Call patient after missed appointment",
                            "notes": "Reschedule missed visit and check barriers.",
                            "priority": "normal",
                            "due_in_days": 1
                        }
                    ]
                }
            }
        ]
    }))
}

fn run_validate_workflow_rule_draft(
    db: &Db,
    client: &AuthenticatedApiClient,
    args_value: Value,
) -> Result<Value, ToolCallError> {
    let args: ValidateWorkflowRuleArgs =
        parse_workflow_args("validate_workflow_rule_draft", args_value)?;
    require_workflow_gate(db, client, args.office_id.as_deref(), false)?;
    let mut diagnostics: Vec<Value> = Vec::new();
    if let Some(slug) = args.slug.as_deref()
        && slug.trim().is_empty()
    {
        diagnostics.push(json!({
            "field": "slug",
            "code": "blank_slug",
            "message": "Rule slug must not be blank."
        }));
    }
    if let Some(name) = args.name.as_deref()
        && name.trim().is_empty()
    {
        diagnostics.push(json!({
            "field": "name",
            "code": "blank_name",
            "message": "Rule name must not be blank."
        }));
    }
    if let Some(debounce) = args.debounce_seconds
        && !(0..=86400).contains(&debounce)
    {
        diagnostics.push(json!({
            "field": "debounce_seconds",
            "code": "invalid_debounce",
            "message": "debounce_seconds must be between 0 and 86400."
        }));
    }
    if let Some(depth) = args.max_recursion_depth
        && !(1..=10).contains(&depth)
    {
        diagnostics.push(json!({
            "field": "max_recursion_depth",
            "code": "invalid_recursion_depth",
            "message": "max_recursion_depth must be between 1 and 10."
        }));
    }
    let parsed_spec: Result<RuleSpec, _> = serde_json::from_value(args.spec);
    match parsed_spec {
        Ok(spec) => {
            if let Err(errors) = validate_rule_spec(&spec) {
                for err in errors {
                    diagnostics.push(json!({
                        "field": "spec",
                        "code": "spec_validation_error",
                        "message": err
                    }));
                }
            }
            let high_impact = is_high_impact_spec(&spec);
            let required_permissions = required_permissions_for_spec(&spec);
            Ok(json!({
                "valid": diagnostics.is_empty(),
                "diagnostics": diagnostics,
                "high_impact": high_impact,
                "required_permissions": required_permissions,
                "requires_human_approval": true
            }))
        }
        Err(err) => {
            diagnostics.push(json!({
                "field": "spec",
                "code": "schema_parse_error",
                "message": err.to_string()
            }));
            Ok(json!({
                "valid": false,
                "diagnostics": diagnostics,
                "high_impact": false,
                "required_permissions": [Permission::SetupOffice.as_str()],
                "requires_human_approval": true
            }))
        }
    }
}

fn run_preview_workflow_rule_draft(
    db: &Db,
    client: &AuthenticatedApiClient,
    args_value: Value,
) -> Result<Value, ToolCallError> {
    let args: PreviewWorkflowRuleArgs =
        parse_workflow_args("preview_workflow_rule_draft", args_value)?;
    require_workflow_gate(db, client, args.office_id.as_deref(), false)?;
    let reader = Reader {
        user_id: &client.acting_user_id,
    };
    let preview = preview_workflow_rule(
        db,
        &reader,
        &args.spec,
        args.office_id.as_deref(),
        args.sample_limit.unwrap_or(10),
    )
    .map_err(map_command_error)?;
    let summary_text = format!(
        "Dry-run preview: {} matched of {} evaluated (zero writes).",
        preview.matched_count, preview.evaluated_count
    );
    let samples: Vec<Value> = preview
        .samples
        .into_iter()
        .map(|s| {
            json!({
                "entity_kind": s.entity_kind,
                "entity_id": s.entity_id,
                "office_id": s.office_id,
                "patient_id": s.patient_id,
                "matched": s.matched,
                "trace": s.trace,
                "planned_actions": s.planned_actions
            })
        })
        .collect();
    Ok(json!({
        "evaluated_count": preview.evaluated_count,
        "matched_count": preview.matched_count,
        "high_impact": is_high_impact_spec(&args.spec),
        "summary": summary_text,
        "samples": samples
    }))
}

fn run_propose_workflow_rule_version(
    db: &Db,
    client: &AuthenticatedApiClient,
    args_value: Value,
) -> Result<Value, ToolCallError> {
    let args: ProposeWorkflowRuleArgs =
        parse_workflow_args("propose_workflow_rule_version", args_value)?;
    let key = args.idempotency_key.trim();
    if key.is_empty() {
        return Err(ToolCallError::InvalidParams(
            "idempotency_key must not be empty.".to_string(),
        ));
    }
    require_workflow_gate(db, client, args.office_id.as_deref(), true)?;
    if args.activate == Some(true) {
        return Err(ToolCallError::DomainRefusal {
            code: "mcp_direct_activation_forbidden",
            message: "MCP callers cannot directly activate workflow rules; stage as draft or pending_approval for human review.".to_string(),
        });
    }
    let stage_for_approval = match args.target_status.as_deref() {
        Some("draft") => false,
        Some("pending_approval") => true,
        Some(_) => {
            return Err(ToolCallError::DomainRefusal {
                code: "mcp_direct_activation_forbidden",
                message:
                    "MCP callers can only stage workflow rules as 'draft' or 'pending_approval'."
                        .to_string(),
            });
        }
        None => args.stage_for_approval.unwrap_or(true),
    };
    let reader = Reader {
        user_id: &client.acting_user_id,
    };
    let preview = preview_workflow_rule(
        db,
        &reader,
        &args.spec,
        args.office_id.as_deref(),
        args.preview_sample_limit.unwrap_or(10),
    )
    .map_err(map_command_error)?;
    let preview_summary = format!(
        "MCP dry-run preview: {} matched of {} evaluated (high_impact={}).",
        preview.matched_count,
        preview.evaluated_count,
        is_high_impact_spec(&args.spec)
    );
    let serialized = serde_json::to_string(&args)
        .map_err(|err| ToolCallError::Internal(format!("serialize hash: {err}")))?;
    let hash = sha256_hex(format!("propose_workflow_rule_version:{serialized}").as_bytes());
    let request = CommandRequest {
        user_id: &client.acting_user_id,
        idempotency_key: key,
        request_hash: &hash,
    };
    let mut rule: WorkflowRuleSummary = if let Some(rule_id) = args.rule_id.as_deref() {
        workflows::save_workflow_rule_version(db, &request, rule_id, &args.spec)
            .map_err(map_command_error)?
    } else {
        let slug = args.slug.as_deref().unwrap_or("").trim();
        let name = args.name.as_deref().unwrap_or("").trim();
        if slug.is_empty() || name.is_empty() {
            return Err(ToolCallError::InvalidParams(
                "slug and name are required when creating a new workflow rule draft.".to_string(),
            ));
        }
        let combined_description = match args.description.as_deref().map(str::trim) {
            Some(existing) if !existing.is_empty() => format!("{existing} | {preview_summary}"),
            _ => preview_summary.clone(),
        };
        workflows::create_workflow_rule_draft(
            db,
            &request,
            &NewWorkflowRuleDraft {
                slug,
                name,
                description: Some(&combined_description),
                office_id: args.office_id.as_deref(),
                debounce_seconds: args.debounce_seconds.unwrap_or(0),
                max_recursion_depth: args.max_recursion_depth.unwrap_or(3),
                spec: &args.spec,
            },
        )
        .map_err(map_command_error)?
    };
    if stage_for_approval && rule.allowed_actions.contains(&"submit_for_approval") {
        let submit_key = format!("{key}:submit");
        let submit_hash = sha256_hex(format!("submit_rule_for_approval:{}", rule.id).as_bytes());
        let submit_request = CommandRequest {
            user_id: &client.acting_user_id,
            idempotency_key: &submit_key,
            request_hash: &submit_hash,
        };
        rule = workflows::submit_rule_for_approval(db, &submit_request, &rule.id)
            .map_err(map_command_error)?;
    }
    Ok(json!({
        "rule": rule_summary_json(&rule),
        "preview_summary": {
            "evaluated_count": preview.evaluated_count,
            "matched_count": preview.matched_count,
            "high_impact": is_high_impact_spec(&args.spec),
            "summary": preview_summary
        },
        "requires_human_approval": true,
        "governance_note": "Staged via MCP. An authorized practice manager or owner must approve and activate this rule in Workflows."
    }))
}

fn run_inspect_workflow_runs(
    db: &Db,
    client: &AuthenticatedApiClient,
    args_value: Value,
) -> Result<Value, ToolCallError> {
    let args: InspectWorkflowRunsArgs = parse_workflow_args("inspect_workflow_runs", args_value)?;
    require_workflow_gate(db, client, None, false)?;
    let reader = Reader {
        user_id: &client.acting_user_id,
    };
    if let Some(run_id) = args.run_id.as_deref() {
        let run = workflows::get_workflow_run(db, &reader, run_id).map_err(map_command_error)?;
        return Ok(json!({
            "run": run.map(|r| run_view_json(&r))
        }));
    }
    let limit = args.limit.unwrap_or(25).clamp(1, 100);
    let runs = workflows::list_workflow_runs(db, &reader, args.rule_id.as_deref(), limit)
        .map_err(map_command_error)?;
    let status_filter = args.status.as_deref().map(str::trim);
    let filtered: Vec<Value> = runs
        .into_iter()
        .filter(|run| status_filter.is_none_or(|wanted| run.status.as_str() == wanted))
        .map(|run| run_view_json(&run))
        .collect();
    Ok(json!({
        "count": filtered.len(),
        "runs": filtered
    }))
}

fn rule_summary_json(rule: &WorkflowRuleSummary) -> Value {
    json!({
        "id": rule.id,
        "office_id": rule.office_id,
        "slug": rule.slug,
        "name": rule.name,
        "description": rule.description,
        "status": rule.status.as_str(),
        "current_version_number": rule.current_version_number,
        "active_version_number": rule.active_version_number,
        "debounce_seconds": rule.debounce_seconds,
        "max_recursion_depth": rule.max_recursion_depth,
        "created_by": rule.created_by,
        "created_at": rule.created_at,
        "updated_at": rule.updated_at,
        "allowed_actions": rule.allowed_actions
    })
}

fn run_view_json(run: &WorkflowRunView) -> Value {
    let trace: Value = serde_json::from_str(&run.trace_json)
        .unwrap_or_else(|_| Value::String(run.trace_json.clone()));
    let steps: Vec<Value> = run
        .steps
        .iter()
        .map(|step| {
            json!({
                "id": step.id,
                "step_index": step.step_index,
                "action_kind": step.action_kind,
                "status": step.status.as_str(),
                "attempts": step.attempts,
                "max_attempts": step.max_attempts,
                "delay_until": step.delay_until,
                "error_message": step.error_message,
                "executed_command_id": step.executed_command_id,
                "updated_at": step.updated_at
            })
        })
        .collect();
    json!({
        "id": run.id,
        "rule_id": run.rule_id,
        "rule_name": run.rule_name,
        "rule_version_id": run.rule_version_id,
        "office_id": run.office_id,
        "patient_id": run.patient_id,
        "trigger_event_id": run.trigger_event_id,
        "trigger_cursor": run.trigger_cursor,
        "status": run.status.as_str(),
        "trace": trace,
        "error_message": run.error_message,
        "next_resume_at": run.next_resume_at,
        "started_at": run.started_at,
        "finished_at": run.finished_at,
        "steps": steps
    })
}
