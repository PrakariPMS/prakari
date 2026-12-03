use prakari::workflows::actions::WorkflowAlertView;
use prakari::workflows::criteria::{EvaluationTrace, RuleSpec};
use prakari::workflows::packs::{RulePack, RulePackImportPreview, RulePackImportResult};
use prakari::workflows::preview::{WorkflowPreviewResult, WorkflowPreviewSample};
use prakari::workflows::{
    GlobalAutomationStatus, WorkflowApprovalView, WorkflowRuleSummary, WorkflowRuleVersionView,
    WorkflowRulesOverview, WorkflowRunView, WorkflowStepView,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateWorkflowRuleDraftRequest {
    pub idempotency_key: String,
    pub slug: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub office_id: Option<String>,
    #[serde(default)]
    pub debounce_seconds: Option<i64>,
    #[serde(default)]
    pub max_recursion_depth: Option<i64>,
    pub spec: RuleSpec,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveWorkflowRuleVersionRequest {
    pub idempotency_key: String,
    pub spec: RuleSpec,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowRuleActionRequest {
    pub idempotency_key: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActivateWorkflowRuleRequest {
    pub idempotency_key: String,
    #[serde(default)]
    pub version_number: Option<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RollbackWorkflowRuleRequest {
    pub idempotency_key: String,
    pub target_version_number: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetGlobalAutomationPauseRequest {
    pub idempotency_key: String,
    pub paused: bool,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResolveWorkflowApprovalRequest {
    pub idempotency_key: String,
    pub approve: bool,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResolveWorkflowAlertRequest {
    pub idempotency_key: String,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreviewWorkflowRuleRequest {
    pub spec: RuleSpec,
    #[serde(default)]
    pub office_id: Option<String>,
    #[serde(default)]
    pub sample_limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExportRulePackRequest {
    pub pack_name: String,
    #[serde(default)]
    pub rule_ids: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreviewRulePackImportRequest {
    pub pack: RulePack,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportRulePackRequest {
    pub idempotency_key: String,
    pub pack: RulePack,
}

#[derive(Debug, Serialize, TS)]
pub struct GlobalAutomationStatusPayload {
    pub global_paused: bool,
    pub paused_reason: Option<String>,
    pub paused_by: Option<String>,
    pub paused_at: Option<String>,
}

impl From<GlobalAutomationStatus> for GlobalAutomationStatusPayload {
    fn from(s: GlobalAutomationStatus) -> Self {
        Self {
            global_paused: s.global_paused,
            paused_reason: s.paused_reason,
            paused_by: s.paused_by,
            paused_at: s.paused_at,
        }
    }
}

#[derive(Debug, Serialize, TS)]
pub struct WorkflowRuleVersionPayload {
    pub id: String,
    pub rule_id: String,
    pub version_number: i64,
    pub trigger_kind: String,
    pub trigger_json: String,
    pub criteria_json: String,
    pub actions_json: String,
    pub authored_by: String,
    pub approved_by: Option<String>,
    pub created_at: String,
}

impl From<WorkflowRuleVersionView> for WorkflowRuleVersionPayload {
    fn from(v: WorkflowRuleVersionView) -> Self {
        Self {
            id: v.id,
            rule_id: v.rule_id,
            version_number: v.version_number,
            trigger_kind: v.trigger_kind,
            trigger_json: v.trigger_json,
            criteria_json: v.criteria_json,
            actions_json: v.actions_json,
            authored_by: v.authored_by,
            approved_by: v.approved_by,
            created_at: v.created_at,
        }
    }
}

#[derive(Debug, Serialize, TS)]
pub struct WorkflowRulePayload {
    pub id: String,
    pub office_id: Option<String>,
    pub slug: String,
    pub name: String,
    pub description: Option<String>,
    pub status: String,
    pub current_version_number: i64,
    pub active_version_number: Option<i64>,
    pub debounce_seconds: i64,
    pub max_recursion_depth: i64,
    pub created_by: String,
    pub created_at: String,
    pub updated_at: String,
    pub allowed_actions: Vec<String>,
    pub current_version: Option<WorkflowRuleVersionPayload>,
}

impl From<WorkflowRuleSummary> for WorkflowRulePayload {
    fn from(r: WorkflowRuleSummary) -> Self {
        Self {
            id: r.id,
            office_id: r.office_id,
            slug: r.slug,
            name: r.name,
            description: r.description,
            status: r.status.as_str().to_string(),
            current_version_number: r.current_version_number,
            active_version_number: r.active_version_number,
            debounce_seconds: r.debounce_seconds,
            max_recursion_depth: r.max_recursion_depth,
            created_by: r.created_by,
            created_at: r.created_at,
            updated_at: r.updated_at,
            allowed_actions: r.allowed_actions.into_iter().map(str::to_string).collect(),
            current_version: r.current_version.map(WorkflowRuleVersionPayload::from),
        }
    }
}

#[derive(Debug, Serialize, TS)]
pub struct WorkflowRulesOverviewPayload {
    pub global_status: GlobalAutomationStatusPayload,
    pub rules: Vec<WorkflowRulePayload>,
}

impl From<WorkflowRulesOverview> for WorkflowRulesOverviewPayload {
    fn from(o: WorkflowRulesOverview) -> Self {
        Self {
            global_status: o.global_status.into(),
            rules: o.rules.into_iter().map(WorkflowRulePayload::from).collect(),
        }
    }
}

#[derive(Debug, Serialize, TS)]
pub struct WorkflowStepPayload {
    pub id: String,
    pub step_index: i64,
    pub action_kind: String,
    pub status: String,
    pub attempts: i64,
    pub max_attempts: i64,
    pub delay_until: Option<String>,
    pub input_json: String,
    pub output_json: String,
    pub error_message: Option<String>,
    pub executed_command_id: Option<String>,
    pub updated_at: String,
}

impl From<WorkflowStepView> for WorkflowStepPayload {
    fn from(s: WorkflowStepView) -> Self {
        Self {
            id: s.id,
            step_index: s.step_index,
            action_kind: s.action_kind,
            status: s.status.as_str().to_string(),
            attempts: s.attempts,
            max_attempts: s.max_attempts,
            delay_until: s.delay_until,
            input_json: s.input_json,
            output_json: s.output_json,
            error_message: s.error_message,
            executed_command_id: s.executed_command_id,
            updated_at: s.updated_at,
        }
    }
}

#[derive(Debug, Serialize, TS)]
pub struct WorkflowRunPayload {
    pub id: String,
    pub rule_id: String,
    pub rule_name: String,
    pub rule_version_id: String,
    pub office_id: Option<String>,
    pub patient_id: Option<String>,
    pub trigger_event_id: Option<String>,
    pub trigger_cursor: Option<i64>,
    pub dedupe_key: String,
    pub recursion_depth: i64,
    pub status: String,
    pub trace_json: String,
    pub error_message: Option<String>,
    pub next_resume_at: Option<String>,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub allowed_actions: Vec<String>,
    pub steps: Vec<WorkflowStepPayload>,
}

impl From<WorkflowRunView> for WorkflowRunPayload {
    fn from(r: WorkflowRunView) -> Self {
        Self {
            id: r.id,
            rule_id: r.rule_id,
            rule_name: r.rule_name,
            rule_version_id: r.rule_version_id,
            office_id: r.office_id,
            patient_id: r.patient_id,
            trigger_event_id: r.trigger_event_id,
            trigger_cursor: r.trigger_cursor,
            dedupe_key: r.dedupe_key,
            recursion_depth: r.recursion_depth,
            status: r.status.as_str().to_string(),
            trace_json: r.trace_json,
            error_message: r.error_message,
            next_resume_at: r.next_resume_at,
            started_at: r.started_at,
            finished_at: r.finished_at,
            allowed_actions: r.allowed_actions.into_iter().map(str::to_string).collect(),
            steps: r.steps.into_iter().map(WorkflowStepPayload::from).collect(),
        }
    }
}

#[derive(Debug, Serialize, TS)]
pub struct WorkflowApprovalPayload {
    pub id: String,
    pub run_id: String,
    pub step_id: String,
    pub rule_id: String,
    pub rule_name: String,
    pub office_id: Option<String>,
    pub patient_id: Option<String>,
    pub proposed_action: String,
    pub proposed_payload_json: String,
    pub summary: String,
    pub status: String,
    pub requested_at: String,
    pub decided_by: Option<String>,
    pub decided_at: Option<String>,
    pub decision_note: Option<String>,
    pub allowed_actions: Vec<String>,
}

impl From<WorkflowApprovalView> for WorkflowApprovalPayload {
    fn from(a: WorkflowApprovalView) -> Self {
        Self {
            id: a.id,
            run_id: a.run_id,
            step_id: a.step_id,
            rule_id: a.rule_id,
            rule_name: a.rule_name,
            office_id: a.office_id,
            patient_id: a.patient_id,
            proposed_action: a.proposed_action,
            proposed_payload_json: a.proposed_payload_json,
            summary: a.summary,
            status: a.status.as_str().to_string(),
            requested_at: a.requested_at,
            decided_by: a.decided_by,
            decided_at: a.decided_at,
            decision_note: a.decision_note,
            allowed_actions: a.allowed_actions.into_iter().map(str::to_string).collect(),
        }
    }
}

#[derive(Debug, Serialize, TS)]
pub struct WorkflowAlertPayload {
    pub id: String,
    pub rule_id: String,
    pub run_id: String,
    pub office_id: Option<String>,
    pub patient_id: Option<String>,
    pub appointment_id: Option<String>,
    pub severity: String,
    pub title: String,
    pub body: String,
    pub status: String,
    pub created_at: String,
    pub acknowledged_by: Option<String>,
    pub acknowledged_at: Option<String>,
    pub acknowledgment_note: Option<String>,
    pub allowed_actions: Vec<String>,
}

impl From<WorkflowAlertView> for WorkflowAlertPayload {
    fn from(a: WorkflowAlertView) -> Self {
        Self {
            id: a.id,
            rule_id: a.rule_id,
            run_id: a.run_id,
            office_id: a.office_id,
            patient_id: a.patient_id,
            appointment_id: a.appointment_id,
            severity: a.severity,
            title: a.title,
            body: a.body,
            status: a.status.as_str().to_string(),
            created_at: a.created_at,
            acknowledged_by: a.acknowledged_by,
            acknowledged_at: a.acknowledged_at,
            acknowledgment_note: a.acknowledgment_note,
            allowed_actions: a.allowed_actions.into_iter().map(str::to_string).collect(),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct WorkflowPreviewSamplePayload {
    pub entity_kind: String,
    pub entity_id: String,
    pub office_id: Option<String>,
    pub patient_id: Option<String>,
    pub matched: bool,
    pub trace: EvaluationTrace,
    pub planned_actions: Vec<Value>,
}

impl From<WorkflowPreviewSample> for WorkflowPreviewSamplePayload {
    fn from(s: WorkflowPreviewSample) -> Self {
        Self {
            entity_kind: s.entity_kind,
            entity_id: s.entity_id,
            office_id: s.office_id,
            patient_id: s.patient_id,
            matched: s.matched,
            trace: s.trace,
            planned_actions: s.planned_actions,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct WorkflowPreviewPayload {
    pub evaluated_count: usize,
    pub matched_count: usize,
    pub samples: Vec<WorkflowPreviewSamplePayload>,
}

impl From<WorkflowPreviewResult> for WorkflowPreviewPayload {
    fn from(r: WorkflowPreviewResult) -> Self {
        Self {
            evaluated_count: r.evaluated_count,
            matched_count: r.matched_count,
            samples: r
                .samples
                .into_iter()
                .map(WorkflowPreviewSamplePayload::from)
                .collect(),
        }
    }
}

#[derive(Debug, Serialize, TS)]
pub struct RulePackImportPreviewPayload {
    pub schema_valid: bool,
    pub valid_rule_count: usize,
    pub warnings: Vec<String>,
    pub conflicts: Vec<String>,
    pub missing_dependencies: Vec<String>,
}

impl From<RulePackImportPreview> for RulePackImportPreviewPayload {
    fn from(p: RulePackImportPreview) -> Self {
        Self {
            schema_valid: p.schema_valid,
            valid_rule_count: p.valid_rule_count,
            warnings: p.warnings,
            conflicts: p.conflicts,
            missing_dependencies: p.missing_dependencies,
        }
    }
}

#[derive(Debug, Serialize, TS)]
pub struct RulePackImportResultPayload {
    pub imported_rule_ids: Vec<String>,
    pub warnings: Vec<String>,
    pub conflicts: Vec<String>,
    pub missing_dependencies: Vec<String>,
}

impl From<RulePackImportResult> for RulePackImportResultPayload {
    fn from(r: RulePackImportResult) -> Self {
        Self {
            imported_rule_ids: r.imported_rule_ids,
            warnings: r.warnings,
            conflicts: r.conflicts,
            missing_dependencies: r.missing_dependencies,
        }
    }
}
