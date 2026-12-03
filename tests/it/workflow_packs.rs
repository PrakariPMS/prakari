use prakari::commands::Reader;
use prakari::permissions::Permission;
use prakari::tasks::{NewStaffTask, TaskEntityKind, TaskPriority, create_staff_task};
use prakari::workflow_rule_lifecycle::WorkflowRuleState;
use prakari::workflow_run_lifecycle::{WorkflowApprovalState, WorkflowRunState};
use prakari::workflows::criteria::{
    ActionSpec, AlertSeverity, CriteriaNode, CriteriaOp, LeafPredicate, RuleSpec, ScheduleCohort,
    TriggerSpec,
};
use prakari::workflows::packs::{
    RULE_PACK_SCHEMA_VERSION, RulePack, RulePackDependencies, RulePackRule, export_rule_pack,
    import_rule_pack, preview_rule_pack_import,
};
use prakari::workflows::preview::preview_workflow_rule;
use prakari::workflows::runner::{dispatch_domain_event_range, evaluate_domain_event};
use prakari::workflows::{
    NewWorkflowRuleDraft, approve_and_activate_rule_version, create_workflow_rule_draft,
    list_workflow_approvals, list_workflow_rule_versions, list_workflow_rules, pause_workflow_rule,
    resolve_workflow_approval, resume_workflow_rule, rollback_workflow_rule_version,
    save_workflow_rule_version, set_global_automation_pause, submit_rule_for_approval,
};
use serde_json::json;

use crate::common::*;

fn sample_spec(title: &str) -> RuleSpec {
    RuleSpec {
        trigger: TriggerSpec::Schedule {
            cohort: ScheduleCohort::DueRecall,
            min_days_elapsed: 0,
        },
        criteria: CriteriaNode::All {
            all: vec![CriteriaNode::Predicate(LeafPredicate {
                field: "has_outreach_stop".to_string(),
                op: CriteriaOp::Eq,
                value: Some(json!(false)),
            })],
        },
        actions: vec![ActionSpec::CreateStaffTask {
            title: title.to_string(),
            notes: Some("Recall outreach".to_string()),
            priority: "important".to_string(),
            due_in_days: Some(2),
            delay_minutes: None,
        }],
    }
}

#[test]
fn dry_run_preview_produces_zero_writes_across_command_outbox_task_and_run_tables() {
    let books = books();
    let actor = "01WFPACKACTOR0000000000001";
    insert_user(&books.db, actor, "Manager");
    create_role(&books.db, "role-wf-pack", "WF Pack", &Permission::ALL);
    assign_role(&books.db, actor, "role-wf-pack", None);

    let cmd_before = count(&books.db, "SELECT COUNT(*) FROM command");
    let outbox_before = count(&books.db, "SELECT COUNT(*) FROM outbox_message");
    let task_before = count(&books.db, "SELECT COUNT(*) FROM staff_task");
    let run_before = count(&books.db, "SELECT COUNT(*) FROM workflow_run");

    let spec = sample_spec("Dry run task");
    let preview = preview_workflow_rule(&books.db, &Reader { user_id: actor }, &spec, None, 10)
        .expect("preview succeeds");
    assert!(preview.evaluated_count >= 1);
    assert!(preview.matched_count >= 1);
    assert!(!preview.samples.is_empty());
    assert_eq!(preview.samples[0].planned_actions.len(), 1);

    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM command"), cmd_before);
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM outbox_message"),
        outbox_before
    );
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM staff_task"),
        task_before
    );
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM workflow_run"),
        run_before
    );
}

#[test]
fn rule_version_governance_rollback_global_pause_and_staged_approvals() {
    let books = books();
    let actor = "01WFPACKACTOR0000000000002";
    insert_user(&books.db, actor, "Owner");
    create_role(&books.db, "role-wf-gov", "WF Gov", &Permission::ALL);
    assign_role(&books.db, actor, "role-wf-gov", None);

    let spec_v1 = RuleSpec {
        trigger: TriggerSpec::DomainEvent {
            event_types: vec!["task.created".to_string()],
        },
        criteria: CriteriaNode::All { all: vec![] },
        actions: vec![ActionSpec::ProposeRecordWrite {
            proposed_action: "add_recall_override".to_string(),
            summary: "Propose 3-month recall interval".to_string(),
            payload: json!({ "interval_months": 3 }),
            delay_minutes: None,
        }],
    };
    let created = create_workflow_rule_draft(
        &books.db,
        &request_by(actor, "gov-create", "gov-create"),
        &NewWorkflowRuleDraft {
            slug: "propose-recall-change",
            name: "Propose Recall Change",
            description: Some("Stages recall updates for human approval"),
            office_id: Some(PRAKARI_OFFICE),
            debounce_seconds: 0,
            max_recursion_depth: 3,
            spec: &spec_v1,
        },
    )
    .expect("create draft");
    assert_eq!(created.status, WorkflowRuleState::Draft);
    assert_eq!(created.current_version_number, 1);
    assert_eq!(created.active_version_number, None);

    let spec_v2 = RuleSpec {
        trigger: TriggerSpec::DomainEvent {
            event_types: vec!["task.created".to_string()],
        },
        criteria: CriteriaNode::All { all: vec![] },
        actions: vec![ActionSpec::InAppAlert {
            severity: AlertSeverity::Important,
            title: "V2 alert".to_string(),
            body: "Updated in version 2".to_string(),
            delay_minutes: None,
        }],
    };
    let saved_v2 = save_workflow_rule_version(
        &books.db,
        &request_by(actor, "gov-v2", "gov-v2"),
        &created.id,
        &spec_v2,
    )
    .expect("save v2");
    assert_eq!(saved_v2.current_version_number, 2);

    let submitted = submit_rule_for_approval(
        &books.db,
        &request_by(actor, "gov-submit", "gov-submit"),
        &created.id,
    )
    .expect("submit");
    assert_eq!(submitted.status, WorkflowRuleState::PendingApproval);

    let active = approve_and_activate_rule_version(
        &books.db,
        &request_by(actor, "gov-act", "gov-act"),
        &created.id,
        Some(2),
    )
    .expect("activate v2");
    assert_eq!(active.status, WorkflowRuleState::Active);
    assert_eq!(active.active_version_number, Some(2));

    let rolled = rollback_workflow_rule_version(
        &books.db,
        &request_by(actor, "gov-rb", "gov-rb"),
        &created.id,
        1,
    )
    .expect("rollback to v1");
    assert_eq!(rolled.status, WorkflowRuleState::Active);
    assert_eq!(rolled.active_version_number, Some(1));
    assert_eq!(
        list_workflow_rule_versions(&books.db, &Reader { user_id: actor }, &created.id)
            .unwrap()
            .unwrap()
            .len(),
        2
    );

    let paused = pause_workflow_rule(
        &books.db,
        &request_by(actor, "gov-pause", "gov-pause"),
        &created.id,
    )
    .expect("pause");
    assert_eq!(paused.status, WorkflowRuleState::Paused);
    let resumed = resume_workflow_rule(
        &books.db,
        &request_by(actor, "gov-resume", "gov-resume"),
        &created.id,
    )
    .expect("resume");
    assert_eq!(resumed.status, WorkflowRuleState::Active);

    create_staff_task(
        &books.db,
        &request_by(actor, "gov-ev-1", "gov-ev-1"),
        &NewStaffTask {
            office_id: PRAKARI_OFFICE,
            patient_id: Some(&books.patient_id),
            entity_kind: TaskEntityKind::Patient,
            entity_id: Some(&books.patient_id),
            title: "Trigger approval",
            notes: None,
            priority: TaskPriority::Important,
            assigned_user_id: None,
            assigned_role_id: None,
            due_on: None,
        },
    )
    .expect("create task");
    let c1 = books.db.latest_domain_event_cursor().unwrap();
    let eval = evaluate_domain_event(&books.db, c1).expect("eval");
    assert_eq!(eval.runs_awaiting_approval, 1);

    let approvals = list_workflow_approvals(&books.db, &Reader { user_id: actor }, true).unwrap();
    assert_eq!(approvals.len(), 1);
    assert_eq!(approvals[0].status, WorkflowApprovalState::Pending);

    let approved = resolve_workflow_approval(
        &books.db,
        &request_by(actor, "gov-appr", "gov-appr"),
        &approvals[0].id,
        true,
        Some("Approved by practice owner"),
    )
    .expect("approve");
    assert_eq!(approved.status, WorkflowApprovalState::Approved);
    let run_status: String = books
        .db
        .conn()
        .query_row(
            "SELECT status FROM workflow_run WHERE id = ?1",
            [&approved.run_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(run_status, WorkflowRunState::Completed.as_str());

    let gp = set_global_automation_pause(
        &books.db,
        &request_by(actor, "gov-gp", "gov-gp"),
        true,
        Some("Year-end audit freeze"),
    )
    .expect("global pause");
    assert!(gp.global_paused);

    let before = books.db.latest_domain_event_cursor().unwrap();
    create_staff_task(
        &books.db,
        &request_by(actor, "gov-ev-2", "gov-ev-2"),
        &NewStaffTask {
            office_id: PRAKARI_OFFICE,
            patient_id: Some(&books.patient_id),
            entity_kind: TaskEntityKind::Patient,
            entity_id: Some(&books.patient_id),
            title: "While paused",
            notes: None,
            priority: TaskPriority::Fyi,
            assigned_user_id: None,
            assigned_role_id: None,
            due_on: None,
        },
    )
    .expect("create task while paused");
    let after = books.db.latest_domain_event_cursor().unwrap();
    let paused_report = dispatch_domain_event_range(&books.db, before, after).unwrap();
    assert_eq!(paused_report.runs_created, 0);
}

#[test]
fn rule_pack_export_preview_and_draft_first_import_report_missing_dependencies_and_conflicts() {
    let books = books();
    let actor = "01WFPACKACTOR0000000000003";
    insert_user(&books.db, actor, "Pack Owner");
    create_role(&books.db, "role-wf-pack2", "WF Pack2", &Permission::ALL);
    assign_role(&books.db, actor, "role-wf-pack2", None);

    create_workflow_rule_draft(
        &books.db,
        &request_by(actor, "pack-seed", "pack-seed"),
        &NewWorkflowRuleDraft {
            slug: "crown-followup",
            name: "Crown Follow-up",
            description: None,
            office_id: None,
            debounce_seconds: 0,
            max_recursion_depth: 3,
            spec: &sample_spec("Follow up on crown"),
        },
    )
    .expect("seed rule");

    let exported = export_rule_pack(&books.db, &Reader { user_id: actor }, "Starter Pack", &[])
        .expect("export pack");
    assert_eq!(exported.schema_version, RULE_PACK_SCHEMA_VERSION);
    assert_eq!(exported.rules.len(), 1);

    let incoming = RulePack {
        schema_version: RULE_PACK_SCHEMA_VERSION.to_string(),
        pack_name: "Imported Pack".to_string(),
        description: Some("With missing deps and conflict".to_string()),
        exported_at: "2026-12-01T00:00:00.000Z".to_string(),
        rules: vec![RulePackRule {
            slug: "crown-followup".to_string(),
            name: "Crown Follow-up Imported".to_string(),
            description: None,
            debounce_seconds: 0,
            max_recursion_depth: 3,
            spec: sample_spec("Imported crown task"),
        }],
        saved_worklists: vec![],
        templates: vec![],
        dependencies: RulePackDependencies {
            recall_types: vec!["Nonexistent Perio Maint".to_string()],
            procedure_codes: vec!["ZZ9999".to_string()],
        },
    };

    let preview = preview_rule_pack_import(&books.db, &Reader { user_id: actor }, &incoming)
        .expect("preview import");
    assert!(preview.schema_valid);
    assert_eq!(preview.valid_rule_count, 1);
    assert_eq!(preview.conflicts.len(), 1);
    assert_eq!(preview.missing_dependencies.len(), 2);

    let imported = import_rule_pack(
        &books.db,
        &request_by(actor, "pack-imp", "pack-imp"),
        &incoming,
    )
    .expect("import pack");
    assert_eq!(imported.imported_rule_ids.len(), 1);
    assert_eq!(imported.conflicts.len(), 1);
    assert_eq!(imported.missing_dependencies.len(), 2);

    let overview = list_workflow_rules(&books.db, &Reader { user_id: actor }).unwrap();
    let imported_rule = overview
        .rules
        .iter()
        .find(|r| r.id == imported.imported_rule_ids[0])
        .expect("imported rule exists");
    assert_eq!(
        imported_rule.status,
        WorkflowRuleState::Draft,
        "imported rule packs must ALWAYS land in Draft state"
    );
    assert_ne!(imported_rule.slug, "crown-followup");
}
