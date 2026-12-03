pub mod actions;
pub mod criteria;
pub mod runner;

use prakari_rules::workflow_run_lifecycle::{
    WorkflowRunState, WorkflowStepState, allowed_actions as run_allowed_actions,
};
use rusqlite::{OptionalExtension, params};

use crate::commands::{self, CommandError, ReadTarget, Reader};
use crate::db::Db;
use crate::permissions::{Access, Permission};

const LIST_WORKFLOW_RUNS: &str = "list_workflow_runs";
const GET_WORKFLOW_RUN: &str = "get_workflow_run";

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
