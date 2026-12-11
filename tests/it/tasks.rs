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
        let mut idx_stmt = conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'index' AND tbl_name = ?1")
            .unwrap();
        let idx_names: Vec<String> = idx_stmt
            .query_map([table], |row| row.get(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        let mut indexed_leading = BTreeSet::new();
        for name in idx_names {
            let mut info = conn
                .prepare(&format!(
                    "SELECT name FROM pragma_index_info('{name}') WHERE seqno = 0"
                ))
                .unwrap();
            if let Ok(col) = info.query_row([], |row| row.get::<_, String>(0)) {
                indexed_leading.insert(col);
            }
        }
        for fk in fks {
            assert!(
                indexed_leading.contains(&fk),
                "foreign key column {table}.{fk} has no leading (seqno = 0) index; leading={indexed_leading:?}"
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

#[test]
fn staff_task_commands_record_events_audit_obey_lifecycle_and_replay_idempotently() {
    use prakari::commands::CommandError;
    use prakari::dates::SqlDate;
    use prakari::tasks::{
        self, NewStaffTask, TaskAssignment, TaskEntityKind, TaskError, TaskPriority,
    };

    let db = prakari_db();
    prakari_fixture(&db);
    insert_prakari_actor(&db);
    let second_user = "01JA0000000000000000000091";
    insert_user(&db, second_user, "Billing Lead");
    let (patient_id, _) = new_patient(&db, "tk-cmd-patient", "Elena", "Morrow");
    let role_id: String = db
        .conn()
        .query_row("SELECT id FROM role LIMIT 1", [], |row| row.get(0))
        .expect("role");

    let today = building_today(&db);
    let due_day = SqlDate(today + chrono::Days::new(2));
    let snooze_day = SqlDate(today + chrono::Days::new(5));

    let new_task = NewStaffTask {
        office_id: PRAKARI_OFFICE,
        patient_id: Some(&patient_id),
        entity_kind: TaskEntityKind::Patient,
        entity_id: Some(&patient_id),
        title: "Call Delta Dental on denied claim",
        notes: Some("Check EOB rejection code"),
        priority: TaskPriority::Urgent,
        assigned_user_id: Some(PRAKARI_ACTOR),
        assigned_role_id: None,
        due_on: Some(due_day),
    };

    let created = tasks::create_staff_task(&db, &request("tk-create-1", "h1"), &new_task)
        .expect("create task");
    let replayed = tasks::create_staff_task(&db, &request("tk-create-1", "h1"), &new_task)
        .expect("replay create");
    assert_eq!(created.task.id, replayed.task.id);
    assert_eq!(created.task.status, TaskState::Open);
    assert_eq!(created.task.priority, TaskPriority::Urgent);
    assert_eq!(
        created.task.patient_id.as_deref(),
        Some(patient_id.as_str())
    );
    assert_eq!(created.task.patient_name.as_deref(), Some("Elena Morrow"));
    assert_eq!(created.events.len(), 1);
    assert_eq!(created.events[0].event_type, "created");

    let task_count: i64 = db
        .conn()
        .query_row("SELECT COUNT(*) FROM staff_task", [], |row| row.get(0))
        .unwrap();
    assert_eq!(task_count, 1);

    let assigned_role = tasks::assign_staff_task(
        &db,
        &request("tk-assign-role", "h2"),
        &created.task.id,
        &TaskAssignment {
            assigned_user_id: None,
            assigned_role_id: Some(&role_id),
        },
    )
    .expect("assign role");
    assert_eq!(assigned_role.task.assigned_user_id, None);
    assert_eq!(
        assigned_role.task.assigned_role_id.as_deref(),
        Some(role_id.as_str())
    );
    assert_eq!(assigned_role.events.len(), 2);
    assert_eq!(assigned_role.events[1].event_type, "assigned");

    let assigned_replay = tasks::assign_staff_task(
        &db,
        &request("tk-assign-role", "h2"),
        &created.task.id,
        &TaskAssignment {
            assigned_user_id: None,
            assigned_role_id: Some(&role_id),
        },
    )
    .expect("replay assign");
    assert_eq!(assigned_replay.events.len(), 2);

    let conflict = tasks::assign_staff_task(
        &db,
        &request("tk-assign-conflict", "h2b"),
        &created.task.id,
        &TaskAssignment {
            assigned_user_id: Some(second_user),
            assigned_role_id: Some(&role_id),
        },
    );
    assert!(matches!(
        conflict,
        Err(CommandError::Task(TaskError::AssigneeConflict))
    ));

    let bad_snooze = tasks::snooze_staff_task(
        &db,
        &request("tk-snooze-bad", "h3"),
        &created.task.id,
        SqlDate(today),
        None,
    );
    assert!(matches!(
        bad_snooze,
        Err(CommandError::Task(TaskError::SnoozeDateMustBeFuture))
    ));

    let snoozed = tasks::snooze_staff_task(
        &db,
        &request("tk-snooze-ok", "h4"),
        &created.task.id,
        snooze_day,
        Some("Waiting on payer portal update"),
    )
    .expect("snooze");
    assert_eq!(snoozed.task.status, TaskState::Snoozed);
    assert_eq!(snoozed.task.snoozed_until, Some(snooze_day));
    assert!(!snoozed.task.actionable);
    assert_eq!(snoozed.events.len(), 3);
    assert_eq!(snoozed.events[2].event_type, "snoozed");

    let completed = tasks::complete_staff_task(
        &db,
        &request("tk-complete-1", "h5"),
        &created.task.id,
        Some("Delta confirmed reprocessing under ref 9912"),
    )
    .expect("complete");
    assert_eq!(completed.task.status, TaskState::Completed);
    assert_eq!(completed.task.snoozed_until, None);
    assert_eq!(completed.task.completed_by.as_deref(), Some(PRAKARI_ACTOR));
    assert_eq!(
        completed.task.completion_note.as_deref(),
        Some("Delta confirmed reprocessing under ref 9912")
    );
    assert_eq!(completed.task.allowed_actions, vec![TaskAction::Reopen]);
    assert_eq!(completed.events.len(), 4);
    assert_eq!(completed.events[3].event_type, "completed");

    let assign_after_complete = tasks::assign_staff_task(
        &db,
        &request("tk-assign-closed", "h6"),
        &created.task.id,
        &TaskAssignment {
            assigned_user_id: Some(second_user),
            assigned_role_id: None,
        },
    );
    assert!(matches!(
        assign_after_complete,
        Err(CommandError::Task(TaskError::Lifecycle(
            TaskRefusal::AlreadyCompleted
        )))
    ));

    let reopened = tasks::reopen_staff_task(
        &db,
        &request("tk-reopen-1", "h7"),
        &created.task.id,
        Some("Payer requested secondary attachment"),
    )
    .expect("reopen");
    assert_eq!(reopened.task.status, TaskState::Open);
    assert_eq!(reopened.task.completed_by, None);
    assert_eq!(reopened.task.completed_at, None);
    assert_eq!(reopened.task.completion_note, None);
    assert_eq!(reopened.events.len(), 5);
    assert_eq!(reopened.events[3].event_type, "completed");
    assert_eq!(reopened.events[4].event_type, "reopened");

    let reopen_again =
        tasks::reopen_staff_task(&db, &request("tk-reopen-2", "h8"), &created.task.id, None);
    assert!(matches!(
        reopen_again,
        Err(CommandError::Task(TaskError::Lifecycle(
            TaskRefusal::AlreadyOpen
        )))
    ));

    let blank_cancel = tasks::cancel_staff_task(
        &db,
        &request("tk-cancel-blank", "h9"),
        &created.task.id,
        "   ",
    );
    assert!(matches!(
        blank_cancel,
        Err(CommandError::Task(TaskError::ReasonRequired))
    ));

    let cancelled = tasks::cancel_staff_task(
        &db,
        &request("tk-cancel-ok", "h10"),
        &created.task.id,
        "Duplicate follow-up",
    )
    .expect("cancel");
    assert_eq!(cancelled.task.status, TaskState::Cancelled);
    assert_eq!(cancelled.task.allowed_actions, vec![TaskAction::Reopen]);
    assert_eq!(cancelled.events.len(), 6);
    assert_eq!(cancelled.events[5].event_type, "cancelled");
    assert_eq!(
        cancelled.events[5].note.as_deref(),
        Some("Duplicate follow-up")
    );

    let audit_actions: Vec<String> = {
        let mut stmt = db
            .conn()
            .prepare(
                "SELECT action FROM audit_event \
                 WHERE target_table = 'staff_task' AND outcome = 'success' \
                 ORDER BY position ASC",
            )
            .unwrap();
        stmt.query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    };
    assert_eq!(
        audit_actions,
        vec![
            "create_staff_task",
            "assign_staff_task",
            "snooze_staff_task",
            "complete_staff_task",
            "reopen_staff_task",
            "cancel_staff_task",
        ]
    );
}

#[test]
fn list_tasks_and_overdue_report_handle_snooze_expiry_filters_office_scope_and_patient_privacy() {
    use chrono::{FixedOffset, TimeZone};
    use prakari::commands::{CommandError, Reader};
    use prakari::dates::SqlDate;
    use prakari::permissions::Permission;
    use prakari::reports::catalog;
    use prakari::reports::model::{Cell, ReportRequest};
    use prakari::tasks::{self, NewStaffTask, TaskEntityKind, TaskFilter, TaskPriority};

    let mut db = prakari_db();
    prakari_fixture(&db);
    insert_prakari_chicago_office(&db);
    insert_prakari_actor(&db);

    let (patient_id, _) = new_patient(&db, "tk-filter-pat", "Marcus", "Lin");
    let today = building_today(&db);
    let yesterday = SqlDate(today - chrono::Days::new(1));
    let tomorrow = SqlDate(today + chrono::Days::new(1));
    let in_two_days = SqlDate(today + chrono::Days::new(2));

    let overdue_patient_task = tasks::create_staff_task(
        &db,
        &request("tk-f-1", "f1"),
        &NewStaffTask {
            office_id: PRAKARI_OFFICE,
            patient_id: Some(&patient_id),
            entity_kind: TaskEntityKind::Patient,
            entity_id: Some(&patient_id),
            title: "Follow up on crown financing",
            notes: None,
            priority: TaskPriority::Urgent,
            assigned_user_id: Some(PRAKARI_ACTOR),
            assigned_role_id: None,
            due_on: Some(yesterday),
        },
    )
    .expect("create overdue patient task");

    let office_task = tasks::create_staff_task(
        &db,
        &request("tk-f-2", "f2"),
        &NewStaffTask {
            office_id: PRAKARI_OFFICE,
            patient_id: None,
            entity_kind: TaskEntityKind::None,
            entity_id: None,
            title: "Calibrate autoclave",
            notes: None,
            priority: TaskPriority::Important,
            assigned_user_id: None,
            assigned_role_id: None,
            due_on: Some(yesterday),
        },
    )
    .expect("create overdue office task");

    let snoozed_task = tasks::create_staff_task(
        &db,
        &request("tk-f-3", "f3"),
        &NewStaffTask {
            office_id: PRAKARI_OFFICE,
            patient_id: None,
            entity_kind: TaskEntityKind::None,
            entity_id: None,
            title: "Verify lab turnaround",
            notes: None,
            priority: TaskPriority::Fyi,
            assigned_user_id: Some(PRAKARI_ACTOR),
            assigned_role_id: None,
            due_on: Some(yesterday),
        },
    )
    .expect("create snoozed task");
    tasks::snooze_staff_task(
        &db,
        &request("tk-f-3-snz", "f3s"),
        &snoozed_task.task.id,
        tomorrow,
        None,
    )
    .expect("snooze until tomorrow");

    let chicago_task = tasks::create_staff_task(
        &db,
        &request("tk-f-4", "f4"),
        &NewStaffTask {
            office_id: PRAKARI_CHICAGO_OFFICE,
            patient_id: None,
            entity_kind: TaskEntityKind::None,
            entity_id: None,
            title: "Chicago front desk check",
            notes: None,
            priority: TaskPriority::Urgent,
            assigned_user_id: None,
            assigned_role_id: None,
            due_on: Some(yesterday),
        },
    )
    .expect("create chicago task");

    let denver_sched_only = "01JA0000000000000000000092";
    insert_user(&db, denver_sched_only, "Denver Schedule Only");
    create_role(
        &db,
        "role-sched-only",
        "Schedule only",
        &[Permission::ScheduleView],
    );
    assign_role(
        &db,
        denver_sched_only,
        "role-sched-only",
        Some(PRAKARI_OFFICE),
    );
    let sched_only_reader = Reader {
        user_id: denver_sched_only,
    };

    let visible_to_sched_only = tasks::list_tasks(&db, &sched_only_reader, &TaskFilter::default())
        .expect("sched only list");
    assert_eq!(visible_to_sched_only.len(), 1);
    assert_eq!(visible_to_sched_only[0].id, office_task.task.id);

    let denied_existing = tasks::list_patient_tasks(&db, &sched_only_reader, &patient_id, None);
    let denied_missing =
        tasks::list_patient_tasks(&db, &sched_only_reader, "01JA00000000000000000099ZZ", None);
    assert!(matches!(
        denied_existing,
        Err(CommandError::Forbidden {
            permission: Permission::PatientView
        })
    ));
    assert!(matches!(
        denied_missing,
        Err(CommandError::Forbidden {
            permission: Permission::PatientView
        })
    ));

    let report_sched_only = catalog::run_report(
        &db,
        &sched_only_reader,
        "overdue_tasks",
        &ReportRequest::default(),
    )
    .expect("overdue report without patient.view");
    assert_eq!(report_sched_only.rows.len(), 2);
    let patient_row = report_sched_only
        .rows
        .iter()
        .find(|row| row.key == overdue_patient_task.task.id)
        .expect("patient task row");
    assert_eq!(patient_row.cells[1], Cell::Text("Withheld".to_string()));
    assert!(
        report_sched_only
            .rows
            .iter()
            .all(|row| row.key != chicago_task.task.id && row.key != snoozed_task.task.id)
    );

    let report_full = catalog::run_report(&db, &READER, "overdue_tasks", &ReportRequest::default())
        .expect("overdue report full");
    let full_patient_row = report_full
        .rows
        .iter()
        .find(|row| row.key == overdue_patient_task.task.id)
        .expect("patient row");
    assert_eq!(
        full_patient_row.cells[1],
        Cell::Text("Marcus Lin".to_string())
    );
    assert_eq!(full_patient_row.cells[5], Cell::Number(1));

    let mine_tasks = tasks::list_tasks(
        &db,
        &READER,
        &TaskFilter {
            mine: true,
            ..TaskFilter::default()
        },
    )
    .expect("mine tasks");
    assert_eq!(
        mine_tasks.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
        vec![overdue_patient_task.task.id.as_str()]
    );

    let unassigned_denver = tasks::list_tasks(
        &db,
        &READER,
        &TaskFilter {
            unassigned: true,
            office_id: Some(PRAKARI_OFFICE),
            ..TaskFilter::default()
        },
    )
    .expect("unassigned denver");
    assert_eq!(
        unassigned_denver
            .iter()
            .map(|t| t.id.as_str())
            .collect::<Vec<_>>(),
        vec![office_task.task.id.as_str()]
    );

    let future_instant = FixedOffset::west_opt(6 * 3600)
        .unwrap()
        .from_local_datetime(&in_two_days.0.and_hms_opt(12, 0, 0).expect("noon"))
        .unwrap();
    db.set_clock(prakari::db::Clock::Fixed(future_instant));

    let after_snooze_expiry = tasks::list_tasks(
        &db,
        &READER,
        &TaskFilter {
            mine: true,
            overdue_only: true,
            ..TaskFilter::default()
        },
    )
    .expect("expired snooze becomes actionable");
    assert_eq!(
        after_snooze_expiry
            .iter()
            .map(|t| t.id.as_str())
            .collect::<Vec<_>>(),
        vec![
            overdue_patient_task.task.id.as_str(),
            snoozed_task.task.id.as_str(),
        ]
    );
    assert!(after_snooze_expiry[1].actionable);
    assert!(after_snooze_expiry[1].overdue);
    assert_eq!(after_snooze_expiry[1].status, TaskState::Snoozed);

    let report_after_expiry =
        catalog::run_report(&db, &READER, "overdue_tasks", &ReportRequest::default())
            .expect("overdue report after expiry");
    assert!(
        report_after_expiry
            .rows
            .iter()
            .any(|row| row.key == snoozed_task.task.id)
    );
}
