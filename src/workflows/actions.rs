use chrono::Days;
use prakari_rules::task_lifecycle::TaskPriority;
use prakari_rules::workflow_run_lifecycle::{
    WorkflowAlertEvent, WorkflowAlertState, WorkflowApprovalState, alert_allowed_actions,
    alert_transition,
};
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};

use crate::commands::{self, CommandError, CommandRequest, ReadTarget, Reader};
use crate::dates::{SqlDate, instant_text};
use crate::db::Db;
use crate::ids::new_ulid;
use crate::local_time;
use crate::messaging::{self, MessagingChannel, MessagingPurpose, NewPatientMessage};
use crate::permissions::{Access, Permission};
use crate::sha256::sha256_hex;
use crate::tasks::{self, NewStaffTask, TaskEntityKind};
use crate::users;
use crate::workflows::criteria::{ActionSpec, ContextBag, render_template};

const ALERT_TABLE: &str = "workflow_in_app_alert";
const ACKNOWLEDGE_WORKFLOW_ALERT: &str = "acknowledge_workflow_alert";
const DISMISS_WORKFLOW_ALERT: &str = "dismiss_workflow_alert";
const LIST_WORKFLOW_ALERTS: &str = "list_workflow_alerts";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowAlertView {
    pub id: String,
    pub rule_id: String,
    pub run_id: String,
    pub office_id: Option<String>,
    pub patient_id: Option<String>,
    pub appointment_id: Option<String>,
    pub severity: String,
    pub title: String,
    pub body: String,
    pub status: WorkflowAlertState,
    pub created_at: String,
    pub acknowledged_by: Option<String>,
    pub acknowledged_at: Option<String>,
    pub acknowledgment_note: Option<String>,
    pub allowed_actions: Vec<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepExecutionOutcome {
    Completed {
        output: Value,
        executed_command_id: Option<String>,
    },
    AwaitingApproval {
        approval_id: String,
        output: Value,
    },
    Failed {
        error: String,
    },
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn execute_step_action(
    db: &Db,
    rule_id: &str,
    run_id: &str,
    step_id: &str,
    step_idempotency_key: &str,
    office_id: Option<&str>,
    patient_id: Option<&str>,
    appointment_id: Option<&str>,
    action: &ActionSpec,
    ctx: &ContextBag,
) -> StepExecutionOutcome {
    match action {
        ActionSpec::InAppAlert {
            severity,
            title,
            body,
            ..
        } => {
            let rendered_title = render_template(title, ctx);
            let rendered_body = render_template(body, ctx);
            let now = instant_text(db.now_utc());
            let Ok(alert_id) = new_ulid(db) else {
                return StepExecutionOutcome::Failed {
                    error: "failed to generate alert id".to_string(),
                };
            };
            let existing: Option<String> = db
                .conn()
                .query_row(
                    "SELECT id FROM workflow_in_app_alert WHERE run_id = ?1 AND title = ?2",
                    params![run_id, rendered_title],
                    |row| row.get(0),
                )
                .optional()
                .unwrap_or(None);
            if let Some(existing_id) = existing {
                return StepExecutionOutcome::Completed {
                    output: json!({ "alert_id": existing_id, "deduped": true }),
                    executed_command_id: None,
                };
            }
            let inserted = db.conn().execute(
                "INSERT INTO workflow_in_app_alert \
                 (id, rule_id, run_id, office_id, patient_id, appointment_id, severity, title, body, status, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    alert_id,
                    rule_id,
                    run_id,
                    office_id,
                    patient_id,
                    appointment_id,
                    severity.as_str(),
                    rendered_title,
                    rendered_body,
                    WorkflowAlertState::Active.as_str(),
                    now,
                ],
            );
            match inserted {
                Ok(_) => StepExecutionOutcome::Completed {
                    output: json!({
                        "alert_id": alert_id,
                        "severity": severity.as_str(),
                        "title": rendered_title,
                    }),
                    executed_command_id: None,
                },
                Err(err) => StepExecutionOutcome::Failed {
                    error: format!("failed to write in-app alert: {err}"),
                },
            }
        }
        ActionSpec::CreateStaffTask {
            title,
            notes,
            priority,
            due_in_days,
            ..
        } => {
            let Some(actor_id) = resolve_automation_actor(db, rule_id) else {
                return StepExecutionOutcome::Failed {
                    error: "no active authorized actor available for staff task creation"
                        .to_string(),
                };
            };
            let Some(target_office) = resolve_target_office(db, office_id, patient_id) else {
                return StepExecutionOutcome::Failed {
                    error: "unable to determine office for staff task".to_string(),
                };
            };
            let parsed_priority = match priority.as_str() {
                "fyi" => TaskPriority::Fyi,
                "urgent" => TaskPriority::Urgent,
                _ => TaskPriority::Important,
            };
            let rendered_title = render_template(title, ctx);
            let rendered_notes = notes.as_deref().map(|n| render_template(n, ctx));
            let due_on = due_in_days.and_then(|days| {
                let today = local_time::local_today(db, &target_office).ok()?;
                let d = today.checked_add_days(Days::new(days.max(0) as u64))?;
                Some(SqlDate(d))
            });
            let req_hash = sha256_hex(
                format!("{step_idempotency_key}:{target_office}:{rendered_title}").as_bytes(),
            );
            let req = CommandRequest {
                user_id: &actor_id,
                idempotency_key: step_idempotency_key,
                request_hash: &req_hash,
            };
            let (entity_kind, entity_id) = match patient_id {
                Some(pid) => (TaskEntityKind::Patient, Some(pid)),
                None => (TaskEntityKind::None, None),
            };
            match tasks::create_staff_task(
                db,
                &req,
                &NewStaffTask {
                    office_id: &target_office,
                    patient_id,
                    entity_kind,
                    entity_id,
                    title: &rendered_title,
                    notes: rendered_notes.as_deref(),
                    priority: parsed_priority,
                    assigned_user_id: None,
                    assigned_role_id: None,
                    due_on,
                },
            ) {
                Ok(created) => {
                    let cmd_id: Option<String> = db
                        .conn()
                        .query_row(
                            "SELECT id FROM command WHERE idempotency_key = ?1",
                            [step_idempotency_key],
                            |row| row.get(0),
                        )
                        .optional()
                        .unwrap_or(None);
                    StepExecutionOutcome::Completed {
                        output: json!({
                            "task_id": created.task.id,
                            "title": created.task.title,
                        }),
                        executed_command_id: cmd_id,
                    }
                }
                Err(err) => StepExecutionOutcome::Failed {
                    error: format!("create_staff_task refused: {err:?}"),
                },
            }
        }
        ActionSpec::QueuePatientMessage {
            channel,
            purpose,
            template_key,
            body,
            ..
        } => {
            let Some(pid) = patient_id else {
                return StepExecutionOutcome::Failed {
                    error: "queue_patient_message requires a patient_id".to_string(),
                };
            };
            let Some(actor_id) = resolve_automation_actor(db, rule_id) else {
                return StepExecutionOutcome::Failed {
                    error: "no active authorized actor available for patient messaging".to_string(),
                };
            };
            let person_id: Option<String> = db
                .conn()
                .query_row(
                    "SELECT person_id FROM patient WHERE id = ?1",
                    [pid],
                    |row| row.get(0),
                )
                .optional()
                .unwrap_or(None);
            let Some(person_id) = person_id else {
                return StepExecutionOutcome::Failed {
                    error: format!("patient '{pid}' not found for messaging"),
                };
            };
            let msg_channel = match channel.as_str() {
                "email" => MessagingChannel::Email,
                "phone" => MessagingChannel::Phone,
                _ => MessagingChannel::Sms,
            };
            let msg_purpose = match purpose.as_str() {
                "appointment_reminders" => MessagingPurpose::AppointmentReminders,
                "marketing" => MessagingPurpose::Marketing,
                _ => MessagingPurpose::Recall,
            };
            let rendered_body = render_template(body, ctx);
            let req_hash = sha256_hex(
                format!("{step_idempotency_key}:{person_id}:{template_key}:{rendered_body}")
                    .as_bytes(),
            );
            let req = CommandRequest {
                user_id: &actor_id,
                idempotency_key: step_idempotency_key,
                request_hash: &req_hash,
            };
            match messaging::queue_patient_message(
                db,
                &req,
                &NewPatientMessage {
                    person_id: &person_id,
                    channel: msg_channel,
                    purpose: msg_purpose,
                    payload: &rendered_body,
                },
            ) {
                Ok(outbox_id) => {
                    let cmd_id: Option<String> = db
                        .conn()
                        .query_row(
                            "SELECT id FROM command WHERE idempotency_key = ?1",
                            [step_idempotency_key],
                            |row| row.get(0),
                        )
                        .optional()
                        .unwrap_or(None);
                    StepExecutionOutcome::Completed {
                        output: json!({
                            "outbox_id": outbox_id,
                            "template_key": template_key,
                            "channel": channel,
                        }),
                        executed_command_id: cmd_id,
                    }
                }
                Err(err) => StepExecutionOutcome::Failed {
                    error: format!("queue_patient_message refused: {err:?}"),
                },
            }
        }
        ActionSpec::GenerateDocument {
            document_kind,
            template_key,
            title,
            ..
        } => {
            let rendered_title = render_template(title, ctx);
            StepExecutionOutcome::Completed {
                output: json!({
                    "document_kind": document_kind,
                    "template_key": template_key,
                    "title": rendered_title,
                    "rendered_at": instant_text(db.now_utc()),
                    "patient_id": patient_id,
                }),
                executed_command_id: None,
            }
        }
        ActionSpec::ProposeRecordWrite {
            proposed_action,
            summary,
            payload,
            ..
        } => {
            let rendered_summary = render_template(summary, ctx);
            let Ok(approval_id) = new_ulid(db) else {
                return StepExecutionOutcome::Failed {
                    error: "failed to generate approval id".to_string(),
                };
            };
            let now = instant_text(db.now_utc());
            let payload_json = payload.to_string();
            let inserted = db.conn().execute(
                "INSERT INTO workflow_approval \
                 (id, run_id, step_id, rule_id, office_id, patient_id, proposed_action, proposed_payload_json, summary, status, requested_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    approval_id,
                    run_id,
                    step_id,
                    rule_id,
                    office_id,
                    patient_id,
                    proposed_action,
                    payload_json,
                    rendered_summary,
                    WorkflowApprovalState::Pending.as_str(),
                    now,
                ],
            );
            match inserted {
                Ok(_) => StepExecutionOutcome::AwaitingApproval {
                    approval_id: approval_id.clone(),
                    output: json!({
                        "approval_id": approval_id,
                        "proposed_action": proposed_action,
                        "summary": rendered_summary,
                    }),
                },
                Err(err) => StepExecutionOutcome::Failed {
                    error: format!("failed to stage workflow approval: {err}"),
                },
            }
        }
    }
}

fn resolve_automation_actor(db: &Db, rule_id: &str) -> Option<String> {
    let authored: Option<String> = db
        .conn()
        .query_row(
            "SELECT COALESCE(v.approved_by, v.authored_by) \
             FROM workflow_rule r \
             JOIN workflow_rule_version v \
               ON v.rule_id = r.id AND v.version_number = COALESCE(r.active_version_number, r.current_version_number) \
             WHERE r.id = ?1",
            [rule_id],
            |row| row.get(0),
        )
        .optional()
        .unwrap_or(None);
    if let Some(uid) = authored
        && users::sign_in(db, &uid).is_ok()
    {
        return Some(uid);
    }
    users::owner_user_id(db).ok().flatten()
}

fn resolve_target_office(
    db: &Db,
    office_id: Option<&str>,
    patient_id: Option<&str>,
) -> Option<String> {
    if let Some(oid) = office_id {
        return Some(oid.to_string());
    }
    if let Some(pid) = patient_id
        && let Ok(Some(home)) = db
            .conn()
            .query_row(
                "SELECT home_office_id FROM patient WHERE id = ?1",
                [pid],
                |row| row.get::<_, String>(0),
            )
            .optional()
    {
        return Some(home);
    }
    db.conn()
        .query_row("SELECT id FROM office ORDER BY id LIMIT 1", [], |row| {
            row.get::<_, String>(0)
        })
        .optional()
        .unwrap_or(None)
}

pub fn list_workflow_alerts(
    db: &Db,
    reader: &Reader,
    patient_id: Option<&str>,
    office_id: Option<&str>,
    active_only: bool,
) -> Result<Vec<WorkflowAlertView>, CommandError> {
    let required = if patient_id.is_some() {
        Permission::PatientView
    } else {
        Permission::ScheduleView
    };
    let target = match (patient_id, office_id) {
        (Some(pid), _) => ReadTarget::Scope {
            table: "patient",
            id: pid,
        },
        (None, Some(oid)) => ReadTarget::Scope {
            table: "office",
            id: oid,
        },
        (None, None) => ReadTarget::Query,
    };
    commands::read(
        db,
        reader,
        LIST_WORKFLOW_ALERTS,
        Access {
            permission: required,
            office_id,
        },
        target,
        |db| -> Result<Vec<WorkflowAlertView>, rusqlite::Error> {
            let mut stmt = db.conn().prepare(
                "SELECT id, rule_id, run_id, office_id, patient_id, appointment_id, severity, \
                        title, body, status, created_at, acknowledged_by, acknowledged_at, acknowledgment_note \
                 FROM workflow_in_app_alert \
                 WHERE (?1 IS NULL OR patient_id = ?1) \
                   AND (?2 IS NULL OR office_id = ?2) \
                   AND (?3 = 0 OR status = ?4) \
                 ORDER BY created_at DESC, id DESC \
                 LIMIT 200",
            )?;
            let rows = stmt
                .query_map(
                    params![
                        patient_id,
                        office_id,
                        i64::from(active_only),
                        WorkflowAlertState::Active.as_str(),
                    ],
                    |row| {
                        let status_raw: String = row.get(9)?;
                        let status = WorkflowAlertState::parse(&status_raw)
                            .unwrap_or(WorkflowAlertState::Active);
                        Ok(WorkflowAlertView {
                            id: row.get(0)?,
                            rule_id: row.get(1)?,
                            run_id: row.get(2)?,
                            office_id: row.get(3)?,
                            patient_id: row.get(4)?,
                            appointment_id: row.get(5)?,
                            severity: row.get(6)?,
                            title: row.get(7)?,
                            body: row.get(8)?,
                            status,
                            created_at: row.get(10)?,
                            acknowledged_by: row.get(11)?,
                            acknowledged_at: row.get(12)?,
                            acknowledgment_note: row.get(13)?,
                            allowed_actions: alert_allowed_actions(status)
                                .into_iter()
                                .map(|a| a.as_str())
                                .collect(),
                        })
                    },
                )?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        },
    )
}

pub fn acknowledge_workflow_alert(
    db: &Db,
    request: &CommandRequest,
    alert_id: &str,
    note: Option<&str>,
) -> Result<WorkflowAlertView, CommandError> {
    resolve_workflow_alert(
        db,
        request,
        alert_id,
        WorkflowAlertEvent::Acknowledge,
        ACKNOWLEDGE_WORKFLOW_ALERT,
        note,
    )
}

pub fn dismiss_workflow_alert(
    db: &Db,
    request: &CommandRequest,
    alert_id: &str,
    note: Option<&str>,
) -> Result<WorkflowAlertView, CommandError> {
    resolve_workflow_alert(
        db,
        request,
        alert_id,
        WorkflowAlertEvent::Dismiss,
        DISMISS_WORKFLOW_ALERT,
        note,
    )
}

fn resolve_workflow_alert(
    db: &Db,
    request: &CommandRequest,
    alert_id: &str,
    event: WorkflowAlertEvent,
    op_name: &str,
    note: Option<&str>,
) -> Result<WorkflowAlertView, CommandError> {
    let alert_row: Option<(Option<String>, Option<String>)> = db
        .conn()
        .query_row(
            "SELECT office_id, patient_id FROM workflow_in_app_alert WHERE id = ?1",
            [alert_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let (office_id, patient_id) = alert_row.unwrap_or_default();
    let access = Access {
        permission: Permission::PatientView,
        office_id: office_id.as_deref(),
    };
    commands::run_refusable(
        db,
        op_name,
        request,
        access,
        patient_id.as_deref(),
        |db, command_id| -> Result<String, rusqlite::Error> {
            let status_raw: String = db.conn().query_row(
                "SELECT status FROM workflow_in_app_alert WHERE id = ?1",
                [alert_id],
                |row| row.get(0),
            )?;
            let current =
                WorkflowAlertState::parse(&status_raw).unwrap_or(WorkflowAlertState::Active);
            let next =
                alert_transition(current, event).map_err(|_| rusqlite::Error::InvalidQuery)?;
            let now = instant_text(db.now_utc());
            let clean_note = note.map(str::trim).filter(|s| !s.is_empty());
            db.conn().execute(
                "UPDATE workflow_in_app_alert \
                 SET status = ?1, acknowledged_by = ?2, acknowledged_at = ?3, \
                     acknowledgment_note = ?4, command_id = ?5 \
                 WHERE id = ?6",
                params![
                    next.as_str(),
                    request.user_id,
                    now,
                    clean_note,
                    command_id.id(),
                    alert_id,
                ],
            )?;
            commands::audit_success(
                db,
                request,
                op_name,
                ALERT_TABLE,
                alert_id,
                patient_id.as_deref(),
                command_id.id(),
            )?;
            Ok(alert_id.to_string())
        },
    )?;
    load_alert_by_id(db, alert_id).map_err(CommandError::Database)
}

fn load_alert_by_id(db: &Db, alert_id: &str) -> rusqlite::Result<WorkflowAlertView> {
    db.conn().query_row(
        "SELECT id, rule_id, run_id, office_id, patient_id, appointment_id, severity, \
                title, body, status, created_at, acknowledged_by, acknowledged_at, acknowledgment_note \
         FROM workflow_in_app_alert WHERE id = ?1",
        [alert_id],
        |row| {
            let status_raw: String = row.get(9)?;
            let status =
                WorkflowAlertState::parse(&status_raw).unwrap_or(WorkflowAlertState::Active);
            Ok(WorkflowAlertView {
                id: row.get(0)?,
                rule_id: row.get(1)?,
                run_id: row.get(2)?,
                office_id: row.get(3)?,
                patient_id: row.get(4)?,
                appointment_id: row.get(5)?,
                severity: row.get(6)?,
                title: row.get(7)?,
                body: row.get(8)?,
                status,
                created_at: row.get(10)?,
                acknowledged_by: row.get(11)?,
                acknowledged_at: row.get(12)?,
                acknowledgment_note: row.get(13)?,
                allowed_actions: alert_allowed_actions(status)
                    .into_iter()
                    .map(|a| a.as_str())
                    .collect(),
            })
        },
    )
}
