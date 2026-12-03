use std::collections::BTreeSet;

use crate::common::*;
use prakari::db::Db;
use prakari::workflow_rule_lifecycle::{
    self as rule_lc, WorkflowRuleAction, WorkflowRuleEvent, WorkflowRuleRefusal, WorkflowRuleState,
};
use prakari::workflow_run_lifecycle::{
    self as run_lc, WorkflowAlertAction, WorkflowAlertEvent, WorkflowAlertRefusal,
    WorkflowAlertState, WorkflowApprovalAction, WorkflowApprovalEvent, WorkflowApprovalRefusal,
    WorkflowApprovalState, WorkflowRunAction, WorkflowRunEvent, WorkflowRunRefusal,
    WorkflowRunState, WorkflowStepAction, WorkflowStepEvent, WorkflowStepRefusal,
    WorkflowStepState,
};

fn fk_columns(db: &Db, table: &str) -> BTreeSet<String> {
    let mut stmt = db
        .conn()
        .prepare(&format!(
            "SELECT \"from\" FROM pragma_foreign_key_list('{table}')"
        ))
        .expect("prepare pragma_foreign_key_list");
    stmt.query_map([], |row| row.get(0))
        .expect("query pragma_foreign_key_list")
        .collect::<Result<BTreeSet<String>, _>>()
        .expect("collect fk columns")
}

fn leading_indexed_columns(db: &Db, table: &str) -> BTreeSet<String> {
    let mut idx_stmt = db
        .conn()
        .prepare("SELECT name FROM sqlite_master WHERE type = 'index' AND tbl_name = ?1")
        .expect("prepare index list");
    let names: Vec<String> = idx_stmt
        .query_map([table], |row| row.get(0))
        .expect("query index list")
        .collect::<Result<Vec<_>, _>>()
        .expect("collect index names");
    let mut cols = BTreeSet::new();
    for name in names {
        let mut info = db
            .conn()
            .prepare(&format!(
                "SELECT name FROM pragma_index_info('{name}') WHERE seqno = 0"
            ))
            .expect("prepare pragma_index_info");
        if let Ok(col) = info.query_row([], |row| row.get::<_, String>(0)) {
            cols.insert(col);
        }
    }
    cols
}

#[test]
fn every_workflow_rule_state_and_event_follows_the_transition_table() {
    use WorkflowRuleEvent as E;
    use WorkflowRuleRefusal as R;
    use WorkflowRuleState as S;

    let expected: &[(S, E, Result<S, R>)] = &[
        (S::Draft, E::SubmitForApproval, Ok(S::PendingApproval)),
        (S::Draft, E::Approve, Err(R::NotPendingApproval)),
        (S::Draft, E::Reject, Err(R::NotPendingApproval)),
        (S::Draft, E::Activate, Ok(S::Active)),
        (S::Draft, E::Pause, Err(R::NotActive)),
        (S::Draft, E::Resume, Err(R::NotPaused)),
        (S::Draft, E::Rollback, Err(R::CannotRollbackDraft)),
        (S::Draft, E::Archive, Ok(S::Archived)),
        (S::PendingApproval, E::SubmitForApproval, Err(R::NotDraft)),
        (S::PendingApproval, E::Approve, Ok(S::Active)),
        (S::PendingApproval, E::Reject, Ok(S::Draft)),
        (S::PendingApproval, E::Activate, Err(R::NotDraft)),
        (S::PendingApproval, E::Pause, Err(R::NotActive)),
        (S::PendingApproval, E::Resume, Err(R::NotPaused)),
        (S::PendingApproval, E::Rollback, Err(R::CannotRollbackDraft)),
        (S::PendingApproval, E::Archive, Ok(S::Archived)),
        (S::Active, E::SubmitForApproval, Err(R::NotDraft)),
        (S::Active, E::Approve, Err(R::NotPendingApproval)),
        (S::Active, E::Reject, Err(R::NotPendingApproval)),
        (S::Active, E::Activate, Err(R::NotDraft)),
        (S::Active, E::Pause, Ok(S::Paused)),
        (S::Active, E::Resume, Err(R::NotPaused)),
        (S::Active, E::Rollback, Ok(S::Active)),
        (S::Active, E::Archive, Ok(S::Archived)),
        (S::Paused, E::SubmitForApproval, Err(R::NotDraft)),
        (S::Paused, E::Approve, Err(R::NotPendingApproval)),
        (S::Paused, E::Reject, Err(R::NotPendingApproval)),
        (S::Paused, E::Activate, Err(R::NotDraft)),
        (S::Paused, E::Pause, Err(R::NotActive)),
        (S::Paused, E::Resume, Ok(S::Active)),
        (S::Paused, E::Rollback, Ok(S::Paused)),
        (S::Paused, E::Archive, Ok(S::Archived)),
        (S::Archived, E::SubmitForApproval, Err(R::AlreadyArchived)),
        (S::Archived, E::Approve, Err(R::AlreadyArchived)),
        (S::Archived, E::Reject, Err(R::AlreadyArchived)),
        (S::Archived, E::Activate, Err(R::AlreadyArchived)),
        (S::Archived, E::Pause, Err(R::AlreadyArchived)),
        (S::Archived, E::Resume, Err(R::AlreadyArchived)),
        (S::Archived, E::Rollback, Err(R::AlreadyArchived)),
        (S::Archived, E::Archive, Err(R::AlreadyArchived)),
    ];

    assert_eq!(expected.len(), S::ALL.len() * E::ALL.len());
    for (state, event, want) in expected {
        assert_eq!(rule_lc::transition(*state, *event), *want);
    }
    assert_eq!(
        rule_lc::allowed_actions(S::Draft),
        vec![
            WorkflowRuleAction::SubmitForApproval,
            WorkflowRuleAction::Activate,
            WorkflowRuleAction::Archive,
        ]
    );
    assert!(rule_lc::allowed_actions(S::Archived).is_empty());
    for s in S::ALL {
        assert_eq!(S::parse(s.as_str()), Some(s));
    }
}

#[test]
fn every_workflow_run_state_and_event_follows_the_transition_table() {
    use WorkflowRunEvent as E;
    use WorkflowRunRefusal as R;
    use WorkflowRunState as S;

    let expected: &[(S, E, Result<S, R>)] = &[
        (S::Pending, E::Start, Ok(S::Running)),
        (S::Pending, E::Delay, Err(R::InvalidTransition)),
        (S::Pending, E::RequireApproval, Err(R::InvalidTransition)),
        (S::Pending, E::Approve, Err(R::InvalidTransition)),
        (S::Pending, E::Reject, Err(R::InvalidTransition)),
        (S::Pending, E::Complete, Err(R::InvalidTransition)),
        (S::Pending, E::Skip, Ok(S::Skipped)),
        (S::Pending, E::Fail, Ok(S::Failed)),
        (S::Pending, E::Retry, Err(R::InvalidTransition)),
        (S::Pending, E::Cancel, Ok(S::Cancelled)),
        (S::Running, E::Start, Err(R::InvalidTransition)),
        (S::Running, E::Delay, Ok(S::WaitingDelay)),
        (S::Running, E::RequireApproval, Ok(S::AwaitingApproval)),
        (S::Running, E::Approve, Err(R::InvalidTransition)),
        (S::Running, E::Reject, Err(R::InvalidTransition)),
        (S::Running, E::Complete, Ok(S::Completed)),
        (S::Running, E::Skip, Ok(S::Skipped)),
        (S::Running, E::Fail, Ok(S::Failed)),
        (S::Running, E::Retry, Err(R::InvalidTransition)),
        (S::Running, E::Cancel, Ok(S::Cancelled)),
        (S::WaitingDelay, E::Start, Ok(S::Running)),
        (S::WaitingDelay, E::Delay, Err(R::InvalidTransition)),
        (
            S::WaitingDelay,
            E::RequireApproval,
            Err(R::InvalidTransition),
        ),
        (S::WaitingDelay, E::Approve, Err(R::InvalidTransition)),
        (S::WaitingDelay, E::Reject, Err(R::InvalidTransition)),
        (S::WaitingDelay, E::Complete, Err(R::InvalidTransition)),
        (S::WaitingDelay, E::Skip, Ok(S::Skipped)),
        (S::WaitingDelay, E::Fail, Ok(S::Failed)),
        (S::WaitingDelay, E::Retry, Err(R::InvalidTransition)),
        (S::WaitingDelay, E::Cancel, Ok(S::Cancelled)),
        (S::AwaitingApproval, E::Start, Err(R::InvalidTransition)),
        (S::AwaitingApproval, E::Delay, Err(R::InvalidTransition)),
        (
            S::AwaitingApproval,
            E::RequireApproval,
            Err(R::InvalidTransition),
        ),
        (S::AwaitingApproval, E::Approve, Ok(S::Running)),
        (S::AwaitingApproval, E::Reject, Ok(S::Cancelled)),
        (S::AwaitingApproval, E::Complete, Err(R::InvalidTransition)),
        (S::AwaitingApproval, E::Skip, Err(R::InvalidTransition)),
        (S::AwaitingApproval, E::Fail, Ok(S::Failed)),
        (S::AwaitingApproval, E::Retry, Err(R::InvalidTransition)),
        (S::AwaitingApproval, E::Cancel, Ok(S::Cancelled)),
        (S::Completed, E::Start, Err(R::AlreadyTerminal)),
        (S::Completed, E::Delay, Err(R::AlreadyTerminal)),
        (S::Completed, E::RequireApproval, Err(R::AlreadyTerminal)),
        (S::Completed, E::Approve, Err(R::AlreadyTerminal)),
        (S::Completed, E::Reject, Err(R::AlreadyTerminal)),
        (S::Completed, E::Complete, Err(R::AlreadyTerminal)),
        (S::Completed, E::Skip, Err(R::AlreadyTerminal)),
        (S::Completed, E::Fail, Err(R::AlreadyTerminal)),
        (S::Completed, E::Retry, Err(R::AlreadyTerminal)),
        (S::Completed, E::Cancel, Err(R::AlreadyTerminal)),
        (S::Skipped, E::Start, Err(R::AlreadyTerminal)),
        (S::Skipped, E::Delay, Err(R::AlreadyTerminal)),
        (S::Skipped, E::RequireApproval, Err(R::AlreadyTerminal)),
        (S::Skipped, E::Approve, Err(R::AlreadyTerminal)),
        (S::Skipped, E::Reject, Err(R::AlreadyTerminal)),
        (S::Skipped, E::Complete, Err(R::AlreadyTerminal)),
        (S::Skipped, E::Skip, Err(R::AlreadyTerminal)),
        (S::Skipped, E::Fail, Err(R::AlreadyTerminal)),
        (S::Skipped, E::Retry, Err(R::AlreadyTerminal)),
        (S::Skipped, E::Cancel, Err(R::AlreadyTerminal)),
        (S::Failed, E::Start, Err(R::InvalidTransition)),
        (S::Failed, E::Delay, Err(R::InvalidTransition)),
        (S::Failed, E::RequireApproval, Err(R::InvalidTransition)),
        (S::Failed, E::Approve, Err(R::InvalidTransition)),
        (S::Failed, E::Reject, Err(R::InvalidTransition)),
        (S::Failed, E::Complete, Err(R::InvalidTransition)),
        (S::Failed, E::Skip, Err(R::InvalidTransition)),
        (S::Failed, E::Fail, Err(R::InvalidTransition)),
        (S::Failed, E::Retry, Ok(S::Running)),
        (S::Failed, E::Cancel, Ok(S::Cancelled)),
        (S::Cancelled, E::Start, Err(R::AlreadyTerminal)),
        (S::Cancelled, E::Delay, Err(R::AlreadyTerminal)),
        (S::Cancelled, E::RequireApproval, Err(R::AlreadyTerminal)),
        (S::Cancelled, E::Approve, Err(R::AlreadyTerminal)),
        (S::Cancelled, E::Reject, Err(R::AlreadyTerminal)),
        (S::Cancelled, E::Complete, Err(R::AlreadyTerminal)),
        (S::Cancelled, E::Skip, Err(R::AlreadyTerminal)),
        (S::Cancelled, E::Fail, Err(R::AlreadyTerminal)),
        (S::Cancelled, E::Retry, Err(R::AlreadyTerminal)),
        (S::Cancelled, E::Cancel, Err(R::AlreadyTerminal)),
    ];

    assert_eq!(expected.len(), S::ALL.len() * E::ALL.len());
    for (state, event, want) in expected {
        assert_eq!(run_lc::transition(*state, *event), *want);
    }
    assert_eq!(
        run_lc::allowed_actions(S::Failed),
        vec![WorkflowRunAction::Retry, WorkflowRunAction::Cancel]
    );
    assert!(run_lc::allowed_actions(S::Completed).is_empty());
    for s in S::ALL {
        assert_eq!(S::parse(s.as_str()), Some(s));
    }
}

#[test]
fn every_workflow_step_state_and_event_follows_the_transition_table() {
    use WorkflowStepEvent as E;
    use WorkflowStepRefusal as R;
    use WorkflowStepState as S;

    let expected: &[(S, E, Result<S, R>)] = &[
        (S::Pending, E::Complete, Ok(S::Completed)),
        (S::Pending, E::Skip, Ok(S::Skipped)),
        (S::Pending, E::Fail, Ok(S::Failed)),
        (S::Pending, E::Retry, Err(R::InvalidTransition)),
        (S::Pending, E::Cancel, Ok(S::Cancelled)),
        (S::Completed, E::Complete, Err(R::AlreadyTerminal)),
        (S::Completed, E::Skip, Err(R::AlreadyTerminal)),
        (S::Completed, E::Fail, Err(R::AlreadyTerminal)),
        (S::Completed, E::Retry, Err(R::AlreadyTerminal)),
        (S::Completed, E::Cancel, Err(R::AlreadyTerminal)),
        (S::Skipped, E::Complete, Err(R::AlreadyTerminal)),
        (S::Skipped, E::Skip, Err(R::AlreadyTerminal)),
        (S::Skipped, E::Fail, Err(R::AlreadyTerminal)),
        (S::Skipped, E::Retry, Err(R::AlreadyTerminal)),
        (S::Skipped, E::Cancel, Err(R::AlreadyTerminal)),
        (S::Failed, E::Complete, Err(R::InvalidTransition)),
        (S::Failed, E::Skip, Err(R::InvalidTransition)),
        (S::Failed, E::Fail, Err(R::InvalidTransition)),
        (S::Failed, E::Retry, Ok(S::Pending)),
        (S::Failed, E::Cancel, Ok(S::Cancelled)),
        (S::Cancelled, E::Complete, Err(R::AlreadyTerminal)),
        (S::Cancelled, E::Skip, Err(R::AlreadyTerminal)),
        (S::Cancelled, E::Fail, Err(R::AlreadyTerminal)),
        (S::Cancelled, E::Retry, Err(R::AlreadyTerminal)),
        (S::Cancelled, E::Cancel, Err(R::AlreadyTerminal)),
    ];

    assert_eq!(expected.len(), S::ALL.len() * E::ALL.len());
    for (state, event, want) in expected {
        assert_eq!(run_lc::step_transition(*state, *event), *want);
    }
    assert_eq!(
        run_lc::step_allowed_actions(S::Failed),
        vec![WorkflowStepAction::Retry, WorkflowStepAction::Cancel]
    );
    assert!(run_lc::step_allowed_actions(S::Completed).is_empty());
    for s in S::ALL {
        assert_eq!(S::parse(s.as_str()), Some(s));
    }
}

#[test]
fn every_workflow_approval_state_and_event_follows_the_transition_table() {
    use WorkflowApprovalEvent as E;
    use WorkflowApprovalRefusal as R;
    use WorkflowApprovalState as S;

    let expected: &[(S, E, Result<S, R>)] = &[
        (S::Pending, E::Approve, Ok(S::Approved)),
        (S::Pending, E::Reject, Ok(S::Rejected)),
        (S::Pending, E::Expire, Ok(S::Expired)),
        (S::Approved, E::Approve, Err(R::AlreadyDecided)),
        (S::Approved, E::Reject, Err(R::AlreadyDecided)),
        (S::Approved, E::Expire, Err(R::AlreadyDecided)),
        (S::Rejected, E::Approve, Err(R::AlreadyDecided)),
        (S::Rejected, E::Reject, Err(R::AlreadyDecided)),
        (S::Rejected, E::Expire, Err(R::AlreadyDecided)),
        (S::Expired, E::Approve, Err(R::AlreadyDecided)),
        (S::Expired, E::Reject, Err(R::AlreadyDecided)),
        (S::Expired, E::Expire, Err(R::AlreadyDecided)),
    ];

    assert_eq!(expected.len(), S::ALL.len() * E::ALL.len());
    for (state, event, want) in expected {
        assert_eq!(run_lc::approval_transition(*state, *event), *want);
    }
    assert_eq!(
        run_lc::approval_allowed_actions(S::Pending),
        vec![
            WorkflowApprovalAction::Approve,
            WorkflowApprovalAction::Reject,
            WorkflowApprovalAction::Expire,
        ]
    );
    assert!(run_lc::approval_allowed_actions(S::Approved).is_empty());
    for s in S::ALL {
        assert_eq!(S::parse(s.as_str()), Some(s));
    }
}

#[test]
fn every_workflow_alert_state_and_event_follows_the_transition_table() {
    use WorkflowAlertEvent as E;
    use WorkflowAlertRefusal as R;
    use WorkflowAlertState as S;

    let expected: &[(S, E, Result<S, R>)] = &[
        (S::Active, E::Acknowledge, Ok(S::Acknowledged)),
        (S::Active, E::Dismiss, Ok(S::Dismissed)),
        (S::Acknowledged, E::Acknowledge, Err(R::AlreadyResolved)),
        (S::Acknowledged, E::Dismiss, Err(R::AlreadyResolved)),
        (S::Dismissed, E::Acknowledge, Err(R::AlreadyResolved)),
        (S::Dismissed, E::Dismiss, Err(R::AlreadyResolved)),
    ];

    assert_eq!(expected.len(), S::ALL.len() * E::ALL.len());
    for (state, event, want) in expected {
        assert_eq!(run_lc::alert_transition(*state, *event), *want);
    }
    assert_eq!(
        run_lc::alert_allowed_actions(S::Active),
        vec![
            WorkflowAlertAction::Acknowledge,
            WorkflowAlertAction::Dismiss,
        ]
    );
    assert!(run_lc::alert_allowed_actions(S::Acknowledged).is_empty());
    for s in S::ALL {
        assert_eq!(S::parse(s.as_str()), Some(s));
    }
}

#[test]
fn workflow_tables_index_every_foreign_key_and_enforce_version_immutability() {
    let books = books();
    let tables = [
        "workflow_setting",
        "workflow_rule",
        "workflow_rule_version",
        "workflow_run",
        "workflow_step",
        "workflow_approval",
        "workflow_in_app_alert",
    ];
    for table in tables {
        let leading = leading_indexed_columns(&books.db, table);
        for fk_col in fk_columns(&books.db, table) {
            if table == "workflow_setting" && fk_col == "practice_id" {
                continue;
            }
            assert!(
                leading.contains(&fk_col),
                "{table} FK column {fk_col} must have a leading index"
            );
        }
    }

    books
        .db
        .conn()
        .execute(
            "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
             VALUES ('01WFCMD0000000000000000001', ?1, 'seed_wf', 'wf-key', 'h', '{}', '2026-12-01T00:00:00.000Z')",
            [PRAKARI_ACTOR],
        )
        .expect("insert seed command");

    books
        .db
        .conn()
        .execute(
            "INSERT INTO workflow_rule (id, practice_id, office_id, slug, name, status, current_version_number, active_version_number, created_by, created_at, updated_at, command_id) \
             VALUES ('01WFRULE000000000000000001', ?1, ?2, 'premed-checkin', 'Premed Check-in Alert', 'draft', 1, NULL, ?3, '2026-12-01T00:00:00.000Z', '2026-12-01T00:00:00.000Z', '01WFCMD0000000000000000001')",
            rusqlite::params![PRAKARI_PRACTICE, PRAKARI_OFFICE, PRAKARI_ACTOR],
        )
        .expect("insert workflow_rule");

    books
        .db
        .conn()
        .execute(
            "INSERT INTO workflow_rule_version (id, rule_id, version_number, trigger_kind, trigger_json, criteria_json, actions_json, authored_by, created_at, command_id) \
             VALUES ('01WFVER0000000000000000001', '01WFRULE000000000000000001', 1, 'domain_event', '{\"event_types\":[\"appointment.arrived\"]}', '{\"all\":[]}', '[]', ?1, '2026-12-01T00:00:00.000Z', '01WFCMD0000000000000000001')",
            [PRAKARI_ACTOR],
        )
        .expect("insert workflow_rule_version");

    let upd = books
        .db
        .conn()
        .execute(
            "UPDATE workflow_rule_version SET criteria_json = '{\"any\":[]}' WHERE id = '01WFVER0000000000000000001'",
            [],
        )
        .expect_err("workflow_rule_version UPDATE must abort");
    assert!(
        upd.to_string()
            .contains("workflow rule version is immutable")
    );

    let del = books
        .db
        .conn()
        .execute(
            "DELETE FROM workflow_rule_version WHERE id = '01WFVER0000000000000000001'",
            [],
        )
        .expect_err("workflow_rule_version DELETE must abort");
    assert!(
        del.to_string()
            .contains("workflow rule version is immutable")
    );

    let active_no_ver = books
        .db
        .conn()
        .execute(
            "UPDATE workflow_rule SET status = 'active', active_version_number = NULL WHERE id = '01WFRULE000000000000000001'",
            [],
        );
    assert!(
        active_no_ver.is_err(),
        "active rule must require active_version_number"
    );
}
