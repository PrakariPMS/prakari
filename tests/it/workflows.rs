use chrono::Datelike;
use prakari::commands::Reader;
use prakari::db::Db;
use prakari::exceptions::{DailyExceptionsFilter, ExceptionKind, daily_exceptions};
use prakari::history::{EntryDetails, HistoryAction, record_risk_flag};
use prakari::local_time::LocalRange;
use prakari::permissions::Permission;
use prakari::schedule::{NewAppointment, ResourceSegment, book_appointment, mark_arrived};
use prakari::tasks::{NewStaffTask, TaskEntityKind, TaskPriority, create_staff_task};
use prakari::workflow_rule_lifecycle::WorkflowRuleState;
use prakari::workflow_run_lifecycle::{WorkflowAlertState, WorkflowRunState, WorkflowStepState};
use prakari::workflows::actions::{acknowledge_workflow_alert, list_workflow_alerts};
use prakari::workflows::criteria::{
    ActionSpec, AlertSeverity, ContextBag, CriteriaNode, CriteriaOp, LeafPredicate, RuleSpec,
    TriggerSpec, evaluate_criteria, validate_rule_spec,
};
use prakari::workflows::runner::{
    dispatch_domain_event_range, evaluate_domain_event, resume_due_workflow_runs,
    retry_failed_workflow_run,
};
use prakari::workflows::{get_workflow_run, list_workflow_runs};
use serde_json::json;

use crate::common::*;

#[allow(clippy::too_many_arguments)]
fn insert_active_rule(
    db: &Db,
    rule_id: &str,
    version_id: &str,
    slug: &str,
    name: &str,
    actor: &str,
    debounce_seconds: i64,
    max_recursion_depth: i64,
    spec: &RuleSpec,
) {
    let cmd_id = format!("01WFC{}", &rule_id[5..]);
    db.conn()
        .execute(
            "INSERT OR IGNORE INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
             VALUES (?1, ?2, 'seed_rule', ?1, 'h', '{}', '2026-12-01T00:00:00.000Z')",
            rusqlite::params![cmd_id, actor],
        )
        .expect("insert seed command");
    db.conn()
        .execute(
            "INSERT INTO workflow_rule \
             (id, practice_id, office_id, slug, name, status, current_version_number, active_version_number, \
              debounce_seconds, max_recursion_depth, created_by, created_at, updated_at, command_id) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1, 1, ?7, ?8, ?9, '2026-12-01T00:00:00.000Z', '2026-12-01T00:00:00.000Z', ?10)",
            rusqlite::params![
                rule_id,
                PRAKARI_PRACTICE,
                PRAKARI_OFFICE,
                slug,
                name,
                WorkflowRuleState::Active.as_str(),
                debounce_seconds,
                max_recursion_depth,
                actor,
                cmd_id,
            ],
        )
        .expect("insert workflow_rule");
    db.conn()
        .execute(
            "INSERT INTO workflow_rule_version \
             (id, rule_id, version_number, trigger_kind, trigger_json, criteria_json, actions_json, \
              authored_by, approved_by, created_at, command_id) \
             VALUES (?1, ?2, 1, ?3, ?4, ?5, ?6, ?7, ?7, '2026-12-01T00:00:00.000Z', ?8)",
            rusqlite::params![
                version_id,
                rule_id,
                spec.trigger.kind_str(),
                serde_json::to_string(&spec.trigger).unwrap(),
                serde_json::to_string(&spec.criteria).unwrap(),
                serde_json::to_string(&spec.actions).unwrap(),
                actor,
                cmd_id,
            ],
        )
        .expect("insert workflow_rule_version");
}

fn seed_all_perms_actor(db: &Db, actor: &str) {
    insert_user(db, actor, "Workflow Owner");
    create_role(db, "role-wf-all", "WF All", &Permission::ALL);
    assign_role(db, actor, "role-wf-all", None);
}

fn seed_booking_resources(db: &Db, operatory: &str) {
    let today = building_today(db);
    let tomorrow = today.succ_opt().unwrap();
    db.conn()
        .execute(
            "INSERT INTO operatory (id, office_id, name) VALUES (?1, ?2, 'Chair 1')",
            rusqlite::params![operatory, PRAKARI_OFFICE],
        )
        .expect("insert operatory");
    db.conn()
        .execute(
            "INSERT OR IGNORE INTO provider_office (provider_id, office_id, effective_from) \
             VALUES (?1, ?2, '2020-01-01')",
            rusqlite::params![PRAKARI_PROVIDER, PRAKARI_OFFICE],
        )
        .expect("insert provider_office");
    for day in [today, tomorrow] {
        let wd = day.weekday().num_days_from_sunday() as i64;
        db.conn()
            .execute(
                "INSERT INTO availability_rule (office_id, provider_id, weekday, start_time, end_time, effective_from) \
                 VALUES (?1, ?2, ?3, '08:00', '18:00', '2020-01-01')",
                rusqlite::params![PRAKARI_OFFICE, PRAKARI_PROVIDER, wd],
            )
            .expect("insert provider availability");
        db.conn()
            .execute(
                "INSERT INTO availability_rule (office_id, operatory_id, weekday, start_time, end_time, effective_from) \
                 VALUES (?1, ?2, ?3, '08:00', '18:00', '2020-01-01')",
                rusqlite::params![PRAKARI_OFFICE, operatory, wd],
            )
            .expect("insert operatory availability");
    }
}

#[test]
fn criteria_ast_evaluates_all_any_none_and_explicit_missing_values() {
    let node = CriteriaNode::All {
        all: vec![
            CriteriaNode::Any {
                any: vec![
                    CriteriaNode::Predicate(LeafPredicate {
                        field: "has_premed_flag".to_string(),
                        op: CriteriaOp::Eq,
                        value: Some(json!(true)),
                    }),
                    CriteriaNode::Predicate(LeafPredicate {
                        field: "open_balance_cents".to_string(),
                        op: CriteriaOp::Gte,
                        value: Some(json!(10000)),
                    }),
                ],
            },
            CriteriaNode::None {
                none: vec![CriteriaNode::Predicate(LeafPredicate {
                    field: "has_outreach_stop".to_string(),
                    op: CriteriaOp::Eq,
                    value: Some(json!(true)),
                })],
            },
            CriteriaNode::Predicate(LeafPredicate {
                field: "reason_code".to_string(),
                op: CriteriaOp::IsMissing,
                value: None,
            }),
        ],
    };

    let ctx_match = ContextBag::from_entries(vec![
        ("has_premed_flag".to_string(), json!(true)),
        ("has_outreach_stop".to_string(), json!(false)),
    ]);
    let trace_ok = evaluate_criteria(&node, &ctx_match);
    assert!(trace_ok.matched);
    assert_eq!(trace_ok.predicates.len(), 4);
    assert!(trace_ok.predicates[3].matched);

    let null_gt = CriteriaNode::Predicate(LeafPredicate {
        field: "claim_age_days".to_string(),
        op: CriteriaOp::Gt,
        value: Some(json!(0)),
    });
    let trace_null = evaluate_criteria(&null_gt, &ContextBag::default());
    assert!(
        !trace_null.matched,
        "missing numeric field must never pass Gt"
    );

    let bad_spec = RuleSpec {
        trigger: TriggerSpec::DomainEvent {
            event_types: vec!["not.a.real.event".to_string()],
        },
        criteria: CriteriaNode::Predicate(LeafPredicate {
            field: "arbitrary_sql_col".to_string(),
            op: CriteriaOp::Eq,
            value: Some(json!(1)),
        }),
        actions: vec![],
    };
    let errs = validate_rule_spec(&bad_spec).expect_err("invalid spec must be rejected");
    assert!(errs.len() >= 3);
}

#[test]
fn patient_who_books_mid_sequence_exits_delayed_workflow_step_on_live_recheck() {
    let books = books();
    let actor = "01WFACTOR00000000000000001";
    seed_all_perms_actor(&books.db, actor);
    let operatory = "01WFOP00000000000000000001";
    seed_booking_resources(&books.db, operatory);

    let spec = RuleSpec {
        trigger: TriggerSpec::DomainEvent {
            event_types: vec!["task.created".to_string()],
        },
        criteria: CriteriaNode::All {
            all: vec![CriteriaNode::Predicate(LeafPredicate {
                field: "has_future_appointment".to_string(),
                op: CriteriaOp::Eq,
                value: Some(json!(false)),
            })],
        },
        actions: vec![ActionSpec::CreateStaffTask {
            title: "Delayed recall follow-up".to_string(),
            notes: Some("Call patient to schedule".to_string()),
            priority: "important".to_string(),
            due_in_days: Some(3),
            delay_minutes: Some(60),
        }],
    };
    assert!(validate_rule_spec(&spec).is_ok());
    insert_active_rule(
        &books.db,
        "01WFRULEDELAY0000000000001",
        "01WFVERDELAY00000000000001",
        "delayed-recall-followup",
        "Delayed Recall Follow-up",
        actor,
        0,
        3,
        &spec,
    );

    create_staff_task(
        &books.db,
        &request_by(actor, "wf-trigger-1", "wf-trigger-1"),
        &NewStaffTask {
            office_id: PRAKARI_OFFICE,
            patient_id: Some(&books.patient_id),
            entity_kind: TaskEntityKind::Patient,
            entity_id: Some(&books.patient_id),
            title: "Initial recall check",
            notes: None,
            priority: TaskPriority::Fyi,
            assigned_user_id: None,
            assigned_role_id: None,
            due_on: None,
        },
    )
    .expect("create initial task");

    let cursor = books.db.latest_domain_event_cursor().unwrap();
    let first = evaluate_domain_event(&books.db, cursor).expect("evaluate event");
    assert_eq!(first.runs_delayed, 1);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM staff_task"), 1);

    let tomorrow = building_today(&books.db).succ_opt().unwrap().to_string();
    let start = format!("{tomorrow}T10:00:00");
    let end = format!("{tomorrow}T10:30:00");
    let range = LocalRange {
        starts_local: Some(&start),
        ends_local: Some(&end),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    book_appointment(
        &books.db,
        &request_by(actor, "wf-book-mid", "wf-book-mid"),
        &NewAppointment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            visit: range,
            operatory: Some(ResourceSegment {
                resource_id: operatory,
                range,
            }),
            dentist: Some(ResourceSegment {
                resource_id: PRAKARI_PROVIDER,
                range,
            }),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .expect("book future visit mid-sequence");

    books
        .db
        .conn()
        .execute(
            "UPDATE workflow_run SET next_resume_at = '2000-01-01T00:00:00.000Z'",
            [],
        )
        .unwrap();
    books
        .db
        .conn()
        .execute(
            "UPDATE workflow_step SET delay_until = '2000-01-01T00:00:00.000Z'",
            [],
        )
        .unwrap();

    let resumed = resume_due_workflow_runs(&books.db).expect("resume due runs");
    assert_eq!(resumed.runs_skipped, 1);
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM staff_task"),
        1,
        "delayed follow-up task must NOT be created after patient booked"
    );

    let runs = list_workflow_runs(&books.db, &Reader { user_id: actor }, None, 20).unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].status, WorkflowRunState::Skipped);
    assert_eq!(runs[0].steps[0].status, WorkflowStepState::Skipped);
    assert!(runs[0].trace_json.contains("live_recheck"));
}

#[test]
fn replaying_same_event_and_retrying_steps_never_duplicate_side_effects() {
    let books = books();
    let actor = "01WFACTOR00000000000000002";
    seed_all_perms_actor(&books.db, actor);

    let spec = RuleSpec {
        trigger: TriggerSpec::DomainEvent {
            event_types: vec!["task.created".to_string()],
        },
        criteria: CriteriaNode::All {
            all: vec![CriteriaNode::Predicate(LeafPredicate {
                field: "priority".to_string(),
                op: CriteriaOp::Eq,
                value: Some(json!("urgent")),
            })],
        },
        actions: vec![ActionSpec::InAppAlert {
            severity: AlertSeverity::Urgent,
            title: "Urgent task alert".to_string(),
            body: "Review urgent patient task immediately.".to_string(),
            delay_minutes: None,
        }],
    };
    insert_active_rule(
        &books.db,
        "01WFRULEIDEM00000000000001",
        "01WFVERIDEM000000000000001",
        "urgent-task-alert",
        "Urgent Task Alert",
        actor,
        0,
        3,
        &spec,
    );

    create_staff_task(
        &books.db,
        &request_by(actor, "wf-idem-task", "wf-idem-task"),
        &NewStaffTask {
            office_id: PRAKARI_OFFICE,
            patient_id: Some(&books.patient_id),
            entity_kind: TaskEntityKind::Patient,
            entity_id: Some(&books.patient_id),
            title: "Urgent callback",
            notes: None,
            priority: TaskPriority::Urgent,
            assigned_user_id: None,
            assigned_role_id: None,
            due_on: None,
        },
    )
    .expect("create urgent task");

    let cursor = books.db.latest_domain_event_cursor().unwrap();
    let r1 = evaluate_domain_event(&books.db, cursor).expect("first eval");
    assert_eq!(r1.runs_completed, 1);
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM workflow_in_app_alert"),
        1
    );

    let r2 = evaluate_domain_event(&books.db, cursor).expect("replay eval");
    assert_eq!(r2.runs_created, 0);
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM workflow_in_app_alert"),
        1
    );

    let runs = list_workflow_runs(&books.db, &Reader { user_id: actor }, None, 10).unwrap();
    let run_id = runs[0].id.clone();
    books
        .db
        .conn()
        .execute(
            "UPDATE workflow_run SET status = ?1 WHERE id = ?2",
            rusqlite::params![WorkflowRunState::Failed.as_str(), run_id],
        )
        .unwrap();
    books
        .db
        .conn()
        .execute(
            "UPDATE workflow_step SET status = ?1 WHERE run_id = ?2",
            rusqlite::params![WorkflowStepState::Failed.as_str(), run_id],
        )
        .unwrap();

    let retried = retry_failed_workflow_run(&books.db, &run_id).unwrap();
    assert_eq!(retried, Some(WorkflowRunState::Completed));
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM workflow_in_app_alert"),
        1,
        "retrying a step must never duplicate an already-written alert"
    );
}

#[test]
fn cyclic_rule_pair_is_halted_by_recursion_guard_and_surfaces_in_exceptions() {
    let books = books();
    let actor = "01WFACTOR00000000000000003";
    seed_all_perms_actor(&books.db, actor);

    let spec_a = RuleSpec {
        trigger: TriggerSpec::DomainEvent {
            event_types: vec!["task.created".to_string()],
        },
        criteria: CriteriaNode::All { all: vec![] },
        actions: vec![ActionSpec::CreateStaffTask {
            title: "From Rule A".to_string(),
            notes: None,
            priority: "fyi".to_string(),
            due_in_days: None,
            delay_minutes: None,
        }],
    };
    let spec_b = RuleSpec {
        trigger: TriggerSpec::DomainEvent {
            event_types: vec!["task.created".to_string()],
        },
        criteria: CriteriaNode::All { all: vec![] },
        actions: vec![ActionSpec::CreateStaffTask {
            title: "From Rule B".to_string(),
            notes: None,
            priority: "fyi".to_string(),
            due_in_days: None,
            delay_minutes: None,
        }],
    };
    insert_active_rule(
        &books.db,
        "01WFRULECYCA00000000000001",
        "01WFVERCYCA000000000000001",
        "cycle-rule-a",
        "Cycle Rule A",
        actor,
        0,
        2,
        &spec_a,
    );
    insert_active_rule(
        &books.db,
        "01WFRULECYCB00000000000001",
        "01WFVERCYCB000000000000001",
        "cycle-rule-b",
        "Cycle Rule B",
        actor,
        0,
        2,
        &spec_b,
    );

    let before_cursor = books.db.latest_domain_event_cursor().unwrap();
    create_staff_task(
        &books.db,
        &request_by(actor, "wf-cycle-seed", "wf-cycle-seed"),
        &NewStaffTask {
            office_id: PRAKARI_OFFICE,
            patient_id: None,
            entity_kind: TaskEntityKind::None,
            entity_id: None,
            title: "Cycle starter",
            notes: None,
            priority: TaskPriority::Fyi,
            assigned_user_id: None,
            assigned_role_id: None,
            due_on: None,
        },
    )
    .expect("seed task");
    let after_cursor = books.db.latest_domain_event_cursor().unwrap();

    let report =
        dispatch_domain_event_range(&books.db, before_cursor, after_cursor).expect("dispatch");
    assert!(
        report.runs_failed >= 1,
        "cyclic rules must be caught by recursion guard"
    );

    let runs = list_workflow_runs(&books.db, &Reader { user_id: actor }, None, 50).unwrap();
    let failed = runs
        .iter()
        .find(|r| r.status == WorkflowRunState::Failed)
        .expect("failed run recorded");
    assert!(
        failed
            .error_message
            .as_deref()
            .unwrap_or("")
            .contains("recursion guard")
    );
    let detail = get_workflow_run(&books.db, &Reader { user_id: actor }, &failed.id)
        .unwrap()
        .unwrap();
    assert!(detail.trace_json.contains("recursion guard"));

    let exc = daily_exceptions(
        &books.db,
        &Reader { user_id: actor },
        &DailyExceptionsFilter::default(),
    )
    .unwrap();
    assert!(exc.items.iter().any(|item| {
        item.kind == ExceptionKind::IntegrationSyncFailures && item.summary.contains("failed run")
    }));
}

#[test]
fn checkin_premedication_in_app_alert_fires_deterministically_and_acknowledges() {
    let books = books();
    let actor = "01WFACTOR00000000000000004";
    seed_all_perms_actor(&books.db, actor);
    let operatory = "01WFOP00000000000000000002";
    seed_booking_resources(&books.db, operatory);

    record_risk_flag(
        &books.db,
        &request_by(actor, "wf-premed-flag", "wf-premed-flag"),
        &HistoryAction::Record {
            chart_id: &books.chart_id,
            details: EntryDetails {
                name: "premedication",
                detail: Some("Amoxicillin 2g 1hr prior"),
                source: None,
            },
        },
    )
    .expect("record premed risk flag");

    let spec = RuleSpec {
        trigger: TriggerSpec::DomainEvent {
            event_types: vec!["appointment.arrived".to_string()],
        },
        criteria: CriteriaNode::All {
            all: vec![CriteriaNode::Predicate(LeafPredicate {
                field: "has_premed_flag".to_string(),
                op: CriteriaOp::Eq,
                value: Some(json!(true)),
            })],
        },
        actions: vec![ActionSpec::InAppAlert {
            severity: AlertSeverity::Urgent,
            title: "Premedication Required".to_string(),
            body: "Verify antibiotic premedication before seating patient.".to_string(),
            delay_minutes: None,
        }],
    };
    insert_active_rule(
        &books.db,
        "01WFRULEPREM00000000000001",
        "01WFVERPREM000000000000001",
        "checkin-premed-alert",
        "Check-in Premedication Alert",
        actor,
        0,
        3,
        &spec,
    );

    let today = building_today(&books.db).to_string();
    let start = format!("{today}T09:00:00");
    let end = format!("{today}T09:30:00");
    let range = LocalRange {
        starts_local: Some(&start),
        ends_local: Some(&end),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    let appt = book_appointment(
        &books.db,
        &request_by(actor, "wf-premed-book", "wf-premed-book"),
        &NewAppointment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            visit: range,
            operatory: Some(ResourceSegment {
                resource_id: operatory,
                range,
            }),
            dentist: Some(ResourceSegment {
                resource_id: PRAKARI_PROVIDER,
                range,
            }),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .expect("book appt");

    let before_cursor = books.db.latest_domain_event_cursor().unwrap();
    mark_arrived(
        &books.db,
        &request_by(actor, "wf-premed-arr", "wf-premed-arr"),
        &appt.appointment_id,
    )
    .expect("arrive");
    let after_cursor = books.db.latest_domain_event_cursor().unwrap();

    let report = dispatch_domain_event_range(&books.db, before_cursor, after_cursor).unwrap();
    assert_eq!(report.runs_completed, 1);

    let alerts = list_workflow_alerts(
        &books.db,
        &Reader { user_id: actor },
        Some(&books.patient_id),
        None,
        true,
    )
    .unwrap();
    assert_eq!(alerts.len(), 1);
    assert_eq!(alerts[0].title, "Premedication Required");
    assert_eq!(alerts[0].status, WorkflowAlertState::Active);

    let acked = acknowledge_workflow_alert(
        &books.db,
        &request_by(actor, "wf-premed-ack", "wf-premed-ack"),
        &alerts[0].id,
        Some("Verified 2g taken at 8:00 AM"),
    )
    .unwrap();
    assert_eq!(acked.status, WorkflowAlertState::Acknowledged);
    assert_eq!(acked.acknowledged_by.as_deref(), Some(actor));
    assert!(acked.allowed_actions.is_empty());
}
