use chrono::{Duration, NaiveDateTime};
use prakari_rules::claim_lifecycle::ClaimState;
use prakari_rules::lab_case_lifecycle::LabCaseState;
use prakari_rules::visit_state::{AppointmentConfirmation, AppointmentStatus};
use prakari_rules::workflow_rule_lifecycle::WorkflowRuleState;
use prakari_rules::workflow_run_lifecycle::{
    WorkflowAlertState, WorkflowRunEvent, WorkflowRunState, WorkflowStepEvent, WorkflowStepState,
    step_transition, transition as run_transition,
};
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};

use crate::chart_events;
use crate::dates::{date_text, instant_text, parse_date};
use crate::db::Db;
use crate::domain_events::DomainEventType;
use crate::history::HistoryState;
use crate::ids::new_ulid;
use crate::local_time;
use crate::workflows::actions::{StepExecutionOutcome, execute_step_action};
use crate::workflows::criteria::{
    ActionSpec, ContextBag, CriteriaNode, EvaluationTrace, RuleSpec, ScheduleCohort, TriggerSpec,
    evaluate_criteria,
};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DispatchReport {
    pub runs_created: usize,
    pub runs_completed: usize,
    pub runs_skipped: usize,
    pub runs_delayed: usize,
    pub runs_awaiting_approval: usize,
    pub runs_failed: usize,
}

#[derive(Debug, Clone)]
pub(crate) struct ActiveRuleRow {
    pub rule_id: String,
    pub office_id: Option<String>,
    pub debounce_seconds: i64,
    pub max_recursion_depth: i64,
    pub version_id: String,
    pub trigger: TriggerSpec,
    pub criteria: CriteriaNode,
    pub actions: Vec<ActionSpec>,
}

#[derive(Debug, Clone)]
pub(crate) struct CohortCandidate {
    pub office_id: Option<String>,
    pub patient_id: Option<String>,
    pub appointment_id: Option<String>,
    #[allow(dead_code)]
    pub entity_kind: String,
    pub entity_id: String,
    pub context: ContextBag,
}

pub fn is_global_automation_paused(db: &Db) -> rusqlite::Result<bool> {
    let paused: Option<i64> = db
        .conn()
        .query_row(
            "SELECT global_paused FROM workflow_setting LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    Ok(paused.unwrap_or(0) == 1)
}

pub fn dispatch_domain_event_range(
    db: &Db,
    after_cursor: i64,
    up_to_cursor: i64,
) -> rusqlite::Result<DispatchReport> {
    let mut visited = Vec::new();
    dispatch_domain_event_range_inner(db, after_cursor, up_to_cursor, 0, &mut visited)
}

pub fn evaluate_domain_event(db: &Db, cursor: i64) -> rusqlite::Result<DispatchReport> {
    let mut visited = Vec::new();
    dispatch_domain_event_range_inner(db, cursor - 1, cursor, 0, &mut visited)
}

fn dispatch_domain_event_range_inner(
    db: &Db,
    after_cursor: i64,
    up_to_cursor: i64,
    recursion_depth: i64,
    visited_rules: &mut Vec<String>,
) -> rusqlite::Result<DispatchReport> {
    let mut report = DispatchReport::default();
    if up_to_cursor <= after_cursor {
        return Ok(report);
    }
    if is_global_automation_paused(db)? {
        return Ok(report);
    }
    let rules = load_active_rules(db, "domain_event")?;
    if rules.is_empty() {
        return Ok(report);
    }

    struct RawEvent {
        cursor: i64,
        event_id: String,
        event_type: DomainEventType,
        entity_kind: String,
        entity_id: String,
        office_id: Option<String>,
        patient_id: Option<String>,
        payload_json: String,
    }

    let mut stmt = db.conn().prepare(
        "SELECT cursor, event_id, event_type, entity_kind, entity_id, office_id, patient_id, payload_json \
         FROM domain_event \
         WHERE cursor > ?1 AND cursor <= ?2 \
         ORDER BY cursor ASC",
    )?;
    let events: Vec<RawEvent> = stmt
        .query_map(params![after_cursor, up_to_cursor], |row| {
            let raw_type: String = row.get(2)?;
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                raw_type,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, String>(7)?,
            ))
        })?
        .filter_map(|res| match res {
            Ok((
                cursor,
                event_id,
                raw_type,
                entity_kind,
                entity_id,
                office_id,
                patient_id,
                payload_json,
            )) => DomainEventType::parse(&raw_type).map(|event_type| {
                Ok(RawEvent {
                    cursor,
                    event_id,
                    event_type,
                    entity_kind,
                    entity_id,
                    office_id,
                    patient_id,
                    payload_json,
                })
            }),
            Err(err) => Some(Err(err)),
        })
        .collect::<rusqlite::Result<Vec<_>>>()?;

    for ev in events {
        for rule in &rules {
            if !rule.trigger.matches_event(ev.event_type) {
                continue;
            }
            if let Some(rule_office) = rule.office_id.as_deref()
                && ev.office_id.as_deref() != Some(rule_office)
            {
                continue;
            }
            let dedupe_key = format!("ev:{}", ev.event_id);
            let existing: bool = db.conn().query_row(
                "SELECT EXISTS(SELECT 1 FROM workflow_run WHERE rule_version_id = ?1 AND dedupe_key = ?2)",
                params![rule.version_id, dedupe_key],
                |row| row.get(0),
            )?;
            if existing {
                continue;
            }

            let appointment_id = if ev.entity_kind == "appointment" {
                Some(ev.entity_id.as_str())
            } else {
                None
            };

            if visited_rules.iter().any(|id| id == &rule.rule_id)
                || recursion_depth >= rule.max_recursion_depth
            {
                let mut trace = EvaluationTrace {
                    matched: false,
                    predicates: Vec::new(),
                    notes: vec![format!(
                        "recursion guard halted execution at depth {recursion_depth} (max {})",
                        rule.max_recursion_depth
                    )],
                };
                if visited_rules.iter().any(|id| id == &rule.rule_id) {
                    trace
                        .notes
                        .push(format!("cycle detected involving rule '{}'", rule.rule_id));
                }
                insert_terminal_run(
                    db,
                    rule,
                    ev.office_id.as_deref(),
                    ev.patient_id.as_deref(),
                    Some(&ev.event_id),
                    Some(ev.cursor),
                    &dedupe_key,
                    recursion_depth,
                    WorkflowRunState::Failed,
                    &trace,
                    Some("recursion guard halted cyclic or deep workflow execution"),
                )?;
                report.runs_created += 1;
                report.runs_failed += 1;
                continue;
            }

            if is_debounced(db, rule, ev.patient_id.as_deref(), &ev.entity_id)? {
                let trace = EvaluationTrace {
                    matched: false,
                    predicates: Vec::new(),
                    notes: vec![format!(
                        "debounce suppressed execution within {}s window",
                        rule.debounce_seconds
                    )],
                };
                insert_terminal_run(
                    db,
                    rule,
                    ev.office_id.as_deref(),
                    ev.patient_id.as_deref(),
                    Some(&ev.event_id),
                    Some(ev.cursor),
                    &dedupe_key,
                    recursion_depth,
                    WorkflowRunState::Skipped,
                    &trace,
                    None,
                )?;
                report.runs_created += 1;
                report.runs_skipped += 1;
                continue;
            }

            let ctx = build_event_context(
                db,
                ev.event_type,
                &ev.entity_kind,
                &ev.entity_id,
                ev.office_id.as_deref(),
                ev.patient_id.as_deref(),
                appointment_id,
                &ev.payload_json,
            )?;

            let before_cursor = db.latest_domain_event_cursor().unwrap_or(0);
            visited_rules.push(rule.rule_id.clone());
            let run_state = execute_rule_for_context(
                db,
                rule,
                ev.office_id.as_deref(),
                ev.patient_id.as_deref(),
                appointment_id,
                Some(&ev.event_id),
                Some(ev.cursor),
                &dedupe_key,
                recursion_depth,
                &ctx,
            )?;
            record_report_state(&mut report, run_state);

            let after_cursor = db.latest_domain_event_cursor().unwrap_or(0);
            if after_cursor > before_cursor {
                let child = dispatch_domain_event_range_inner(
                    db,
                    before_cursor,
                    after_cursor,
                    recursion_depth + 1,
                    visited_rules,
                )?;
                merge_report(&mut report, child);
            }
            visited_rules.pop();
        }
    }

    Ok(report)
}

pub fn run_scheduled_workflow_rules(db: &Db) -> rusqlite::Result<DispatchReport> {
    let mut report = DispatchReport::default();
    if is_global_automation_paused(db)? {
        return Ok(report);
    }
    let rules = load_active_rules(db, "schedule")?;
    if rules.is_empty() {
        return Ok(report);
    }
    let today_utc = date_text(db.now_utc().date());
    for rule in &rules {
        let TriggerSpec::Schedule {
            cohort,
            min_days_elapsed,
        } = rule.trigger
        else {
            continue;
        };
        let candidates =
            load_schedule_cohort(db, cohort, min_days_elapsed, rule.office_id.as_deref(), 200)?;
        for cand in candidates {
            let dedupe_key = format!("sched:{}:{}:{}", cohort.as_str(), cand.entity_id, today_utc);
            let exists: bool = db.conn().query_row(
                "SELECT EXISTS(SELECT 1 FROM workflow_run WHERE rule_version_id = ?1 AND dedupe_key = ?2)",
                params![rule.version_id, dedupe_key],
                |row| row.get(0),
            )?;
            if exists {
                continue;
            }
            let state = execute_rule_for_context(
                db,
                rule,
                cand.office_id.as_deref(),
                cand.patient_id.as_deref(),
                cand.appointment_id.as_deref(),
                None,
                None,
                &dedupe_key,
                0,
                &cand.context,
            )?;
            record_report_state(&mut report, state);
        }
    }
    Ok(report)
}

pub fn resume_due_workflow_runs(db: &Db) -> rusqlite::Result<DispatchReport> {
    let mut report = DispatchReport::default();
    if is_global_automation_paused(db)? {
        return Ok(report);
    }
    let now = db.now_utc();
    let now_str = instant_text(now);

    struct DueRun {
        run_id: String,
        rule_id: String,
        rule_version_id: String,
        office_id: Option<String>,
        patient_id: Option<String>,
        trace_json: String,
    }

    let mut stmt = db.conn().prepare(
        "SELECT r.id, r.rule_id, r.rule_version_id, r.office_id, r.patient_id, r.trace_json \
         FROM workflow_run r \
         JOIN workflow_rule wr ON wr.id = r.rule_id \
         WHERE r.status = ?1 \
           AND r.next_resume_at IS NOT NULL \
           AND r.next_resume_at <= ?2 \
           AND wr.status = ?3 \
         ORDER BY r.next_resume_at ASC, r.id ASC",
    )?;
    let due_runs: Vec<DueRun> = stmt
        .query_map(
            params![
                WorkflowRunState::WaitingDelay.as_str(),
                now_str,
                WorkflowRuleState::Active.as_str(),
            ],
            |row| {
                Ok(DueRun {
                    run_id: row.get(0)?,
                    rule_id: row.get(1)?,
                    rule_version_id: row.get(2)?,
                    office_id: row.get(3)?,
                    patient_id: row.get(4)?,
                    trace_json: row.get(5)?,
                })
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    for due in due_runs {
        let Some((criteria_json, actions_json)) = db
            .conn()
            .query_row(
                "SELECT criteria_json, actions_json FROM workflow_rule_version WHERE id = ?1",
                [&due.rule_version_id],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()?
        else {
            continue;
        };
        let Ok(criteria) = serde_json::from_str::<CriteriaNode>(&criteria_json) else {
            continue;
        };
        let Ok(actions) = serde_json::from_str::<Vec<ActionSpec>>(&actions_json) else {
            continue;
        };

        let ctx = build_live_patient_context(
            db,
            due.office_id.as_deref(),
            due.patient_id.as_deref(),
            None,
            Vec::new(),
        )?;
        let mut recheck = evaluate_criteria(&criteria, &ctx);
        recheck
            .notes
            .push("live eligibility re-check before delayed step".to_string());

        let mut trace_obj: Value =
            serde_json::from_str(&due.trace_json).unwrap_or_else(|_| json!({}));
        if let Some(map) = trace_obj.as_object_mut() {
            map.extend([(
                "live_recheck".to_string(),
                serde_json::to_value(&recheck).unwrap_or_else(|_| json!({})),
            )]);
        }

        if !recheck.matched {
            let next_run = run_transition(WorkflowRunState::WaitingDelay, WorkflowRunEvent::Skip)
                .unwrap_or(WorkflowRunState::Skipped);
            let next_step = step_transition(WorkflowStepState::Pending, WorkflowStepEvent::Skip)
                .unwrap_or(WorkflowStepState::Skipped);
            db.conn().execute(
                "UPDATE workflow_step \
                 SET status = ?1, output_json = ?2, updated_at = ?3 \
                 WHERE run_id = ?4 AND status = ?5",
                params![
                    next_step.as_str(),
                    json!({ "skipped_reason": "live_eligibility_recheck_failed" }).to_string(),
                    now_str,
                    due.run_id,
                    WorkflowStepState::Pending.as_str(),
                ],
            )?;
            db.conn().execute(
                "UPDATE workflow_run \
                 SET status = ?1, trace_json = ?2, next_resume_at = NULL, finished_at = ?3 \
                 WHERE id = ?4",
                params![
                    next_run.as_str(),
                    trace_obj.to_string(),
                    now_str,
                    due.run_id,
                ],
            )?;
            report.runs_skipped += 1;
            continue;
        }

        let running = run_transition(WorkflowRunState::WaitingDelay, WorkflowRunEvent::Start)
            .unwrap_or(WorkflowRunState::Running);
        db.conn().execute(
            "UPDATE workflow_run SET status = ?1, trace_json = ?2, next_resume_at = NULL WHERE id = ?3",
            params![running.as_str(), trace_obj.to_string(), due.run_id],
        )?;

        let final_state = execute_pending_steps(
            db,
            &due.rule_id,
            &due.run_id,
            due.office_id.as_deref(),
            due.patient_id.as_deref(),
            None,
            &actions,
            &ctx,
            now,
        )?;
        match final_state {
            WorkflowRunState::Completed => report.runs_completed += 1,
            WorkflowRunState::WaitingDelay => report.runs_delayed += 1,
            WorkflowRunState::AwaitingApproval => report.runs_awaiting_approval += 1,
            WorkflowRunState::Failed => report.runs_failed += 1,
            WorkflowRunState::Skipped => report.runs_skipped += 1,
            _ => {}
        }
    }

    Ok(report)
}

pub fn retry_failed_workflow_run(
    db: &Db,
    run_id: &str,
) -> rusqlite::Result<Option<WorkflowRunState>> {
    struct RetryRunRow {
        rule_id: String,
        version_id: String,
        office_id: Option<String>,
        patient_id: Option<String>,
        status_raw: String,
    }
    let row = db
        .conn()
        .query_row(
            "SELECT rule_id, rule_version_id, office_id, patient_id, status \
             FROM workflow_run WHERE id = ?1",
            [run_id],
            |row| {
                Ok(RetryRunRow {
                    rule_id: row.get(0)?,
                    version_id: row.get(1)?,
                    office_id: row.get(2)?,
                    patient_id: row.get(3)?,
                    status_raw: row.get(4)?,
                })
            },
        )
        .optional()?;
    let Some(RetryRunRow {
        rule_id,
        version_id,
        office_id,
        patient_id,
        status_raw,
    }) = row
    else {
        return Ok(None);
    };
    let Some(state) = WorkflowRunState::parse(&status_raw) else {
        return Ok(None);
    };
    let Ok(next_run) = run_transition(state, WorkflowRunEvent::Retry) else {
        return Ok(Some(state));
    };
    let actions_json: String = db.conn().query_row(
        "SELECT actions_json FROM workflow_rule_version WHERE id = ?1",
        [&version_id],
        |row| row.get(0),
    )?;
    let Ok(actions) = serde_json::from_str::<Vec<ActionSpec>>(&actions_json) else {
        return Ok(Some(state));
    };
    let now = db.now_utc();
    let now_str = instant_text(now);
    let pending_step = step_transition(WorkflowStepState::Failed, WorkflowStepEvent::Retry)
        .unwrap_or(WorkflowStepState::Pending);
    db.conn().execute(
        "UPDATE workflow_step SET status = ?1, error_message = NULL, updated_at = ?2 \
         WHERE run_id = ?3 AND status = ?4 AND attempts < max_attempts",
        params![
            pending_step.as_str(),
            now_str,
            run_id,
            WorkflowStepState::Failed.as_str(),
        ],
    )?;
    db.conn().execute(
        "UPDATE workflow_run SET status = ?1, error_message = NULL, finished_at = NULL WHERE id = ?2",
        params![next_run.as_str(), run_id],
    )?;
    let ctx = build_live_patient_context(
        db,
        office_id.as_deref(),
        patient_id.as_deref(),
        None,
        Vec::new(),
    )?;
    let final_state = execute_pending_steps(
        db,
        &rule_id,
        run_id,
        office_id.as_deref(),
        patient_id.as_deref(),
        None,
        &actions,
        &ctx,
        now,
    )?;
    Ok(Some(final_state))
}

#[allow(clippy::too_many_arguments)]
fn execute_rule_for_context(
    db: &Db,
    rule: &ActiveRuleRow,
    office_id: Option<&str>,
    patient_id: Option<&str>,
    appointment_id: Option<&str>,
    trigger_event_id: Option<&str>,
    trigger_cursor: Option<i64>,
    dedupe_key: &str,
    recursion_depth: i64,
    ctx: &ContextBag,
) -> rusqlite::Result<WorkflowRunState> {
    let trace = evaluate_criteria(&rule.criteria, ctx);
    if !trace.matched {
        insert_terminal_run(
            db,
            rule,
            office_id,
            patient_id,
            trigger_event_id,
            trigger_cursor,
            dedupe_key,
            recursion_depth,
            WorkflowRunState::Skipped,
            &trace,
            None,
        )?;
        return Ok(WorkflowRunState::Skipped);
    }

    let run_id = new_ulid(db)?;
    let now = db.now_utc();
    let now_str = instant_text(now);
    let trace_json = json!({
        "initial_evaluation": trace,
        "context": ctx.as_json_object(),
    })
    .to_string();

    let running = run_transition(WorkflowRunState::Pending, WorkflowRunEvent::Start)
        .unwrap_or(WorkflowRunState::Running);
    db.conn().execute(
        "INSERT INTO workflow_run \
         (id, rule_id, rule_version_id, office_id, patient_id, trigger_event_id, trigger_cursor, \
          dedupe_key, recursion_depth, status, trace_json, started_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            run_id,
            rule.rule_id,
            rule.version_id,
            office_id,
            patient_id,
            trigger_event_id,
            trigger_cursor,
            dedupe_key,
            recursion_depth,
            running.as_str(),
            trace_json,
            now_str,
        ],
    )?;

    for (idx, action) in rule.actions.iter().enumerate() {
        let step_id = new_ulid(db)?;
        let delay = action.delay_minutes();
        let delay_until = if delay > 0 {
            Some(instant_text(now + Duration::minutes(delay)))
        } else {
            None
        };
        let step_key = format!("wf:{}:{}:{idx}", rule.version_id, dedupe_key);
        let input_json = serde_json::to_value(action)
            .unwrap_or_else(|_| json!({}))
            .to_string();
        db.conn().execute(
            "INSERT INTO workflow_step \
             (id, run_id, step_index, action_kind, status, attempts, max_attempts, delay_until, \
              input_json, output_json, idempotency_key, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, 0, 3, ?6, ?7, '{}', ?8, ?9)",
            params![
                step_id,
                run_id,
                idx as i64,
                action.kind_str(),
                WorkflowStepState::Pending.as_str(),
                delay_until,
                input_json,
                step_key,
                now_str,
            ],
        )?;
    }

    execute_pending_steps(
        db,
        &rule.rule_id,
        &run_id,
        office_id,
        patient_id,
        appointment_id,
        &rule.actions,
        ctx,
        now,
    )
}

#[allow(clippy::too_many_arguments)]
fn execute_pending_steps(
    db: &Db,
    rule_id: &str,
    run_id: &str,
    office_id: Option<&str>,
    patient_id: Option<&str>,
    appointment_id: Option<&str>,
    actions: &[ActionSpec],
    ctx: &ContextBag,
    now: NaiveDateTime,
) -> rusqlite::Result<WorkflowRunState> {
    let now_str = instant_text(now);

    struct StepRow {
        id: String,
        step_index: usize,
        delay_until: Option<String>,
        idempotency_key: String,
    }

    let mut stmt = db.conn().prepare(
        "SELECT id, step_index, delay_until, idempotency_key \
         FROM workflow_step \
         WHERE run_id = ?1 AND status = ?2 \
         ORDER BY step_index ASC",
    )?;
    let steps: Vec<StepRow> = stmt
        .query_map(
            params![run_id, WorkflowStepState::Pending.as_str()],
            |row| {
                Ok(StepRow {
                    id: row.get(0)?,
                    step_index: row.get::<_, i64>(1)? as usize,
                    delay_until: row.get(2)?,
                    idempotency_key: row.get(3)?,
                })
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    for step in steps {
        if let Some(delay_until) = &step.delay_until
            && delay_until.as_str() > now_str.as_str()
        {
            let waiting = run_transition(WorkflowRunState::Running, WorkflowRunEvent::Delay)
                .unwrap_or(WorkflowRunState::WaitingDelay);
            db.conn().execute(
                "UPDATE workflow_run SET status = ?1, next_resume_at = ?2 WHERE id = ?3",
                params![waiting.as_str(), delay_until, run_id],
            )?;
            return Ok(waiting);
        }
        let Some(action) = actions.get(step.step_index) else {
            continue;
        };
        let outcome = execute_step_action(
            db,
            rule_id,
            run_id,
            &step.id,
            &step.idempotency_key,
            office_id,
            patient_id,
            appointment_id,
            action,
            ctx,
        );
        match outcome {
            StepExecutionOutcome::Completed {
                output,
                executed_command_id,
            } => {
                let done = step_transition(WorkflowStepState::Pending, WorkflowStepEvent::Complete)
                    .unwrap_or(WorkflowStepState::Completed);
                db.conn().execute(
                    "UPDATE workflow_step \
                     SET status = ?1, attempts = attempts + 1, output_json = ?2, \
                         executed_command_id = ?3, updated_at = ?4 \
                     WHERE id = ?5",
                    params![
                        done.as_str(),
                        output.to_string(),
                        executed_command_id,
                        now_str,
                        step.id,
                    ],
                )?;
            }
            StepExecutionOutcome::AwaitingApproval { output, .. } => {
                let done = step_transition(WorkflowStepState::Pending, WorkflowStepEvent::Complete)
                    .unwrap_or(WorkflowStepState::Completed);
                db.conn().execute(
                    "UPDATE workflow_step \
                     SET status = ?1, attempts = attempts + 1, output_json = ?2, updated_at = ?3 \
                     WHERE id = ?4",
                    params![done.as_str(), output.to_string(), now_str, step.id],
                )?;
                let awaiting =
                    run_transition(WorkflowRunState::Running, WorkflowRunEvent::RequireApproval)
                        .unwrap_or(WorkflowRunState::AwaitingApproval);
                db.conn().execute(
                    "UPDATE workflow_run SET status = ?1 WHERE id = ?2",
                    params![awaiting.as_str(), run_id],
                )?;
                return Ok(awaiting);
            }
            StepExecutionOutcome::Failed { error } => {
                let failed_step =
                    step_transition(WorkflowStepState::Pending, WorkflowStepEvent::Fail)
                        .unwrap_or(WorkflowStepState::Failed);
                db.conn().execute(
                    "UPDATE workflow_step \
                     SET status = ?1, attempts = attempts + 1, error_message = ?2, updated_at = ?3 \
                     WHERE id = ?4",
                    params![failed_step.as_str(), error, now_str, step.id],
                )?;
                let failed_run = run_transition(WorkflowRunState::Running, WorkflowRunEvent::Fail)
                    .unwrap_or(WorkflowRunState::Failed);
                db.conn().execute(
                    "UPDATE workflow_run SET status = ?1, error_message = ?2, finished_at = ?3 WHERE id = ?4",
                    params![failed_run.as_str(), error, now_str, run_id],
                )?;
                return Ok(failed_run);
            }
        }
    }

    let completed = run_transition(WorkflowRunState::Running, WorkflowRunEvent::Complete)
        .unwrap_or(WorkflowRunState::Completed);
    db.conn().execute(
        "UPDATE workflow_run SET status = ?1, next_resume_at = NULL, finished_at = ?2 WHERE id = ?3",
        params![completed.as_str(), now_str, run_id],
    )?;
    Ok(completed)
}

#[allow(clippy::too_many_arguments)]
fn insert_terminal_run(
    db: &Db,
    rule: &ActiveRuleRow,
    office_id: Option<&str>,
    patient_id: Option<&str>,
    trigger_event_id: Option<&str>,
    trigger_cursor: Option<i64>,
    dedupe_key: &str,
    recursion_depth: i64,
    status: WorkflowRunState,
    trace: &EvaluationTrace,
    error_message: Option<&str>,
) -> rusqlite::Result<String> {
    let run_id = new_ulid(db)?;
    let now_str = instant_text(db.now_utc());
    let trace_json = json!({ "initial_evaluation": trace }).to_string();
    db.conn().execute(
        "INSERT INTO workflow_run \
         (id, rule_id, rule_version_id, office_id, patient_id, trigger_event_id, trigger_cursor, \
          dedupe_key, recursion_depth, status, trace_json, error_message, started_at, finished_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?13)",
        params![
            run_id,
            rule.rule_id,
            rule.version_id,
            office_id,
            patient_id,
            trigger_event_id,
            trigger_cursor,
            dedupe_key,
            recursion_depth,
            status.as_str(),
            trace_json,
            error_message,
            now_str,
        ],
    )?;
    Ok(run_id)
}

fn is_debounced(
    db: &Db,
    rule: &ActiveRuleRow,
    patient_id: Option<&str>,
    entity_id: &str,
) -> rusqlite::Result<bool> {
    if rule.debounce_seconds <= 0 {
        return Ok(false);
    }
    let cutoff = instant_text(db.now_utc() - Duration::seconds(rule.debounce_seconds));
    let recent: bool = if let Some(pid) = patient_id {
        db.conn().query_row(
            "SELECT EXISTS( \
               SELECT 1 FROM workflow_run \
               WHERE rule_id = ?1 AND patient_id = ?2 \
                 AND status IN (?3, ?4, ?5, ?6) \
                 AND started_at >= ?7 \
             )",
            params![
                rule.rule_id,
                pid,
                WorkflowRunState::Running.as_str(),
                WorkflowRunState::WaitingDelay.as_str(),
                WorkflowRunState::AwaitingApproval.as_str(),
                WorkflowRunState::Completed.as_str(),
                cutoff,
            ],
            |row| row.get(0),
        )?
    } else {
        db.conn().query_row(
            "SELECT EXISTS( \
               SELECT 1 FROM workflow_run \
               WHERE rule_id = ?1 AND json_extract(trace_json, '$.context.entity_id') = ?2 \
                 AND status IN (?3, ?4, ?5, ?6) \
                 AND started_at >= ?7 \
             )",
            params![
                rule.rule_id,
                entity_id,
                WorkflowRunState::Running.as_str(),
                WorkflowRunState::WaitingDelay.as_str(),
                WorkflowRunState::AwaitingApproval.as_str(),
                WorkflowRunState::Completed.as_str(),
                cutoff,
            ],
            |row| row.get(0),
        )?
    };
    Ok(recent)
}

fn load_active_rules(db: &Db, trigger_kind: &str) -> rusqlite::Result<Vec<ActiveRuleRow>> {
    let mut stmt = db.conn().prepare(
        "SELECT r.id, r.office_id, r.debounce_seconds, r.max_recursion_depth, \
                v.id, v.trigger_kind, v.trigger_json, v.criteria_json, v.actions_json \
         FROM workflow_rule r \
         JOIN workflow_rule_version v \
           ON v.rule_id = r.id AND v.version_number = r.active_version_number \
         WHERE r.status = ?1 AND v.trigger_kind = ?2 \
         ORDER BY r.id ASC",
    )?;
    let rows = stmt
        .query_map(
            params![WorkflowRuleState::Active.as_str(), trigger_kind],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, String>(7)?,
                    row.get::<_, String>(8)?,
                ))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let mut out = Vec::new();
    for (
        rule_id,
        office_id,
        debounce_seconds,
        max_recursion_depth,
        version_id,
        _tk,
        trig_json,
        crit_json,
        act_json,
    ) in rows
    {
        let Ok(trigger) = serde_json::from_str::<TriggerSpec>(&trig_json) else {
            continue;
        };
        let Ok(criteria) = serde_json::from_str::<CriteriaNode>(&crit_json) else {
            continue;
        };
        let Ok(actions) = serde_json::from_str::<Vec<ActionSpec>>(&act_json) else {
            continue;
        };
        out.push(ActiveRuleRow {
            rule_id,
            office_id,
            debounce_seconds,
            max_recursion_depth,
            version_id,
            trigger,
            criteria,
            actions,
        });
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_event_context(
    db: &Db,
    event_type: DomainEventType,
    entity_kind: &str,
    entity_id: &str,
    office_id: Option<&str>,
    patient_id: Option<&str>,
    appointment_id: Option<&str>,
    payload_json: &str,
) -> rusqlite::Result<ContextBag> {
    let mut base: Vec<(String, Value)> = vec![
        ("event_type".to_string(), json!(event_type.as_str())),
        ("entity_kind".to_string(), json!(entity_kind)),
        ("entity_id".to_string(), json!(entity_id)),
    ];
    if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(payload_json) {
        for (k, v) in map {
            base.push((k, v));
        }
    }
    build_live_patient_context(db, office_id, patient_id, appointment_id, base)
}

pub(crate) fn build_live_patient_context(
    db: &Db,
    office_id: Option<&str>,
    patient_id: Option<&str>,
    appointment_id: Option<&str>,
    base_entries: Vec<(String, Value)>,
) -> rusqlite::Result<ContextBag> {
    let mut bag = ContextBag::from_entries(base_entries);
    if let Some(oid) = office_id {
        bag.set("office_id", json!(oid));
    }
    if let Some(pid) = patient_id {
        bag.set("patient_id", json!(pid));
        let has_premed: bool = db.conn().query_row(
            "SELECT EXISTS( \
               SELECT 1 FROM risk_flag rf \
               JOIN chart c ON c.id = rf.chart_id \
               WHERE c.patient_id = ?1 AND rf.flag = 'premedication' AND rf.status = ?2 \
             )",
            params![pid, HistoryState::Active.as_str()],
            |row| row.get(0),
        )?;
        bag.set("has_premed_flag", json!(has_premed));

        let has_alert: bool = db.conn().query_row(
            "SELECT EXISTS( \
               SELECT 1 FROM workflow_in_app_alert \
               WHERE patient_id = ?1 AND status = ?2 \
             )",
            params![pid, WorkflowAlertState::Active.as_str()],
            |row| row.get(0),
        )?;
        bag.set("has_unacknowledged_alert", json!(has_alert));

        let now_utc = instant_text(db.now_utc());
        let has_future_appt: bool = db.conn().query_row(
            "SELECT EXISTS( \
               SELECT 1 FROM resource_reservation rr \
               JOIN appointment a ON a.id = rr.appointment_id \
               JOIN chart c ON c.id = a.chart_id \
               WHERE c.patient_id = ?1 \
                 AND rr.role = 'patient' \
                 AND rr.released_at IS NULL \
                 AND rr.starts_at >= ?2 \
                 AND a.status = ?3 \
             )",
            params![pid, now_utc, AppointmentStatus::Scheduled.as_str()],
            |row| row.get(0),
        )?;
        bag.set("has_future_appointment", json!(has_future_appt));

        let has_stop: bool = db
            .conn()
            .query_row(
                "SELECT outreach_stop IS NOT NULL FROM patient WHERE id = ?1",
                [pid],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or(false);
        bag.set("has_outreach_stop", json!(has_stop));

        let opted_out: bool = db
            .conn()
            .query_row(
                "SELECT opted_out FROM patient_marketing_consent_event \
                 WHERE patient_id = ?1 ORDER BY position DESC LIMIT 1",
                [pid],
                |row| row.get::<_, i64>(0),
            )
            .optional()?
            .unwrap_or(0)
            == 1;
        bag.set("marketing_opted_out", json!(opted_out));
    }
    if let Some(aid) = appointment_id {
        bag.set("appointment_id", json!(aid));
        if let Some((status, conf)) = db
            .conn()
            .query_row(
                "SELECT status, confirmation FROM appointment WHERE id = ?1",
                [aid],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()?
        {
            bag.set("appointment_status", json!(status));
            bag.set("appointment_confirmation", json!(conf));
        }
    }
    Ok(bag)
}

pub(crate) fn load_schedule_cohort(
    db: &Db,
    cohort: ScheduleCohort,
    min_days_elapsed: i64,
    office_id: Option<&str>,
    limit: usize,
) -> rusqlite::Result<Vec<CohortCandidate>> {
    let today = db.now_utc().date();
    let mut out = Vec::new();
    match cohort {
        ScheduleCohort::UnscheduledAcceptedPlan => {
            let rows = chart_events::plan::accepted_plan_items_for_workflow(db, office_id, limit)?;
            for row in rows {
                let recorded_day = row
                    .recorded_at
                    .get(..10)
                    .and_then(parse_date)
                    .unwrap_or(today);
                let elapsed = (today - recorded_day).num_days().max(0);
                if elapsed < min_days_elapsed {
                    continue;
                }
                let ctx = build_live_patient_context(
                    db,
                    Some(&row.office_id),
                    Some(&row.patient_id),
                    None,
                    vec![
                        ("entity_kind".to_string(), json!("accepted_treatment")),
                        ("entity_id".to_string(), json!(row.item_id)),
                        ("procedure_code".to_string(), json!(row.code)),
                        ("days_since_accepted".to_string(), json!(elapsed)),
                    ],
                )?;
                out.push(CohortCandidate {
                    office_id: Some(row.office_id),
                    patient_id: Some(row.patient_id),
                    appointment_id: None,
                    entity_kind: "accepted_treatment".to_string(),
                    entity_id: row.item_id,
                    context: ctx,
                });
            }
        }
        ScheduleCohort::AgedOpenClaim => {
            let mut stmt = db.conn().prepare(
                "SELECT cl.id, p.home_office_id, p.id, cl.submitted_at, cl.fee_cents \
                 FROM claim cl \
                 JOIN chart c ON c.id = cl.chart_id \
                 JOIN patient p ON p.id = c.patient_id \
                 WHERE cl.status IN (?1, ?2) \
                   AND cl.submitted_at IS NOT NULL \
                   AND (?3 IS NULL OR p.home_office_id = ?3) \
                 ORDER BY cl.submitted_at ASC \
                 LIMIT ?4",
            )?;
            let rows = stmt
                .query_map(
                    params![
                        ClaimState::Submitted.as_str(),
                        ClaimState::Acknowledged.as_str(),
                        office_id,
                        limit as i64,
                    ],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, String>(3)?,
                            row.get::<_, i64>(4)?,
                        ))
                    },
                )?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for (claim_id, oid, pid, submitted_at, fee_cents) in rows {
                let submitted_day = submitted_at.get(..10).and_then(parse_date).unwrap_or(today);
                let age = (today - submitted_day).num_days().max(0);
                if age < min_days_elapsed {
                    continue;
                }
                let ctx = build_live_patient_context(
                    db,
                    Some(&oid),
                    Some(&pid),
                    None,
                    vec![
                        ("entity_kind".to_string(), json!("claim")),
                        ("entity_id".to_string(), json!(claim_id)),
                        ("claim_age_days".to_string(), json!(age)),
                        ("billed_cents".to_string(), json!(fee_cents)),
                    ],
                )?;
                out.push(CohortCandidate {
                    office_id: Some(oid),
                    patient_id: Some(pid),
                    appointment_id: None,
                    entity_kind: "claim".to_string(),
                    entity_id: claim_id,
                    context: ctx,
                });
            }
        }
        ScheduleCohort::OverdueLabCase => {
            let mut stmt = db.conn().prepare(
                "SELECT lc.id, p.home_office_id, p.id, lc.due_on, lc.stage \
                 FROM lab_case lc \
                 JOIN chart c ON c.id = lc.chart_id \
                 JOIN patient p ON p.id = c.patient_id \
                 WHERE lc.stage <> ?1 \
                   AND (?2 IS NULL OR p.home_office_id = ?2) \
                 ORDER BY lc.due_on ASC \
                 LIMIT ?3",
            )?;
            let rows = stmt
                .query_map(
                    params![LabCaseState::Received.as_str(), office_id, limit as i64],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, String>(3)?,
                            row.get::<_, String>(4)?,
                        ))
                    },
                )?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for (lc_id, oid, pid, due_on, stage) in rows {
                let office_day = local_time::local_today(db, &oid).unwrap_or(today);
                let due_day = parse_date(&due_on).unwrap_or(office_day);
                let overdue = (office_day - due_day).num_days();
                if overdue < min_days_elapsed {
                    continue;
                }
                let ctx = build_live_patient_context(
                    db,
                    Some(&oid),
                    Some(&pid),
                    None,
                    vec![
                        ("entity_kind".to_string(), json!("lab_case")),
                        ("entity_id".to_string(), json!(lc_id)),
                        ("stage".to_string(), json!(stage)),
                        ("lab_overdue_days".to_string(), json!(overdue)),
                    ],
                )?;
                out.push(CohortCandidate {
                    office_id: Some(oid),
                    patient_id: Some(pid),
                    appointment_id: None,
                    entity_kind: "lab_case".to_string(),
                    entity_id: lc_id,
                    context: ctx,
                });
            }
        }
        ScheduleCohort::UnconfirmedVisit => {
            let mut stmt = db.conn().prepare(
                "SELECT a.id, a.office_id, c.patient_id \
                 FROM appointment a \
                 JOIN chart c ON c.id = a.chart_id \
                 WHERE a.status = ?1 \
                   AND a.confirmation = ?2 \
                   AND (?3 IS NULL OR a.office_id = ?3) \
                 ORDER BY a.starts_local ASC \
                 LIMIT ?4",
            )?;
            let rows = stmt
                .query_map(
                    params![
                        AppointmentStatus::Scheduled.as_str(),
                        AppointmentConfirmation::Unconfirmed.as_str(),
                        office_id,
                        limit as i64,
                    ],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                        ))
                    },
                )?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for (appt_id, oid, pid) in rows {
                let ctx = build_live_patient_context(
                    db,
                    Some(&oid),
                    Some(&pid),
                    Some(&appt_id),
                    vec![
                        ("entity_kind".to_string(), json!("appointment")),
                        ("entity_id".to_string(), json!(appt_id)),
                    ],
                )?;
                out.push(CohortCandidate {
                    office_id: Some(oid),
                    patient_id: Some(pid),
                    appointment_id: Some(appt_id.clone()),
                    entity_kind: "appointment".to_string(),
                    entity_id: appt_id,
                    context: ctx,
                });
            }
        }
        ScheduleCohort::DueRecall => {
            let mut stmt = db.conn().prepare(
                "SELECT p.id, p.home_office_id \
                 FROM patient p \
                 JOIN person pe ON pe.id = p.person_id \
                 WHERE p.outreach_stop IS NULL \
                   AND pe.deceased_on IS NULL \
                   AND (?1 IS NULL OR p.home_office_id = ?1) \
                 ORDER BY p.id ASC \
                 LIMIT ?2",
            )?;
            let rows = stmt
                .query_map(params![office_id, limit as i64], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for (pid, oid) in rows {
                let ctx = build_live_patient_context(
                    db,
                    Some(&oid),
                    Some(&pid),
                    None,
                    vec![
                        ("entity_kind".to_string(), json!("patient")),
                        ("entity_id".to_string(), json!(pid)),
                        ("recall_overdue_days".to_string(), json!(min_days_elapsed)),
                    ],
                )?;
                out.push(CohortCandidate {
                    office_id: Some(oid),
                    patient_id: Some(pid.clone()),
                    appointment_id: None,
                    entity_kind: "patient".to_string(),
                    entity_id: pid,
                    context: ctx,
                });
            }
        }
    }
    Ok(out)
}

#[allow(dead_code)]
pub(crate) fn preview_candidates_for_spec(
    db: &Db,
    spec: &RuleSpec,
    office_id: Option<&str>,
    sample_limit: usize,
) -> rusqlite::Result<Vec<CohortCandidate>> {
    match &spec.trigger {
        TriggerSpec::Schedule {
            cohort,
            min_days_elapsed,
        } => load_schedule_cohort(db, *cohort, *min_days_elapsed, office_id, sample_limit),
        TriggerSpec::DomainEvent { event_types } => {
            let mut out = Vec::new();
            let mut stmt = db.conn().prepare(
                "SELECT event_type, entity_kind, entity_id, office_id, patient_id, payload_json \
                 FROM domain_event \
                 WHERE (?1 IS NULL OR office_id = ?1) \
                 ORDER BY cursor DESC \
                 LIMIT 200",
            )?;
            let rows = stmt
                .query_map([office_id], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, Option<String>>(4)?,
                        row.get::<_, String>(5)?,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for (raw_type, ek, eid, oid, pid, payload_json) in rows {
                if out.len() >= sample_limit {
                    break;
                }
                if !event_types.iter().any(|t| t == &raw_type) {
                    continue;
                }
                let Some(et) = DomainEventType::parse(&raw_type) else {
                    continue;
                };
                let appt_id = if ek == "appointment" {
                    Some(eid.as_str())
                } else {
                    None
                };
                let ctx = build_event_context(
                    db,
                    et,
                    &ek,
                    &eid,
                    oid.as_deref(),
                    pid.as_deref(),
                    appt_id,
                    &payload_json,
                )?;
                out.push(CohortCandidate {
                    office_id: oid,
                    patient_id: pid,
                    appointment_id: appt_id.map(ToString::to_string),
                    entity_kind: ek,
                    entity_id: eid,
                    context: ctx,
                });
            }
            if out.is_empty() {
                let sample_patients = load_schedule_cohort(
                    db,
                    ScheduleCohort::DueRecall,
                    0,
                    office_id,
                    sample_limit,
                )?;
                let first_event = event_types
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "appointment.arrived".to_string());
                for mut cand in sample_patients {
                    cand.context.set("event_type", json!(first_event));
                    out.push(cand);
                }
            }
            Ok(out)
        }
    }
}

fn record_report_state(report: &mut DispatchReport, state: WorkflowRunState) {
    report.runs_created += 1;
    match state {
        WorkflowRunState::Completed => report.runs_completed += 1,
        WorkflowRunState::Skipped => report.runs_skipped += 1,
        WorkflowRunState::WaitingDelay => report.runs_delayed += 1,
        WorkflowRunState::AwaitingApproval => report.runs_awaiting_approval += 1,
        WorkflowRunState::Failed => report.runs_failed += 1,
        _ => {}
    }
}

fn merge_report(dst: &mut DispatchReport, src: DispatchReport) {
    dst.runs_created += src.runs_created;
    dst.runs_completed += src.runs_completed;
    dst.runs_skipped += src.runs_skipped;
    dst.runs_delayed += src.runs_delayed;
    dst.runs_awaiting_approval += src.runs_awaiting_approval;
    dst.runs_failed += src.runs_failed;
}
