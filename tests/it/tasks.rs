use std::collections::BTreeSet;

use crate::common::*;
use prakari::task_lifecycle::{
    TaskAction, TaskEvent, TaskRefusal, TaskState, allowed_actions, transition,
};

fn index_table(db: &prakari::db::Db, index_name: &str) -> Option<String> {
    db.conn()
        .query_row(
            "SELECT tbl_name FROM sqlite_master WHERE type = 'index' AND name = ?1",
            [index_name],
            |row| row.get(0),
        )
        .ok()
}

fn index_columns(db: &prakari::db::Db, index_name: &str) -> Vec<String> {
    let mut stmt = db
        .conn()
        .prepare(&format!(
            "SELECT name FROM pragma_index_info('{index_name}') ORDER BY seqno"
        ))
        .expect("prepare pragma_index_info");
    stmt.query_map([], |row| row.get(0))
        .expect("query pragma_index_info")
        .collect::<Result<Vec<String>, _>>()
        .expect("collect index columns")
}

fn fk_columns(db: &prakari::db::Db, table: &str) -> BTreeSet<String> {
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

#[test]
fn every_staff_task_state_and_event_follows_the_transition_table() {
    let expected: &[(TaskState, TaskEvent, Result<TaskState, TaskRefusal>)] = &[
        (TaskState::Open, TaskEvent::Assign, Ok(TaskState::Open)),
        (TaskState::Open, TaskEvent::Snooze, Ok(TaskState::Snoozed)),
        (
            TaskState::Open,
            TaskEvent::Reopen,
            Err(TaskRefusal::AlreadyOpen),
        ),
        (
            TaskState::Open,
            TaskEvent::Complete,
            Ok(TaskState::Completed),
        ),
        (TaskState::Open, TaskEvent::Cancel, Ok(TaskState::Cancelled)),
        (
            TaskState::Snoozed,
            TaskEvent::Assign,
            Ok(TaskState::Snoozed),
        ),
        (
            TaskState::Snoozed,
            TaskEvent::Snooze,
            Ok(TaskState::Snoozed),
        ),
        (TaskState::Snoozed, TaskEvent::Reopen, Ok(TaskState::Open)),
        (
            TaskState::Snoozed,
            TaskEvent::Complete,
            Ok(TaskState::Completed),
        ),
        (
            TaskState::Snoozed,
            TaskEvent::Cancel,
            Ok(TaskState::Cancelled),
        ),
        (
            TaskState::Completed,
            TaskEvent::Assign,
            Err(TaskRefusal::AlreadyCompleted),
        ),
        (
            TaskState::Completed,
            TaskEvent::Snooze,
            Err(TaskRefusal::AlreadyCompleted),
        ),
        (TaskState::Completed, TaskEvent::Reopen, Ok(TaskState::Open)),
        (
            TaskState::Completed,
            TaskEvent::Complete,
            Err(TaskRefusal::AlreadyCompleted),
        ),
        (
            TaskState::Completed,
            TaskEvent::Cancel,
            Err(TaskRefusal::AlreadyCompleted),
        ),
        (
            TaskState::Cancelled,
            TaskEvent::Assign,
            Err(TaskRefusal::AlreadyCancelled),
        ),
        (
            TaskState::Cancelled,
            TaskEvent::Snooze,
            Err(TaskRefusal::AlreadyCancelled),
        ),
        (TaskState::Cancelled, TaskEvent::Reopen, Ok(TaskState::Open)),
        (
            TaskState::Cancelled,
            TaskEvent::Complete,
            Err(TaskRefusal::AlreadyCancelled),
        ),
        (
            TaskState::Cancelled,
            TaskEvent::Cancel,
            Err(TaskRefusal::AlreadyCancelled),
        ),
    ];

    assert_eq!(expected.len(), TaskState::ALL.len() * TaskEvent::ALL.len());
    for &(state, event, ref outcome) in expected {
        assert_eq!(transition(state, event), *outcome, "{state:?} + {event:?}");
    }

    assert_eq!(
        allowed_actions(TaskState::Open),
        vec![
            TaskAction::Assign,
            TaskAction::Snooze,
            TaskAction::Complete,
            TaskAction::Cancel,
        ]
    );
    assert_eq!(
        allowed_actions(TaskState::Snoozed),
        vec![
            TaskAction::Assign,
            TaskAction::Snooze,
            TaskAction::Reopen,
            TaskAction::Complete,
            TaskAction::Cancel,
        ]
    );
    assert_eq!(
        allowed_actions(TaskState::Completed),
        vec![TaskAction::Reopen]
    );
    assert_eq!(
        allowed_actions(TaskState::Cancelled),
        vec![TaskAction::Reopen]
    );

    for state in TaskState::ALL {
        let actions = allowed_actions(state);
        for event in TaskEvent::ALL {
            let expected_allowed = transition(state, event).is_ok();
            let listed = actions
                .iter()
                .any(|action| action.as_str() == event.as_str());
            assert_eq!(listed, expected_allowed, "{state:?} + {event:?}");
        }
    }
}

#[test]
fn staff_task_schema_enforces_checks_triggers_immutability_and_fk_indexes() {
    let db = prakari_db();
    prakari_fixture(&db);
    insert_prakari_actor(&db);
    let (patient_id, _) = new_patient(&db, "tk-schema-patient", "Alice", "Vance");
    let conn = db.conn();

    let expected_task_indexes: &[(&str, &str, &[&str])] = &[
        ("staff_task_practice", "staff_task", &["practice_id"]),
        ("staff_task_office", "staff_task", &["office_id"]),
        ("staff_task_patient", "staff_task", &["patient_id"]),
        (
            "staff_task_assigned_user",
            "staff_task",
            &["assigned_user_id"],
        ),
        (
            "staff_task_assigned_role",
            "staff_task",
            &["assigned_role_id"],
        ),
        ("staff_task_created_by", "staff_task", &["created_by"]),
        ("staff_task_completed_by", "staff_task", &["completed_by"]),
        ("staff_task_command", "staff_task", &["command_id"]),
        (
            "staff_task_office_status_due",
            "staff_task",
            &["office_id", "status", "due_on"],
        ),
        (
            "staff_task_event_task",
            "staff_task_event",
            &["task_id", "position"],
        ),
        ("staff_task_event_user", "staff_task_event", &["user_id"]),
        (
            "staff_task_event_assigned_user",
            "staff_task_event",
            &["assigned_user_id"],
        ),
        (
            "staff_task_event_assigned_role",
            "staff_task_event",
            &["assigned_role_id"],
        ),
        (
            "staff_task_event_command",
            "staff_task_event",
            &["command_id"],
        ),
    ];

    for &(name, table, cols) in expected_task_indexes {
        assert_eq!(index_table(&db, name).as_deref(), Some(table), "{name}");
        assert_eq!(
            index_columns(&db, name),
            cols.iter().map(|c| (*c).to_string()).collect::<Vec<_>>(),
            "{name}"
        );
    }

    for table in ["staff_task", "staff_task_event"] {
        let fks = fk_columns(&db, table);
        let indexed_leading: BTreeSet<String> = expected_task_indexes
            .iter()
            .filter(|&&(_, t, _)| t == table)
            .map(|&(_, _, cols)| cols[0].to_string())
            .collect();
        for fk in fks {
            assert!(
                indexed_leading.contains(&fk),
                "foreign key column {table}.{fk} has no leading index"
            );
        }
    }

    let role_id: String = conn
        .query_row("SELECT id FROM role LIMIT 1", [], |row| row.get(0))
        .expect("seed role");
    let cmd_id: String = conn
        .query_row("SELECT id FROM command LIMIT 1", [], |row| row.get(0))
        .expect("seed command");
    let cmd_id = cmd_id.as_str();

    let insert_sql = "INSERT INTO staff_task ( \
        id, practice_id, office_id, patient_id, entity_kind, entity_id, title, notes, \
        priority, status, assigned_user_id, assigned_role_id, due_on, snoozed_until, \
        created_by, created_at, completed_by, completed_at, completion_note, command_id \
    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)";

    conn.execute(
        insert_sql,
        rusqlite::params![
            "01TK0000000000000000000001",
            PRAKARI_PRACTICE,
            PRAKARI_OFFICE,
            patient_id.as_str(),
            "patient",
            patient_id.as_str(),
            "Call Delta Dental on denied claim",
            "Check EOB code",
            "urgent",
            "open",
            PRAKARI_ACTOR,
            Option::<&str>::None,
            "2026-12-05",
            Option::<&str>::None,
            PRAKARI_ACTOR,
            "2026-12-02T14:00:00Z",
            Option::<&str>::None,
            Option::<&str>::None,
            Option::<&str>::None,
            cmd_id,
        ],
    )
    .expect("valid open patient task");

    conn.execute(
        insert_sql,
        rusqlite::params![
            "01TK0000000000000000000002",
            PRAKARI_PRACTICE,
            PRAKARI_OFFICE,
            Option::<&str>::None,
            "none",
            Option::<&str>::None,
            "Order composite refills",
            Option::<&str>::None,
            "fyi",
            "snoozed",
            Option::<&str>::None,
            role_id.as_str(),
            Option::<&str>::None,
            "2026-12-10",
            PRAKARI_ACTOR,
            "2026-12-02T14:00:00Z",
            Option::<&str>::None,
            Option::<&str>::None,
            Option::<&str>::None,
            cmd_id,
        ],
    )
    .expect("valid snoozed office task");

    conn.execute(
        insert_sql,
        rusqlite::params![
            "01TK0000000000000000000003",
            PRAKARI_PRACTICE,
            PRAKARI_OFFICE,
            patient_id.as_str(),
            "claim",
            "01CLM000000000000000000001",
            "Confirm claim receipt",
            Option::<&str>::None,
            "important",
            "completed",
            Option::<&str>::None,
            Option::<&str>::None,
            "2026-12-04",
            Option::<&str>::None,
            PRAKARI_ACTOR,
            "2026-12-02T14:00:00Z",
            PRAKARI_ACTOR,
            "2026-12-02T15:00:00Z",
            "Confirmed received by rep",
            cmd_id,
        ],
    )
    .expect("valid completed claim task");

    let bad_status = conn.execute(
        insert_sql,
        rusqlite::params![
            "01TKBAD0000000000000000001",
            PRAKARI_PRACTICE,
            PRAKARI_OFFICE,
            Option::<&str>::None,
            "none",
            Option::<&str>::None,
            "Bad status",
            Option::<&str>::None,
            "important",
            "archived",
            Option::<&str>::None,
            Option::<&str>::None,
            Option::<&str>::None,
            Option::<&str>::None,
            PRAKARI_ACTOR,
            "2026-12-02T14:00:00Z",
            Option::<&str>::None,
            Option::<&str>::None,
            Option::<&str>::None,
            cmd_id,
        ],
    );
    assert!(bad_status.is_err());

    let bad_priority = conn.execute(
        insert_sql,
        rusqlite::params![
            "01TKBAD0000000000000000002",
            PRAKARI_PRACTICE,
            PRAKARI_OFFICE,
            Option::<&str>::None,
            "none",
            Option::<&str>::None,
            "Bad priority",
            Option::<&str>::None,
            "critical",
            "open",
            Option::<&str>::None,
            Option::<&str>::None,
            Option::<&str>::None,
            Option::<&str>::None,
            PRAKARI_ACTOR,
            "2026-12-02T14:00:00Z",
            Option::<&str>::None,
            Option::<&str>::None,
            Option::<&str>::None,
            cmd_id,
        ],
    );
    assert!(bad_priority.is_err());

    let bad_entity_kind = conn.execute(
        insert_sql,
        rusqlite::params![
            "01TKBAD0000000000000000003",
            PRAKARI_PRACTICE,
            PRAKARI_OFFICE,
            Option::<&str>::None,
            "invoice",
            "inv-1",
            "Bad entity kind",
            Option::<&str>::None,
            "important",
            "open",
            Option::<&str>::None,
            Option::<&str>::None,
            Option::<&str>::None,
            Option::<&str>::None,
            PRAKARI_ACTOR,
            "2026-12-02T14:00:00Z",
            Option::<&str>::None,
            Option::<&str>::None,
            Option::<&str>::None,
            cmd_id,
        ],
    );
    assert!(bad_entity_kind.is_err());

    let none_with_entity_id = conn.execute(
        insert_sql,
        rusqlite::params![
            "01TKBAD0000000000000000004",
            PRAKARI_PRACTICE,
            PRAKARI_OFFICE,
            Option::<&str>::None,
            "none",
            "stray-id",
            "None with entity id",
            Option::<&str>::None,
            "important",
            "open",
            Option::<&str>::None,
            Option::<&str>::None,
            Option::<&str>::None,
            Option::<&str>::None,
            PRAKARI_ACTOR,
            "2026-12-02T14:00:00Z",
            Option::<&str>::None,
            Option::<&str>::None,
            Option::<&str>::None,
            cmd_id,
        ],
    );
    assert!(none_with_entity_id.is_err());

    let claim_without_entity_id = conn.execute(
        insert_sql,
        rusqlite::params![
            "01TKBAD0000000000000000005",
            PRAKARI_PRACTICE,
            PRAKARI_OFFICE,
            Option::<&str>::None,
            "claim",
            Option::<&str>::None,
            "Claim without id",
            Option::<&str>::None,
            "important",
            "open",
            Option::<&str>::None,
            Option::<&str>::None,
            Option::<&str>::None,
            Option::<&str>::None,
            PRAKARI_ACTOR,
            "2026-12-02T14:00:00Z",
            Option::<&str>::None,
            Option::<&str>::None,
            Option::<&str>::None,
            cmd_id,
        ],
    );
    assert!(claim_without_entity_id.is_err());

    let patient_entity_mismatch = conn.execute(
        insert_sql,
        rusqlite::params![
            "01TKBAD0000000000000000006",
            PRAKARI_PRACTICE,
            PRAKARI_OFFICE,
            Option::<&str>::None,
            "patient",
            patient_id.as_str(),
            "Patient entity missing patient_id",
            Option::<&str>::None,
            "important",
            "open",
            Option::<&str>::None,
            Option::<&str>::None,
            Option::<&str>::None,
            Option::<&str>::None,
            PRAKARI_ACTOR,
            "2026-12-02T14:00:00Z",
            Option::<&str>::None,
            Option::<&str>::None,
            Option::<&str>::None,
            cmd_id,
        ],
    );
    assert!(patient_entity_mismatch.is_err());

    let snoozed_without_date = conn.execute(
        insert_sql,
        rusqlite::params![
            "01TKBAD0000000000000000007",
            PRAKARI_PRACTICE,
            PRAKARI_OFFICE,
            Option::<&str>::None,
            "none",
            Option::<&str>::None,
            "Snoozed without date",
            Option::<&str>::None,
            "important",
            "snoozed",
            Option::<&str>::None,
            Option::<&str>::None,
            Option::<&str>::None,
            Option::<&str>::None,
            PRAKARI_ACTOR,
            "2026-12-02T14:00:00Z",
            Option::<&str>::None,
            Option::<&str>::None,
            Option::<&str>::None,
            cmd_id,
        ],
    );
    assert!(snoozed_without_date.is_err());

    let open_with_snooze_date = conn.execute(
        insert_sql,
        rusqlite::params![
            "01TKBAD0000000000000000008",
            PRAKARI_PRACTICE,
            PRAKARI_OFFICE,
            Option::<&str>::None,
            "none",
            Option::<&str>::None,
            "Open with snooze date",
            Option::<&str>::None,
            "important",
            "open",
            Option::<&str>::None,
            Option::<&str>::None,
            Option::<&str>::None,
            "2026-12-10",
            PRAKARI_ACTOR,
            "2026-12-02T14:00:00Z",
            Option::<&str>::None,
            Option::<&str>::None,
            Option::<&str>::None,
            cmd_id,
        ],
    );
    assert!(open_with_snooze_date.is_err());

    let both_user_and_role = conn.execute(
        insert_sql,
        rusqlite::params![
            "01TKBAD0000000000000000009",
            PRAKARI_PRACTICE,
            PRAKARI_OFFICE,
            Option::<&str>::None,
            "none",
            Option::<&str>::None,
            "Both user and role",
            Option::<&str>::None,
            "important",
            "open",
            PRAKARI_ACTOR,
            role_id.as_str(),
            Option::<&str>::None,
            Option::<&str>::None,
            PRAKARI_ACTOR,
            "2026-12-02T14:00:00Z",
            Option::<&str>::None,
            Option::<&str>::None,
            Option::<&str>::None,
            cmd_id,
        ],
    );
    assert!(both_user_and_role.is_err());

    let completed_without_actor = conn.execute(
        insert_sql,
        rusqlite::params![
            "01TKBAD0000000000000000010",
            PRAKARI_PRACTICE,
            PRAKARI_OFFICE,
            Option::<&str>::None,
            "none",
            Option::<&str>::None,
            "Completed without actor",
            Option::<&str>::None,
            "important",
            "completed",
            Option::<&str>::None,
            Option::<&str>::None,
            Option::<&str>::None,
            Option::<&str>::None,
            PRAKARI_ACTOR,
            "2026-12-02T14:00:00Z",
            Option::<&str>::None,
            "2026-12-02T15:00:00Z",
            Option::<&str>::None,
            cmd_id,
        ],
    );
    assert!(completed_without_actor.is_err());

    let open_with_completion_note = conn.execute(
        insert_sql,
        rusqlite::params![
            "01TKBAD0000000000000000011",
            PRAKARI_PRACTICE,
            PRAKARI_OFFICE,
            Option::<&str>::None,
            "none",
            Option::<&str>::None,
            "Open with completion note",
            Option::<&str>::None,
            "important",
            "open",
            Option::<&str>::None,
            Option::<&str>::None,
            Option::<&str>::None,
            Option::<&str>::None,
            PRAKARI_ACTOR,
            "2026-12-02T14:00:00Z",
            Option::<&str>::None,
            Option::<&str>::None,
            "Stray note",
            cmd_id,
        ],
    );
    assert!(open_with_completion_note.is_err());

    let delete_task = conn.execute(
        "DELETE FROM staff_task WHERE id = '01TK0000000000000000000001'",
        [],
    );
    assert!(delete_task.is_err());

    let insert_event_sql = "INSERT INTO staff_task_event ( \
        id, position, task_id, event_type, occurred_at, user_id, \
        assigned_user_id, assigned_role_id, snoozed_until, note, command_id \
    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)";

    conn.execute(
        insert_event_sql,
        rusqlite::params![
            "01TKEV00000000000000000001",
            1,
            "01TK0000000000000000000001",
            "created",
            "2026-12-02T14:00:00Z",
            PRAKARI_ACTOR,
            PRAKARI_ACTOR,
            Option::<&str>::None,
            Option::<&str>::None,
            Option::<&str>::None,
            cmd_id,
        ],
    )
    .expect("valid created event");

    let snooze_event_no_date = conn.execute(
        insert_event_sql,
        rusqlite::params![
            "01TKEV00000000000000000002",
            2,
            "01TK0000000000000000000001",
            "snoozed",
            "2026-12-02T14:01:00Z",
            PRAKARI_ACTOR,
            Option::<&str>::None,
            Option::<&str>::None,
            Option::<&str>::None,
            Option::<&str>::None,
            cmd_id,
        ],
    );
    assert!(snooze_event_no_date.is_err());

    let cancel_event_no_reason = conn.execute(
        insert_event_sql,
        rusqlite::params![
            "01TKEV00000000000000000003",
            3,
            "01TK0000000000000000000001",
            "cancelled",
            "2026-12-02T14:02:00Z",
            PRAKARI_ACTOR,
            Option::<&str>::None,
            Option::<&str>::None,
            Option::<&str>::None,
            Option::<&str>::None,
            cmd_id,
        ],
    );
    assert!(cancel_event_no_reason.is_err());

    let update_event = conn.execute(
        "UPDATE staff_task_event SET note = 'tampered' WHERE id = '01TKEV00000000000000000001'",
        [],
    );
    assert!(update_event.is_err());

    let delete_event = conn.execute(
        "DELETE FROM staff_task_event WHERE id = '01TKEV00000000000000000001'",
        [],
    );
    assert!(delete_event.is_err());
}
