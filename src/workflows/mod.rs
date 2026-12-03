pub mod actions;
pub mod criteria;
pub mod packs;
pub mod preview;
pub mod runner;

use prakari_rules::workflow_rule_lifecycle::{
    WorkflowRuleEvent, WorkflowRuleRefusal, WorkflowRuleState,
    allowed_actions as rule_allowed_actions, transition as rule_transition,
};
use prakari_rules::workflow_run_lifecycle::{
    WorkflowApprovalEvent, WorkflowApprovalState, WorkflowRunEvent, WorkflowRunState,
    WorkflowStepState, allowed_actions as run_allowed_actions, approval_allowed_actions,
    approval_transition, transition as run_transition,
};
use rusqlite::{OptionalExtension, params};

use crate::commands::{self, CommandError, CommandRequest, ReadTarget, Reader};
use crate::dates::instant_text;
use crate::db::Db;
use crate::ids::new_ulid;
use crate::permissions::{Access, Permission};
use crate::workflows::criteria::{RuleSpec, validate_rule_spec};

const LIST_WORKFLOW_RUNS: &str = "list_workflow_runs";
const GET_WORKFLOW_RUN: &str = "get_workflow_run";
const LIST_WORKFLOW_RULES: &str = "list_workflow_rules";
const LIST_WORKFLOW_RULE_VERSIONS: &str = "list_workflow_rule_versions";
const LIST_WORKFLOW_APPROVALS: &str = "list_workflow_approvals";
const CREATE_WORKFLOW_RULE_DRAFT: &str = "create_workflow_rule_draft";
const SAVE_WORKFLOW_RULE_VERSION: &str = "save_workflow_rule_version";
const SUBMIT_RULE_FOR_APPROVAL: &str = "submit_rule_for_approval";
const APPROVE_AND_ACTIVATE_RULE_VERSION: &str = "approve_and_activate_rule_version";
const PAUSE_WORKFLOW_RULE: &str = "pause_workflow_rule";
const RESUME_WORKFLOW_RULE: &str = "resume_workflow_rule";
const ROLLBACK_WORKFLOW_RULE_VERSION: &str = "rollback_workflow_rule_version";
const SET_GLOBAL_AUTOMATION_PAUSE: &str = "set_global_automation_pause";
const RESOLVE_WORKFLOW_APPROVAL: &str = "resolve_workflow_approval";

const WORKFLOW_RULE_TABLE: &str = "workflow_rule";
const WORKFLOW_SETTING_TABLE: &str = "workflow_setting";
const WORKFLOW_APPROVAL_TABLE: &str = "workflow_approval";

#[derive(Debug)]
pub enum WorkflowError {
    BlankSlug,
    BlankName,
    InvalidDebounce,
    InvalidRecursionDepth,
    InvalidSpec(Vec<String>),
    DuplicateSlug,
    UnknownOffice,
    UnknownRule,
    UnknownVersion,
    UnknownApproval,
    RuleRefusal(WorkflowRuleRefusal),
    ApprovalAlreadyDecided,
    InvalidRulePack(String),
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for WorkflowError {
    fn from(err: rusqlite::Error) -> Self {
        Self::Database(err)
    }
}

impl From<WorkflowError> for CommandError {
    fn from(err: WorkflowError) -> Self {
        match err {
            WorkflowError::Database(db) => CommandError::Database(db),
            other => CommandError::Workflow(other),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewWorkflowRuleDraft<'a> {
    pub slug: &'a str,
    pub name: &'a str,
    pub description: Option<&'a str>,
    pub office_id: Option<&'a str>,
    pub debounce_seconds: i64,
    pub max_recursion_depth: i64,
    pub spec: &'a RuleSpec,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowRuleVersionView {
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowRuleSummary {
    pub id: String,
    pub office_id: Option<String>,
    pub slug: String,
    pub name: String,
    pub description: Option<String>,
    pub status: WorkflowRuleState,
    pub current_version_number: i64,
    pub active_version_number: Option<i64>,
    pub debounce_seconds: i64,
    pub max_recursion_depth: i64,
    pub created_by: String,
    pub created_at: String,
    pub updated_at: String,
    pub allowed_actions: Vec<&'static str>,
    pub current_version: Option<WorkflowRuleVersionView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlobalAutomationStatus {
    pub global_paused: bool,
    pub paused_reason: Option<String>,
    pub paused_by: Option<String>,
    pub paused_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowRulesOverview {
    pub global_status: GlobalAutomationStatus,
    pub rules: Vec<WorkflowRuleSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowApprovalView {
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
    pub status: WorkflowApprovalState,
    pub requested_at: String,
    pub decided_by: Option<String>,
    pub decided_at: Option<String>,
    pub decision_note: Option<String>,
    pub allowed_actions: Vec<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowStepView {
    pub id: String,
    pub step_index: i64,
    pub action_kind: String,
    pub status: WorkflowStepState,
    pub attempts: i64,
    pub max_attempts: i64,
    pub delay_until: Option<String>,
    pub input_json: String,
    pub output_json: String,
    pub error_message: Option<String>,
    pub executed_command_id: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowRunView {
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
    pub status: WorkflowRunState,
    pub trace_json: String,
    pub error_message: Option<String>,
    pub next_resume_at: Option<String>,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub allowed_actions: Vec<&'static str>,
    pub steps: Vec<WorkflowStepView>,
}

pub fn list_workflow_rules(
    db: &Db,
    reader: &Reader,
) -> Result<WorkflowRulesOverview, CommandError> {
    commands::read(
        db,
        reader,
        LIST_WORKFLOW_RULES,
        Access {
            permission: Permission::SetupOffice,
            office_id: None,
        },
        ReadTarget::Query,
        |db| -> Result<WorkflowRulesOverview, rusqlite::Error> {
            let global_status = load_global_status(db)?;
            let mut stmt = db.conn().prepare(
                "SELECT id, office_id, slug, name, description, status, \
                        current_version_number, active_version_number, \
                        debounce_seconds, max_recursion_depth, created_by, created_at, updated_at \
                 FROM workflow_rule \
                 ORDER BY updated_at DESC, id DESC",
            )?;
            let mut rules: Vec<WorkflowRuleSummary> = stmt
                .query_map([], map_rule_row)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for rule in &mut rules {
                let ver_num = rule
                    .active_version_number
                    .unwrap_or(rule.current_version_number);
                rule.current_version = load_rule_version(db, &rule.id, ver_num)?;
            }
            Ok(WorkflowRulesOverview {
                global_status,
                rules,
            })
        },
    )
}

pub fn list_workflow_rule_versions(
    db: &Db,
    reader: &Reader,
    rule_id: &str,
) -> Result<Option<Vec<WorkflowRuleVersionView>>, CommandError> {
    commands::read(
        db,
        reader,
        LIST_WORKFLOW_RULE_VERSIONS,
        Access {
            permission: Permission::SetupOffice,
            office_id: None,
        },
        ReadTarget::Query,
        |db| -> Result<Option<Vec<WorkflowRuleVersionView>>, rusqlite::Error> {
            let exists: bool = db.conn().query_row(
                "SELECT EXISTS(SELECT 1 FROM workflow_rule WHERE id = ?1)",
                [rule_id],
                |row| row.get(0),
            )?;
            if !exists {
                return Ok(None);
            }
            let mut stmt = db.conn().prepare(
                "SELECT id, rule_id, version_number, trigger_kind, trigger_json, criteria_json, \
                        actions_json, authored_by, approved_by, created_at \
                 FROM workflow_rule_version \
                 WHERE rule_id = ?1 \
                 ORDER BY version_number DESC",
            )?;
            let versions = stmt
                .query_map([rule_id], map_version_row)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(Some(versions))
        },
    )
}

pub fn list_workflow_approvals(
    db: &Db,
    reader: &Reader,
    pending_only: bool,
) -> Result<Vec<WorkflowApprovalView>, CommandError> {
    commands::read(
        db,
        reader,
        LIST_WORKFLOW_APPROVALS,
        Access {
            permission: Permission::SetupOffice,
            office_id: None,
        },
        ReadTarget::Query,
        |db| -> Result<Vec<WorkflowApprovalView>, rusqlite::Error> {
            let mut stmt = db.conn().prepare(
                "SELECT a.id, a.run_id, a.step_id, a.rule_id, wr.name, a.office_id, a.patient_id, \
                        a.proposed_action, a.proposed_payload_json, a.summary, a.status, \
                        a.requested_at, a.decided_by, a.decided_at, a.decision_note \
                 FROM workflow_approval a \
                 JOIN workflow_rule wr ON wr.id = a.rule_id \
                 WHERE (?1 = 0 OR a.status = ?2) \
                 ORDER BY a.requested_at DESC, a.id DESC \
                 LIMIT 200",
            )?;
            stmt.query_map(
                params![
                    i64::from(pending_only),
                    WorkflowApprovalState::Pending.as_str(),
                ],
                map_approval_row,
            )?
            .collect()
        },
    )
}

pub fn create_workflow_rule_draft(
    db: &Db,
    request: &CommandRequest,
    input: &NewWorkflowRuleDraft,
) -> Result<WorkflowRuleSummary, CommandError> {
    let rule_id = commands::run_refusable(
        db,
        CREATE_WORKFLOW_RULE_DRAFT,
        request,
        Access {
            permission: Permission::SetupOffice,
            office_id: input.office_id,
        },
        None,
        |db, command_id| -> Result<String, WorkflowError> {
            let slug = input.slug.trim();
            if slug.is_empty() {
                return Err(WorkflowError::BlankSlug);
            }
            let name = input.name.trim();
            if name.is_empty() {
                return Err(WorkflowError::BlankName);
            }
            if !(0..=86400).contains(&input.debounce_seconds) {
                return Err(WorkflowError::InvalidDebounce);
            }
            if !(1..=10).contains(&input.max_recursion_depth) {
                return Err(WorkflowError::InvalidRecursionDepth);
            }
            if let Err(errors) = validate_rule_spec(input.spec) {
                return Err(WorkflowError::InvalidSpec(errors));
            }
            if let Some(oid) = input.office_id {
                let exists: bool = db.conn().query_row(
                    "SELECT EXISTS(SELECT 1 FROM office WHERE id = ?1)",
                    [oid],
                    |row| row.get(0),
                )?;
                if !exists {
                    return Err(WorkflowError::UnknownOffice);
                }
            }
            let practice_id: String =
                db.conn()
                    .query_row("SELECT id FROM practice ORDER BY id LIMIT 1", [], |row| {
                        row.get(0)
                    })?;
            let dup: bool = db.conn().query_row(
                "SELECT EXISTS(SELECT 1 FROM workflow_rule WHERE practice_id = ?1 AND slug = ?2)",
                params![practice_id, slug],
                |row| row.get(0),
            )?;
            if dup {
                return Err(WorkflowError::DuplicateSlug);
            }
            let rule_id = new_ulid(db)?;
            let version_id = new_ulid(db)?;
            let now = instant_text(db.now_utc());
            let clean_desc = input.description.map(str::trim).filter(|s| !s.is_empty());
            db.conn().execute(
                "INSERT INTO workflow_rule \
                 (id, practice_id, office_id, slug, name, description, status, \
                  current_version_number, active_version_number, debounce_seconds, \
                  max_recursion_depth, created_by, created_at, updated_at, command_id) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1, NULL, ?8, ?9, ?10, ?11, ?11, ?12)",
                params![
                    rule_id,
                    practice_id,
                    input.office_id,
                    slug,
                    name,
                    clean_desc,
                    WorkflowRuleState::Draft.as_str(),
                    input.debounce_seconds,
                    input.max_recursion_depth,
                    request.user_id,
                    now,
                    command_id.id(),
                ],
            )?;
            db.conn().execute(
                "INSERT INTO workflow_rule_version \
                 (id, rule_id, version_number, trigger_kind, trigger_json, criteria_json, \
                  actions_json, authored_by, approved_by, created_at, command_id) \
                 VALUES (?1, ?2, 1, ?3, ?4, ?5, ?6, ?7, NULL, ?8, ?9)",
                params![
                    version_id,
                    rule_id,
                    input.spec.trigger.kind_str(),
                    serde_json::to_string(&input.spec.trigger).unwrap_or_else(|_| "{}".to_string()),
                    serde_json::to_string(&input.spec.criteria)
                        .unwrap_or_else(|_| "{}".to_string()),
                    serde_json::to_string(&input.spec.actions).unwrap_or_else(|_| "[]".to_string()),
                    request.user_id,
                    now,
                    command_id.id(),
                ],
            )?;
            commands::audit_success(
                db,
                request,
                CREATE_WORKFLOW_RULE_DRAFT,
                WORKFLOW_RULE_TABLE,
                &rule_id,
                None,
                command_id.id(),
            )?;
            Ok(rule_id)
        },
    )?;
    load_rule_summary_by_id(db, &rule_id).map_err(CommandError::Database)
}

pub fn save_workflow_rule_version(
    db: &Db,
    request: &CommandRequest,
    rule_id: &str,
    spec: &RuleSpec,
) -> Result<WorkflowRuleSummary, CommandError> {
    commands::run_refusable(
        db,
        SAVE_WORKFLOW_RULE_VERSION,
        request,
        Access {
            permission: Permission::SetupOffice,
            office_id: None,
        },
        None,
        |db, command_id| -> Result<String, WorkflowError> {
            if let Err(errors) = validate_rule_spec(spec) {
                return Err(WorkflowError::InvalidSpec(errors));
            }
            let current_ver: Option<(String, i64)> = db
                .conn()
                .query_row(
                    "SELECT status, current_version_number FROM workflow_rule WHERE id = ?1",
                    [rule_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            let Some((status_raw, current_num)) = current_ver else {
                return Err(WorkflowError::UnknownRule);
            };
            if WorkflowRuleState::parse(&status_raw) == Some(WorkflowRuleState::Archived) {
                return Err(WorkflowError::RuleRefusal(
                    WorkflowRuleRefusal::AlreadyArchived,
                ));
            }
            let next_num = current_num + 1;
            let version_id = new_ulid(db)?;
            let now = instant_text(db.now_utc());
            db.conn().execute(
                "INSERT INTO workflow_rule_version \
                 (id, rule_id, version_number, trigger_kind, trigger_json, criteria_json, \
                  actions_json, authored_by, approved_by, created_at, command_id) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, ?9, ?10)",
                params![
                    version_id,
                    rule_id,
                    next_num,
                    spec.trigger.kind_str(),
                    serde_json::to_string(&spec.trigger).unwrap_or_else(|_| "{}".to_string()),
                    serde_json::to_string(&spec.criteria).unwrap_or_else(|_| "{}".to_string()),
                    serde_json::to_string(&spec.actions).unwrap_or_else(|_| "[]".to_string()),
                    request.user_id,
                    now,
                    command_id.id(),
                ],
            )?;
            db.conn().execute(
                "UPDATE workflow_rule SET current_version_number = ?1, updated_at = ?2, command_id = ?3 \
                 WHERE id = ?4",
                params![next_num, now, command_id.id(), rule_id],
            )?;
            commands::audit_success(
                db,
                request,
                SAVE_WORKFLOW_RULE_VERSION,
                WORKFLOW_RULE_TABLE,
                rule_id,
                None,
                command_id.id(),
            )?;
            Ok(version_id)
        },
    )?;
    load_rule_summary_by_id(db, rule_id).map_err(CommandError::Database)
}

pub fn submit_rule_for_approval(
    db: &Db,
    request: &CommandRequest,
    rule_id: &str,
) -> Result<WorkflowRuleSummary, CommandError> {
    transition_rule_state(
        db,
        request,
        rule_id,
        SUBMIT_RULE_FOR_APPROVAL,
        WorkflowRuleEvent::SubmitForApproval,
        None,
    )
}

pub fn approve_and_activate_rule_version(
    db: &Db,
    request: &CommandRequest,
    rule_id: &str,
    version_number: Option<i64>,
) -> Result<WorkflowRuleSummary, CommandError> {
    commands::run_refusable(
        db,
        APPROVE_AND_ACTIVATE_RULE_VERSION,
        request,
        Access {
            permission: Permission::SetupOffice,
            office_id: None,
        },
        None,
        |db, command_id| -> Result<String, WorkflowError> {
            let row: Option<(String, i64)> = db
                .conn()
                .query_row(
                    "SELECT status, current_version_number FROM workflow_rule WHERE id = ?1",
                    [rule_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            let Some((status_raw, current_num)) = row else {
                return Err(WorkflowError::UnknownRule);
            };
            let current = WorkflowRuleState::parse(&status_raw).unwrap_or(WorkflowRuleState::Draft);
            let event = match current {
                WorkflowRuleState::PendingApproval => WorkflowRuleEvent::Approve,
                WorkflowRuleState::Paused => WorkflowRuleEvent::Resume,
                _ => WorkflowRuleEvent::Activate,
            };
            let next = rule_transition(current, event).map_err(WorkflowError::RuleRefusal)?;
            let target_ver = version_number.unwrap_or(current_num);
            let ver_exists: bool = db.conn().query_row(
                "SELECT EXISTS(SELECT 1 FROM workflow_rule_version WHERE rule_id = ?1 AND version_number = ?2)",
                params![rule_id, target_ver],
                |row| row.get(0),
            )?;
            if !ver_exists {
                return Err(WorkflowError::UnknownVersion);
            }
            let now = instant_text(db.now_utc());
            db.conn().execute(
                "UPDATE workflow_rule \
                 SET status = ?1, active_version_number = ?2, updated_at = ?3, command_id = ?4 \
                 WHERE id = ?5",
                params![next.as_str(), target_ver, now, command_id.id(), rule_id],
            )?;
            commands::audit_success(
                db,
                request,
                APPROVE_AND_ACTIVATE_RULE_VERSION,
                WORKFLOW_RULE_TABLE,
                rule_id,
                None,
                command_id.id(),
            )?;
            Ok(rule_id.to_string())
        },
    )?;
    load_rule_summary_by_id(db, rule_id).map_err(CommandError::Database)
}

pub fn pause_workflow_rule(
    db: &Db,
    request: &CommandRequest,
    rule_id: &str,
) -> Result<WorkflowRuleSummary, CommandError> {
    transition_rule_state(
        db,
        request,
        rule_id,
        PAUSE_WORKFLOW_RULE,
        WorkflowRuleEvent::Pause,
        None,
    )
}

pub fn resume_workflow_rule(
    db: &Db,
    request: &CommandRequest,
    rule_id: &str,
) -> Result<WorkflowRuleSummary, CommandError> {
    transition_rule_state(
        db,
        request,
        rule_id,
        RESUME_WORKFLOW_RULE,
        WorkflowRuleEvent::Resume,
        None,
    )
}

pub fn rollback_workflow_rule_version(
    db: &Db,
    request: &CommandRequest,
    rule_id: &str,
    target_version_number: i64,
) -> Result<WorkflowRuleSummary, CommandError> {
    transition_rule_state(
        db,
        request,
        rule_id,
        ROLLBACK_WORKFLOW_RULE_VERSION,
        WorkflowRuleEvent::Rollback,
        Some(target_version_number),
    )
}

fn transition_rule_state(
    db: &Db,
    request: &CommandRequest,
    rule_id: &str,
    op_name: &str,
    event: WorkflowRuleEvent,
    rollback_version: Option<i64>,
) -> Result<WorkflowRuleSummary, CommandError> {
    commands::run_refusable(
        db,
        op_name,
        request,
        Access {
            permission: Permission::SetupOffice,
            office_id: None,
        },
        None,
        |db, command_id| -> Result<String, WorkflowError> {
            let status_raw: Option<String> = db
                .conn()
                .query_row(
                    "SELECT status FROM workflow_rule WHERE id = ?1",
                    [rule_id],
                    |row| row.get(0),
                )
                .optional()?;
            let Some(status_raw) = status_raw else {
                return Err(WorkflowError::UnknownRule);
            };
            let current = WorkflowRuleState::parse(&status_raw).unwrap_or(WorkflowRuleState::Draft);
            let next = rule_transition(current, event).map_err(WorkflowError::RuleRefusal)?;
            if let Some(target_ver) = rollback_version {
                let exists: bool = db.conn().query_row(
                    "SELECT EXISTS(SELECT 1 FROM workflow_rule_version WHERE rule_id = ?1 AND version_number = ?2)",
                    params![rule_id, target_ver],
                    |row| row.get(0),
                )?;
                if !exists {
                    return Err(WorkflowError::UnknownVersion);
                }
            }
            let now = instant_text(db.now_utc());
            if let Some(target_ver) = rollback_version {
                db.conn().execute(
                    "UPDATE workflow_rule \
                     SET status = ?1, active_version_number = ?2, updated_at = ?3, command_id = ?4 \
                     WHERE id = ?5",
                    params![next.as_str(), target_ver, now, command_id.id(), rule_id],
                )?;
            } else {
                db.conn().execute(
                    "UPDATE workflow_rule SET status = ?1, updated_at = ?2, command_id = ?3 WHERE id = ?4",
                    params![next.as_str(), now, command_id.id(), rule_id],
                )?;
            }
            commands::audit_success(
                db,
                request,
                op_name,
                WORKFLOW_RULE_TABLE,
                rule_id,
                None,
                command_id.id(),
            )?;
            Ok(rule_id.to_string())
        },
    )?;
    load_rule_summary_by_id(db, rule_id).map_err(CommandError::Database)
}

pub fn set_global_automation_pause(
    db: &Db,
    request: &CommandRequest,
    paused: bool,
    reason: Option<&str>,
) -> Result<GlobalAutomationStatus, CommandError> {
    commands::run_refusable(
        db,
        SET_GLOBAL_AUTOMATION_PAUSE,
        request,
        Access {
            permission: Permission::SetupOffice,
            office_id: None,
        },
        None,
        |db, command_id| -> Result<String, WorkflowError> {
            let practice_id: String =
                db.conn()
                    .query_row("SELECT id FROM practice ORDER BY id LIMIT 1", [], |row| {
                        row.get(0)
                    })?;
            let now = instant_text(db.now_utc());
            let (paused_reason, paused_by, paused_at) = if paused {
                (
                    reason.map(str::trim).filter(|s| !s.is_empty()),
                    Some(request.user_id),
                    Some(now.as_str()),
                )
            } else {
                (None, None, None)
            };
            db.conn().execute(
                "INSERT INTO workflow_setting \
                 (practice_id, global_paused, paused_reason, paused_by, paused_at, updated_at, command_id) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
                 ON CONFLICT(practice_id) DO UPDATE SET \
                   global_paused = excluded.global_paused, \
                   paused_reason = excluded.paused_reason, \
                   paused_by = excluded.paused_by, \
                   paused_at = excluded.paused_at, \
                   updated_at = excluded.updated_at, \
                   command_id = excluded.command_id",
                params![
                    practice_id,
                    i64::from(paused),
                    paused_reason,
                    paused_by,
                    paused_at,
                    now,
                    command_id.id(),
                ],
            )?;
            commands::audit_success(
                db,
                request,
                SET_GLOBAL_AUTOMATION_PAUSE,
                WORKFLOW_SETTING_TABLE,
                &practice_id,
                None,
                command_id.id(),
            )?;
            Ok(practice_id)
        },
    )?;
    load_global_status(db).map_err(CommandError::Database)
}

pub fn resolve_workflow_approval(
    db: &Db,
    request: &CommandRequest,
    approval_id: &str,
    approve: bool,
    note: Option<&str>,
) -> Result<WorkflowApprovalView, CommandError> {
    commands::run_refusable(
        db,
        RESOLVE_WORKFLOW_APPROVAL,
        request,
        Access {
            permission: Permission::SetupOffice,
            office_id: None,
        },
        None,
        |db, command_id| -> Result<String, WorkflowError> {
            let row: Option<(String, String, Option<String>)> = db
                .conn()
                .query_row(
                    "SELECT run_id, status, patient_id FROM workflow_approval WHERE id = ?1",
                    [approval_id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()?;
            let Some((run_id, status_raw, patient_id)) = row else {
                return Err(WorkflowError::UnknownApproval);
            };
            let current =
                WorkflowApprovalState::parse(&status_raw).unwrap_or(WorkflowApprovalState::Pending);
            let event = if approve {
                WorkflowApprovalEvent::Approve
            } else {
                WorkflowApprovalEvent::Reject
            };
            let next_approval = approval_transition(current, event)
                .map_err(|_| WorkflowError::ApprovalAlreadyDecided)?;
            let now = instant_text(db.now_utc());
            let clean_note = note.map(str::trim).filter(|s| !s.is_empty());
            db.conn().execute(
                "UPDATE workflow_approval \
                 SET status = ?1, decided_by = ?2, decided_at = ?3, decision_note = ?4, executed_command_id = ?5 \
                 WHERE id = ?6",
                params![
                    next_approval.as_str(),
                    request.user_id,
                    now,
                    clean_note,
                    command_id.id(),
                    approval_id,
                ],
            )?;
            let next_run = if approve {
                let running = run_transition(
                    WorkflowRunState::AwaitingApproval,
                    WorkflowRunEvent::Approve,
                )
                .unwrap_or(WorkflowRunState::Running);
                run_transition(running, WorkflowRunEvent::Complete)
                    .unwrap_or(WorkflowRunState::Completed)
            } else {
                run_transition(WorkflowRunState::AwaitingApproval, WorkflowRunEvent::Reject)
                    .unwrap_or(WorkflowRunState::Cancelled)
            };
            db.conn().execute(
                "UPDATE workflow_run SET status = ?1, finished_at = ?2 WHERE id = ?3",
                params![next_run.as_str(), now, run_id],
            )?;
            commands::audit_success(
                db,
                request,
                RESOLVE_WORKFLOW_APPROVAL,
                WORKFLOW_APPROVAL_TABLE,
                approval_id,
                patient_id.as_deref(),
                command_id.id(),
            )?;
            Ok(approval_id.to_string())
        },
    )?;
    load_approval_by_id(db, approval_id).map_err(CommandError::Database)
}

pub fn list_workflow_runs(
    db: &Db,
    reader: &Reader,
    rule_id: Option<&str>,
    limit: usize,
) -> Result<Vec<WorkflowRunView>, CommandError> {
    let clamped = limit.clamp(1, 200) as i64;
    commands::read(
        db,
        reader,
        LIST_WORKFLOW_RUNS,
        Access {
            permission: Permission::SetupOffice,
            office_id: None,
        },
        ReadTarget::Query,
        |db| -> Result<Vec<WorkflowRunView>, rusqlite::Error> {
            let mut stmt = db.conn().prepare(
                "SELECT r.id, r.rule_id, wr.name, r.rule_version_id, r.office_id, r.patient_id, \
                        r.trigger_event_id, r.trigger_cursor, r.dedupe_key, r.recursion_depth, \
                        r.status, r.trace_json, r.error_message, r.next_resume_at, r.started_at, r.finished_at \
                 FROM workflow_run r \
                 JOIN workflow_rule wr ON wr.id = r.rule_id \
                 WHERE (?1 IS NULL OR r.rule_id = ?1) \
                 ORDER BY r.started_at DESC, r.id DESC \
                 LIMIT ?2",
            )?;
            let mut runs: Vec<WorkflowRunView> = stmt
                .query_map(params![rule_id, clamped], map_run_row)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for run in &mut runs {
                run.steps = load_run_steps(db, &run.id)?;
            }
            Ok(runs)
        },
    )
}

pub fn get_workflow_run(
    db: &Db,
    reader: &Reader,
    run_id: &str,
) -> Result<Option<WorkflowRunView>, CommandError> {
    commands::read(
        db,
        reader,
        GET_WORKFLOW_RUN,
        Access {
            permission: Permission::SetupOffice,
            office_id: None,
        },
        ReadTarget::Query,
        |db| -> Result<Option<WorkflowRunView>, rusqlite::Error> {
            let mut run = db
                .conn()
                .query_row(
                    "SELECT r.id, r.rule_id, wr.name, r.rule_version_id, r.office_id, r.patient_id, \
                            r.trigger_event_id, r.trigger_cursor, r.dedupe_key, r.recursion_depth, \
                            r.status, r.trace_json, r.error_message, r.next_resume_at, r.started_at, r.finished_at \
                     FROM workflow_run r \
                     JOIN workflow_rule wr ON wr.id = r.rule_id \
                     WHERE r.id = ?1",
                    [run_id],
                    map_run_row,
                )
                .optional()?;
            if let Some(ref mut r) = run {
                r.steps = load_run_steps(db, &r.id)?;
            }
            Ok(run)
        },
    )
}

fn load_global_status(db: &Db) -> rusqlite::Result<GlobalAutomationStatus> {
    let row = db
        .conn()
        .query_row(
            "SELECT global_paused, paused_reason, paused_by, paused_at FROM workflow_setting LIMIT 1",
            [],
            |row| {
                Ok(GlobalAutomationStatus {
                    global_paused: row.get::<_, i64>(0)? == 1,
                    paused_reason: row.get(1)?,
                    paused_by: row.get(2)?,
                    paused_at: row.get(3)?,
                })
            },
        )
        .optional()?;
    Ok(row.unwrap_or(GlobalAutomationStatus {
        global_paused: false,
        paused_reason: None,
        paused_by: None,
        paused_at: None,
    }))
}

fn load_rule_summary_by_id(db: &Db, rule_id: &str) -> rusqlite::Result<WorkflowRuleSummary> {
    let mut rule = db.conn().query_row(
        "SELECT id, office_id, slug, name, description, status, \
                current_version_number, active_version_number, \
                debounce_seconds, max_recursion_depth, created_by, created_at, updated_at \
         FROM workflow_rule WHERE id = ?1",
        [rule_id],
        map_rule_row,
    )?;
    let ver_num = rule
        .active_version_number
        .unwrap_or(rule.current_version_number);
    rule.current_version = load_rule_version(db, &rule.id, ver_num)?;
    Ok(rule)
}

fn load_rule_version(
    db: &Db,
    rule_id: &str,
    version_number: i64,
) -> rusqlite::Result<Option<WorkflowRuleVersionView>> {
    db.conn()
        .query_row(
            "SELECT id, rule_id, version_number, trigger_kind, trigger_json, criteria_json, \
                    actions_json, authored_by, approved_by, created_at \
             FROM workflow_rule_version \
             WHERE rule_id = ?1 AND version_number = ?2",
            params![rule_id, version_number],
            map_version_row,
        )
        .optional()
}

fn load_approval_by_id(db: &Db, approval_id: &str) -> rusqlite::Result<WorkflowApprovalView> {
    db.conn().query_row(
        "SELECT a.id, a.run_id, a.step_id, a.rule_id, wr.name, a.office_id, a.patient_id, \
                a.proposed_action, a.proposed_payload_json, a.summary, a.status, \
                a.requested_at, a.decided_by, a.decided_at, a.decision_note \
         FROM workflow_approval a \
         JOIN workflow_rule wr ON wr.id = a.rule_id \
         WHERE a.id = ?1",
        [approval_id],
        map_approval_row,
    )
}

fn map_rule_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<WorkflowRuleSummary> {
    let status_raw: String = row.get(5)?;
    let status = WorkflowRuleState::parse(&status_raw).unwrap_or(WorkflowRuleState::Draft);
    Ok(WorkflowRuleSummary {
        id: row.get(0)?,
        office_id: row.get(1)?,
        slug: row.get(2)?,
        name: row.get(3)?,
        description: row.get(4)?,
        status,
        current_version_number: row.get(6)?,
        active_version_number: row.get(7)?,
        debounce_seconds: row.get(8)?,
        max_recursion_depth: row.get(9)?,
        created_by: row.get(10)?,
        created_at: row.get(11)?,
        updated_at: row.get(12)?,
        allowed_actions: rule_allowed_actions(status)
            .into_iter()
            .map(|a| a.as_str())
            .collect(),
        current_version: None,
    })
}

fn map_version_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<WorkflowRuleVersionView> {
    Ok(WorkflowRuleVersionView {
        id: row.get(0)?,
        rule_id: row.get(1)?,
        version_number: row.get(2)?,
        trigger_kind: row.get(3)?,
        trigger_json: row.get(4)?,
        criteria_json: row.get(5)?,
        actions_json: row.get(6)?,
        authored_by: row.get(7)?,
        approved_by: row.get(8)?,
        created_at: row.get(9)?,
    })
}

fn map_approval_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<WorkflowApprovalView> {
    let status_raw: String = row.get(10)?;
    let status =
        WorkflowApprovalState::parse(&status_raw).unwrap_or(WorkflowApprovalState::Pending);
    Ok(WorkflowApprovalView {
        id: row.get(0)?,
        run_id: row.get(1)?,
        step_id: row.get(2)?,
        rule_id: row.get(3)?,
        rule_name: row.get(4)?,
        office_id: row.get(5)?,
        patient_id: row.get(6)?,
        proposed_action: row.get(7)?,
        proposed_payload_json: row.get(8)?,
        summary: row.get(9)?,
        status,
        requested_at: row.get(11)?,
        decided_by: row.get(12)?,
        decided_at: row.get(13)?,
        decision_note: row.get(14)?,
        allowed_actions: approval_allowed_actions(status)
            .into_iter()
            .map(|a| a.as_str())
            .collect(),
    })
}

fn map_run_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<WorkflowRunView> {
    let status_raw: String = row.get(10)?;
    let status = WorkflowRunState::parse(&status_raw).unwrap_or(WorkflowRunState::Failed);
    Ok(WorkflowRunView {
        id: row.get(0)?,
        rule_id: row.get(1)?,
        rule_name: row.get(2)?,
        rule_version_id: row.get(3)?,
        office_id: row.get(4)?,
        patient_id: row.get(5)?,
        trigger_event_id: row.get(6)?,
        trigger_cursor: row.get(7)?,
        dedupe_key: row.get(8)?,
        recursion_depth: row.get(9)?,
        status,
        trace_json: row.get(11)?,
        error_message: row.get(12)?,
        next_resume_at: row.get(13)?,
        started_at: row.get(14)?,
        finished_at: row.get(15)?,
        allowed_actions: run_allowed_actions(status)
            .into_iter()
            .map(|a| a.as_str())
            .collect(),
        steps: Vec::new(),
    })
}

fn load_run_steps(db: &Db, run_id: &str) -> rusqlite::Result<Vec<WorkflowStepView>> {
    let mut stmt = db.conn().prepare(
        "SELECT id, step_index, action_kind, status, attempts, max_attempts, delay_until, \
                input_json, output_json, error_message, executed_command_id, updated_at \
         FROM workflow_step \
         WHERE run_id = ?1 \
         ORDER BY step_index ASC",
    )?;
    stmt.query_map([run_id], |row| {
        let status_raw: String = row.get(3)?;
        let status = WorkflowStepState::parse(&status_raw).unwrap_or(WorkflowStepState::Failed);
        Ok(WorkflowStepView {
            id: row.get(0)?,
            step_index: row.get(1)?,
            action_kind: row.get(2)?,
            status,
            attempts: row.get(4)?,
            max_attempts: row.get(5)?,
            delay_until: row.get(6)?,
            input_json: row.get(7)?,
            output_json: row.get(8)?,
            error_message: row.get(9)?,
            executed_command_id: row.get(10)?,
            updated_at: row.get(11)?,
        })
    })?
    .collect()
}
