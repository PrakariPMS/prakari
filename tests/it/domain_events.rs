use std::collections::BTreeSet;

use crate::common::*;
use prakari::db::Db;

fn index_table(db: &Db, index_name: &str) -> Option<String> {
    db.conn()
        .query_row(
            "SELECT tbl_name FROM sqlite_master WHERE type = 'index' AND name = ?1",
            [index_name],
            |row| row.get(0),
        )
        .ok()
}

fn index_columns(db: &Db, index_name: &str) -> Vec<String> {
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

fn insert_seed_command(db: &Db, id: &str) {
    db.conn()
        .execute(
            "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
             VALUES (?1, ?2, 'seed_domain_event', ?3, 'hash', '{}', '2026-11-03T18:00:00.000Z')",
            rusqlite::params![id, PRAKARI_ACTOR, format!("key-{id}")],
        )
        .expect("insert seed command");
}

#[test]
fn domain_event_indexes_cover_queries_and_every_foreign_key() {
    let books = books();
    let expected: &[(&str, &[&str])] = &[
        ("domain_event_type_cursor", &["event_type", "cursor"]),
        ("domain_event_office_cursor", &["office_id", "cursor"]),
        ("domain_event_patient_cursor", &["patient_id", "cursor"]),
        ("domain_event_command", &["command_id"]),
    ];
    for (name, cols) in expected {
        assert_eq!(
            index_table(&books.db, name).as_deref(),
            Some("domain_event"),
            "index {name} must belong to domain_event"
        );
        let actual = index_columns(&books.db, name);
        let want: Vec<String> = cols.iter().map(|c| (*c).to_string()).collect();
        assert_eq!(actual, want, "index {name} columns mismatch");
    }

    let leading_indexed: BTreeSet<String> = expected
        .iter()
        .filter_map(|(_, cols)| cols.first().map(|c| (*c).to_string()))
        .collect();
    for fk_col in fk_columns(&books.db, "domain_event") {
        assert!(
            leading_indexed.contains(&fk_col),
            "domain_event FK column {fk_col} must have a leading index"
        );
    }
}

#[test]
fn domain_event_schema_enforces_checks_uniqueness_and_immutability() {
    let books = books();
    insert_seed_command(&books.db, "01DEVCMD000000000000000001");

    let insert_sql = "INSERT INTO domain_event \
        (event_id, event_type, entity_kind, entity_id, office_id, patient_id, command_id, occurred_at, payload_json) \
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)";

    books
        .db
        .conn()
        .execute(
            insert_sql,
            rusqlite::params![
                "01DEV000000000000000000001",
                "appointment.booked",
                "appointment",
                "01APPT00000000000000000001",
                PRAKARI_OFFICE,
                books.patient_id,
                "01DEVCMD000000000000000001",
                "2026-11-03T18:00:00.000Z",
                "{\"operatory_id\":\"OP1\"}"
            ],
        )
        .expect("valid domain_event insert");

    assert!(
        books
            .db
            .conn()
            .execute(
                insert_sql,
                rusqlite::params![
                    "01DEV000000000000000000001",
                    "appointment.booked",
                    "appointment",
                    "01APPT00000000000000000002",
                    PRAKARI_OFFICE,
                    books.patient_id,
                    "01DEVCMD000000000000000001",
                    "2026-11-03T18:00:01.000Z",
                    "{}"
                ],
            )
            .is_err(),
        "duplicate event_id must be rejected"
    );

    assert!(
        books
            .db
            .conn()
            .execute(
                insert_sql,
                rusqlite::params![
                    "",
                    "appointment.booked",
                    "appointment",
                    "01APPT00000000000000000002",
                    PRAKARI_OFFICE,
                    books.patient_id,
                    "01DEVCMD000000000000000001",
                    "2026-11-03T18:00:01.000Z",
                    "{}"
                ],
            )
            .is_err(),
        "blank event_id must be rejected"
    );

    assert!(
        books
            .db
            .conn()
            .execute(
                insert_sql,
                rusqlite::params![
                    "01DEV000000000000000000002",
                    "appointment.unknown_kind",
                    "appointment",
                    "01APPT00000000000000000002",
                    PRAKARI_OFFICE,
                    books.patient_id,
                    "01DEVCMD000000000000000001",
                    "2026-11-03T18:00:01.000Z",
                    "{}"
                ],
            )
            .is_err(),
        "unknown event_type must be rejected"
    );

    assert!(
        books
            .db
            .conn()
            .execute(
                insert_sql,
                rusqlite::params![
                    "01DEV000000000000000000003",
                    "appointment.booked",
                    "",
                    "01APPT00000000000000000002",
                    PRAKARI_OFFICE,
                    books.patient_id,
                    "01DEVCMD000000000000000001",
                    "2026-11-03T18:00:01.000Z",
                    "{}"
                ],
            )
            .is_err(),
        "blank entity_kind must be rejected"
    );

    assert!(
        books
            .db
            .conn()
            .execute(
                insert_sql,
                rusqlite::params![
                    "01DEV000000000000000000004",
                    "appointment.booked",
                    "appointment",
                    "",
                    PRAKARI_OFFICE,
                    books.patient_id,
                    "01DEVCMD000000000000000001",
                    "2026-11-03T18:00:01.000Z",
                    "{}"
                ],
            )
            .is_err(),
        "blank entity_id must be rejected"
    );

    assert!(
        books
            .db
            .conn()
            .execute(
                insert_sql,
                rusqlite::params![
                    "01DEV000000000000000000005",
                    "appointment.booked",
                    "appointment",
                    "01APPT00000000000000000002",
                    PRAKARI_OFFICE,
                    books.patient_id,
                    "01DEVCMD000000000000000001",
                    "",
                    "{}"
                ],
            )
            .is_err(),
        "blank occurred_at must be rejected"
    );

    assert!(
        books
            .db
            .conn()
            .execute(
                insert_sql,
                rusqlite::params![
                    "01DEV000000000000000000006",
                    "appointment.booked",
                    "appointment",
                    "01APPT00000000000000000002",
                    PRAKARI_OFFICE,
                    books.patient_id,
                    "01DEVCMD000000000000000001",
                    "2026-11-03T18:00:01.000Z",
                    "not json"
                ],
            )
            .is_err(),
        "invalid JSON payload must be rejected"
    );

    assert!(
        books
            .db
            .conn()
            .execute(
                insert_sql,
                rusqlite::params![
                    "01DEV000000000000000000007",
                    "appointment.booked",
                    "appointment",
                    "01APPT00000000000000000002",
                    PRAKARI_OFFICE,
                    books.patient_id,
                    "01DEVCMD000000000000000001",
                    "2026-11-03T18:00:01.000Z",
                    "[1,2,3]"
                ],
            )
            .is_err(),
        "non-object JSON payload must be rejected"
    );

    let update_err = books
        .db
        .conn()
        .execute(
            "UPDATE domain_event SET payload_json = '{}' WHERE event_id = '01DEV000000000000000000001'",
            [],
        )
        .expect_err("domain_event UPDATE must abort");
    assert!(
        update_err.to_string().contains("domain event is immutable"),
        "unexpected update error: {update_err}"
    );

    let delete_err = books
        .db
        .conn()
        .execute(
            "DELETE FROM domain_event WHERE event_id = '01DEV000000000000000000001'",
            [],
        )
        .expect_err("domain_event DELETE must abort");
    assert!(
        delete_err.to_string().contains("domain event is immutable"),
        "unexpected delete error: {delete_err}"
    );
}

#[test]
fn a_multi_command_transaction_whose_second_command_fails_rolls_back_with_zero_domain_events() {
    use prakari::tasks::{
        NewStaffTask, TaskEntityKind, TaskPriority, complete_staff_task, create_staff_task,
    };

    let books = books();
    let committed_before = books.db.committed_commands();
    let count_before = count(&books.db, "SELECT COUNT(*) FROM domain_event");

    let outcome: Result<(), prakari::commands::CommandError> = books.db.in_transaction(|db| {
        create_staff_task(
            db,
            &request("tx-task-1", "h1"),
            &NewStaffTask {
                office_id: PRAKARI_OFFICE,
                patient_id: Some(&books.patient_id),
                entity_kind: TaskEntityKind::Patient,
                entity_id: Some(&books.patient_id),
                title: "Call patient about billing",
                notes: Some("Private note"),
                priority: TaskPriority::Important,
                assigned_user_id: None,
                assigned_role_id: None,
                due_on: None,
            },
        )?;
        complete_staff_task(
            db,
            &request("tx-task-2", "h2"),
            "01MISSINGTASK0000000000000",
            None,
        )?;
        Ok(())
    });

    assert!(outcome.is_err());
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM domain_event"),
        count_before
    );
    assert_eq!(books.db.committed_commands(), committed_before);
    assert_eq!(books.db.latest_domain_event_cursor().unwrap(), 0);
}

#[test]
fn an_idempotent_replay_writes_zero_duplicate_domain_events() {
    use prakari::messaging::{NewInboxMessage, store_inbox};
    use prakari::tasks::{NewStaffTask, TaskEntityKind, TaskPriority, create_staff_task};

    let books = books();
    let task_input = NewStaffTask {
        office_id: PRAKARI_OFFICE,
        patient_id: Some(&books.patient_id),
        entity_kind: TaskEntityKind::Patient,
        entity_id: Some(&books.patient_id),
        title: "Follow up on crown",
        notes: Some("Secret note text"),
        priority: TaskPriority::Urgent,
        assigned_user_id: None,
        assigned_role_id: None,
        due_on: None,
    };

    let committed_0 = books.db.committed_commands();
    let first = create_staff_task(&books.db, &request("idem-task", "same-hash"), &task_input)
        .expect("first create_staff_task");
    let committed_1 = books.db.committed_commands();
    assert_eq!(committed_1, committed_0 + 1);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM domain_event"), 1);

    let replayed = create_staff_task(&books.db, &request("idem-task", "same-hash"), &task_input)
        .expect("replayed create_staff_task");
    assert_eq!(first.task.id, replayed.task.id);
    assert_eq!(books.db.committed_commands(), committed_1);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM domain_event"), 1);

    let inbox_msg = NewInboxMessage {
        source: "clearinghouse",
        external_id: "EFT-IDEM-1",
        kind: "835",
        body: "ISA*00*SECRET-REMITTANCE-BODY",
    };
    let stored_1 = store_inbox(&books.db, &inbox_msg).expect("first store_inbox");
    assert!(stored_1.newly_stored);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM domain_event"), 2);
    let committed_2 = books.db.committed_commands();
    assert_eq!(committed_2, committed_1 + 1);

    let stored_2 = store_inbox(&books.db, &inbox_msg).expect("replayed store_inbox");
    assert!(!stored_2.newly_stored);
    assert_eq!(stored_1.id, stored_2.id);
    assert_eq!(books.db.committed_commands(), committed_2);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM domain_event"), 2);
}

#[test]
fn cursor_reads_enforce_commit_order_filtering_rbac_and_office_scoping() {
    use prakari::commands::{CommandError, Reader};
    use prakari::domain_events::{DomainEventType, READ_DOMAIN_EVENTS, read_domain_events};
    use prakari::messaging::{NewInboxMessage, store_inbox};
    use prakari::permissions::Permission;
    use prakari::tasks::{NewStaffTask, TaskEntityKind, TaskPriority, create_staff_task};
    use prakari::web_staging::{NewWebSubmission, WebSubmissionKind, stage_web_submission};

    let books = books();
    insert_prakari_chicago_office(&books.db);

    let t1 = create_staff_task(
        &books.db,
        &request("ev-1", "h1"),
        &NewStaffTask {
            office_id: PRAKARI_OFFICE,
            patient_id: None,
            entity_kind: TaskEntityKind::None,
            entity_id: None,
            title: "Denver general supply check",
            notes: Some("Order gloves"),
            priority: TaskPriority::Fyi,
            assigned_user_id: None,
            assigned_role_id: None,
            due_on: None,
        },
    )
    .expect("denver general task");

    let t2 = create_staff_task(
        &books.db,
        &request("ev-2", "h2"),
        &NewStaffTask {
            office_id: PRAKARI_OFFICE,
            patient_id: Some(&books.patient_id),
            entity_kind: TaskEntityKind::Patient,
            entity_id: Some(&books.patient_id),
            title: "Call Jane SecretName about tooth 14",
            notes: Some("Confidential clinical note"),
            priority: TaskPriority::Urgent,
            assigned_user_id: None,
            assigned_role_id: None,
            due_on: None,
        },
    )
    .expect("denver patient task");

    let ws_denver = stage_web_submission(
        &books.db,
        &NewWebSubmission {
            office_id: PRAKARI_OFFICE,
            source: "portal",
            external_id: "sub-denver-1",
            kind: WebSubmissionKind::IntakeForm,
            raw_json: "{\"first_name\":\"SensitivePatient\",\"ssn\":\"999-00-1111\"}",
        },
    )
    .expect("denver web submission");

    let t_chicago = create_staff_task(
        &books.db,
        &request("ev-3", "h3"),
        &NewStaffTask {
            office_id: PRAKARI_CHICAGO_OFFICE,
            patient_id: None,
            entity_kind: TaskEntityKind::None,
            entity_id: None,
            title: "Chicago office task",
            notes: None,
            priority: TaskPriority::Important,
            assigned_user_id: None,
            assigned_role_id: None,
            due_on: None,
        },
    )
    .expect("chicago general task");

    let inbox = store_inbox(
        &books.db,
        &NewInboxMessage {
            source: "clearinghouse",
            external_id: "EFT-SCOPE-1",
            kind: "835",
            body: "RAW-REMITTANCE-SECRET",
        },
    )
    .expect("store inbox");

    let nobody = "01DEUSER000000000000000001";
    insert_user(&books.db, nobody, "Nobody");
    let denied = read_domain_events(&books.db, &Reader { user_id: nobody }, None, &[], None, 50);
    assert!(matches!(
        denied,
        Err(CommandError::Forbidden {
            permission: Permission::ScheduleView
        })
    ));
    assert_eq!(
        count(
            &books.db,
            &format!(
                "SELECT COUNT(*) FROM audit_event \
                 WHERE user_id = '{nobody}' AND action = '{READ_DOMAIN_EVENTS}' AND outcome = 'denied'"
            )
        ),
        1
    );

    let denver_sched = "01DEUSER000000000000000002";
    insert_user(&books.db, denver_sched, "Denver Schedule Only");
    create_role(
        &books.db,
        "role-sched-only",
        "Schedule Only",
        &[Permission::ScheduleView],
    );
    assign_role(
        &books.db,
        denver_sched,
        "role-sched-only",
        Some(PRAKARI_OFFICE),
    );

    let chicago_denied = read_domain_events(
        &books.db,
        &Reader {
            user_id: denver_sched,
        },
        None,
        &[],
        Some(PRAKARI_CHICAGO_OFFICE),
        50,
    );
    assert!(matches!(
        chicago_denied,
        Err(CommandError::Forbidden {
            permission: Permission::ScheduleView
        })
    ));

    let page_sched = read_domain_events(
        &books.db,
        &Reader {
            user_id: denver_sched,
        },
        None,
        &[],
        None,
        50,
    )
    .expect("denver schedule-only read");
    let sched_ids: Vec<&str> = page_sched
        .events
        .iter()
        .map(|row| row.entity_id.as_str())
        .collect();
    assert_eq!(sched_ids, vec![t1.task.id.as_str()]);

    let denver_fd = "01DEUSER000000000000000003";
    insert_user(&books.db, denver_fd, "Denver Front Desk");
    create_role(
        &books.db,
        "role-denver-fd",
        "Denver FD",
        &[Permission::ScheduleView, Permission::PatientView],
    );
    assign_role(&books.db, denver_fd, "role-denver-fd", Some(PRAKARI_OFFICE));

    let page_fd_1 = read_domain_events(
        &books.db,
        &Reader { user_id: denver_fd },
        None,
        &[],
        None,
        2,
    )
    .expect("denver fd page 1");
    assert_eq!(page_fd_1.events.len(), 2);
    assert!(page_fd_1.has_more);
    assert_eq!(page_fd_1.events[0].entity_id, t1.task.id);
    assert_eq!(page_fd_1.events[1].entity_id, t2.task.id);
    assert!(page_fd_1.events[0].cursor < page_fd_1.events[1].cursor);
    assert_eq!(page_fd_1.events[0].event_id.len(), 26);
    assert_eq!(page_fd_1.events[1].event_id.len(), 26);

    let page_fd_2 = read_domain_events(
        &books.db,
        &Reader { user_id: denver_fd },
        page_fd_1.next_cursor,
        &[],
        None,
        2,
    )
    .expect("denver fd page 2");
    assert_eq!(page_fd_2.events.len(), 1);
    assert!(!page_fd_2.has_more);
    assert_eq!(page_fd_2.events[0].entity_id, ws_denver.id);
    assert_eq!(
        page_fd_2.events[0].event_type,
        DomainEventType::WebSubmissionStaged
    );

    let owner = "01DEUSER000000000000000004";
    insert_user(&books.db, owner, "Owner");
    assign_template(&books.db, owner, "own", None);
    let all_page = read_domain_events(&books.db, &Reader { user_id: owner }, None, &[], None, 50)
        .expect("owner reads all events");
    let all_ids: Vec<&str> = all_page
        .events
        .iter()
        .map(|row| row.entity_id.as_str())
        .collect();
    assert_eq!(
        all_ids,
        vec![
            t1.task.id.as_str(),
            t2.task.id.as_str(),
            ws_denver.id.as_str(),
            t_chicago.task.id.as_str(),
            inbox.id.as_str(),
        ]
    );
    for window in all_page.events.windows(2) {
        assert!(window[0].cursor < window[1].cursor);
    }
    for row in &all_page.events {
        assert!(!row.payload_json.contains("SecretName"));
        assert!(!row.payload_json.contains("Confidential"));
        assert!(!row.payload_json.contains("SensitivePatient"));
        assert!(!row.payload_json.contains("999-00-1111"));
        assert!(!row.payload_json.contains("RAW-REMITTANCE-SECRET"));
        assert!(!row.payload_json.contains("Order gloves"));
    }

    let filtered = read_domain_events(
        &books.db,
        &Reader { user_id: owner },
        None,
        &[
            DomainEventType::WebSubmissionStaged,
            DomainEventType::InboxMessageReceived,
        ],
        None,
        50,
    )
    .expect("filtered event types");
    let filtered_types: Vec<DomainEventType> =
        filtered.events.iter().map(|row| row.event_type).collect();
    assert_eq!(
        filtered_types,
        vec![
            DomainEventType::WebSubmissionStaged,
            DomainEventType::InboxMessageReceived,
        ]
    );

    assert_eq!(
        count(
            &books.db,
            &format!(
                "SELECT COUNT(*) FROM audit_event \
                 WHERE user_id = '{owner}' AND action = '{READ_DOMAIN_EVENTS}' \
                   AND outcome = 'success' AND patient_id = '{}'",
                books.patient_id
            )
        ),
        1
    );
}

#[test]
fn all_sixteen_canonical_domain_events_are_emitted_through_core_commands() {
    use chrono::{Datelike, NaiveDate};
    use prakari::claims::{
        EobLine, NewClaim, adjudicate_claim, create_claim, deny_claim, submit_claim_paper,
    };
    use prakari::clinical::{CompletedProcedure, complete_procedure};
    use prakari::commands::Reader;
    use prakari::dates::SqlDate;
    use prakari::domain_events::{DomainEventType, read_domain_events};
    use prakari::lab_cases::{ImpressionMethod, NewLabCase, send_lab_case};
    use prakari::local_time::LocalRange;
    use prakari::messaging::{NewInboxMessage, store_inbox};
    use prakari::patient_merge::merge_patients;
    use prakari::patients::{NewPatient, NewPerson, create_patient, create_person};
    use prakari::permissions::Permission;
    use prakari::plans::{
        ExpectedFigures, PlanTarget, PlanVersion, PlannedItem, accept_plan_item, save_plan_version,
    };
    use prakari::schedule::{
        CancelReason, NewAppointment, ResourceSegment, book_appointment, cancel_appointment_for,
        confirm_appointment, mark_arrived, mark_no_show,
    };
    use prakari::tasks::{
        NewStaffTask, TaskEntityKind, TaskPriority, complete_staff_task, create_staff_task,
    };
    use prakari::web_staging::{NewWebSubmission, WebSubmissionKind, stage_web_submission};

    fn range<'a>(s: &'a str, e: &'a str) -> LocalRange<'a> {
        LocalRange {
            starts_local: Some(s),
            ends_local: Some(e),
            start_utc_offset: None,
            end_utc_offset: None,
        }
    }

    let books = books();
    let actor = "01DEALLACTOR00000000000001";
    insert_user(&books.db, actor, "All Permissions Actor");
    create_role(&books.db, "role-all-perms", "All Perms", &Permission::ALL);
    assign_role(&books.db, actor, "role-all-perms", None);
    let req = |key: &'static str| request_by(actor, key, key);

    let today = building_today(&books.db);
    let today_str = today.to_string();
    let operatory = "01DEOP00000000000000000001";
    books
        .db
        .conn()
        .execute(
            "INSERT INTO operatory (id, office_id, name) VALUES (?1, ?2, 'Chair 1')",
            rusqlite::params![operatory, PRAKARI_OFFICE],
        )
        .expect("insert operatory");
    books
        .db
        .conn()
        .execute(
            "INSERT INTO provider_office (provider_id, office_id, effective_from) \
             VALUES (?1, ?2, '2020-01-01')",
            rusqlite::params![PRAKARI_PROVIDER, PRAKARI_OFFICE],
        )
        .expect("insert provider_office");
    books
        .db
        .conn()
        .execute(
            "INSERT INTO availability_rule \
             (office_id, provider_id, weekday, start_time, end_time, effective_from) \
             VALUES (?1, ?2, ?3, '08:00', '18:00', '2020-01-01')",
            rusqlite::params![
                PRAKARI_OFFICE,
                PRAKARI_PROVIDER,
                today.weekday().num_days_from_sunday() as i64
            ],
        )
        .expect("insert provider availability");
    books
        .db
        .conn()
        .execute(
            "INSERT INTO availability_rule \
             (office_id, operatory_id, weekday, start_time, end_time, effective_from) \
             VALUES (?1, ?2, ?3, '08:00', '18:00', '2020-01-01')",
            rusqlite::params![
                PRAKARI_OFFICE,
                operatory,
                today.weekday().num_days_from_sunday() as i64
            ],
        )
        .expect("insert operatory availability");

    let start_1 = format!("{today_str}T09:00:00");
    let end_1 = format!("{today_str}T09:30:00");
    let appt_1 = book_appointment(
        &books.db,
        &req("b1"),
        &NewAppointment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            visit: range(&start_1, &end_1),
            operatory: Some(ResourceSegment {
                resource_id: operatory,
                range: range(&start_1, &end_1),
            }),
            dentist: Some(ResourceSegment {
                resource_id: PRAKARI_PROVIDER,
                range: range(&start_1, &end_1),
            }),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .expect("book appt 1");
    confirm_appointment(&books.db, &req("conf1"), &appt_1.appointment_id).expect("confirm");
    mark_arrived(&books.db, &req("arr1"), &appt_1.appointment_id).expect("arrive");

    let start_2 = format!("{today_str}T10:00:00");
    let end_2 = format!("{today_str}T10:30:00");
    let appt_2 = book_appointment(
        &books.db,
        &req("b2"),
        &NewAppointment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            visit: range(&start_2, &end_2),
            operatory: Some(ResourceSegment {
                resource_id: operatory,
                range: range(&start_2, &end_2),
            }),
            dentist: Some(ResourceSegment {
                resource_id: PRAKARI_PROVIDER,
                range: range(&start_2, &end_2),
            }),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .expect("book appt 2");
    cancel_appointment_for(
        &books.db,
        &req("can2"),
        &appt_2.appointment_id,
        CancelReason::ScheduleConflict,
    )
    .expect("cancel");

    let start_3 = format!("{today_str}T11:00:00");
    let end_3 = format!("{today_str}T11:30:00");
    let appt_3 = book_appointment(
        &books.db,
        &req("b3"),
        &NewAppointment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            visit: range(&start_3, &end_3),
            operatory: Some(ResourceSegment {
                resource_id: operatory,
                range: range(&start_3, &end_3),
            }),
            dentist: Some(ResourceSegment {
                resource_id: PRAKARI_PROVIDER,
                range: range(&start_3, &end_3),
            }),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .expect("book appt 3");
    mark_no_show(&books.db, &req("ns3"), &appt_3.appointment_id).expect("no show");

    let saved_plan = save_plan_version(
        &books.db,
        &req("plan1"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &books.chart_id,
            },
            label: "Primary",
            items: &[PlannedItem {
                procedure_code_id: CODE,
                phase: 1,
                target: None,
                material: None,
                alloy: None,
            }],
        },
    )
    .expect("save plan");
    let plan_item_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM treatment_plan_item WHERE version_id = ?1",
            [&saved_plan.version_id],
            |row| row.get(0),
        )
        .expect("plan item id");
    accept_plan_item(
        &books.db,
        &req("accept1"),
        &plan_item_id,
        &ExpectedFigures::default(),
    )
    .expect("accept plan item");

    let lab_id = "01DELAB0000000000000000001";
    books
        .db
        .conn()
        .execute(
            "INSERT INTO lab (id, practice_id, name, turnaround_business_days) \
             VALUES (?1, ?2, 'Test Lab', 5)",
            rusqlite::params![lab_id, PRAKARI_PRACTICE],
        )
        .expect("insert lab");
    books
        .db
        .conn()
        .execute(
            "UPDATE provider SET provider_role = 'dentist' WHERE id = ?1",
            [PRAKARI_PROVIDER],
        )
        .expect("set dentist role");
    send_lab_case(
        &books.db,
        &req("lab1"),
        &books.chart_id,
        &NewLabCase {
            plan_item_ids: std::slice::from_ref(&plan_item_id),
            lab_id,
            provider_id: PRAKARI_PROVIDER,
            appointment_id: None,
            material: "Zirconia",
            shade: Some("A2"),
            impression_on: today,
            impression_method: ImpressionMethod::Scan,
            due_on: today,
        },
    )
    .expect("send overdue lab case");

    set_practice_fee(&books.db, 10_000);
    let proc_1 = complete_procedure(
        &books.db,
        &req("proc1"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: CODE,
            service_date: today,
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: whole_mouth(),
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: Some(&appt_1.appointment_id),
        },
    )
    .expect("complete procedure 1");
    let proc_2 = complete_procedure(
        &books.db,
        &req("proc2"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: CODE,
            service_date: today,
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: whole_mouth(),
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .expect("complete procedure 2");

    let carrier_id = "01DECARR000000000000000001";
    let plan_ins_id = "01DEINSPL00000000000000001";
    let coverage_id = "01DECOV0000000000000000001";
    books
        .db
        .conn()
        .execute_batch(&format!(
            "INSERT INTO carrier (id, practice_id, name)
               VALUES ('{carrier_id}', '{PRAKARI_PRACTICE}', 'Test Carrier');
             INSERT INTO insurance_plan
               (id, practice_id, carrier_id, name, deductible_kind, coinsurance_kind, annual_max_kind)
               VALUES ('{plan_ins_id}', '{PRAKARI_PRACTICE}', '{carrier_id}', 'Gold Plan', 'unknown', 'unknown', 'unknown');
             INSERT INTO coverage
               (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, member_id, ordinal, effective_from)
               VALUES ('{coverage_id}', '{}', '{plan_ins_id}', '{}', 'self', 'MEM1', 'primary', '2020-01-01');
             UPDATE practice SET billing_npi = '1234567890', tax_id = '12-3456789' WHERE id = '{PRAKARI_PRACTICE}';
             UPDATE provider SET npi = '1987654321' WHERE id = '{PRAKARI_PROVIDER}';
             UPDATE person SET birth_date = '1985-04-12', street = '1 Main St', city = 'Denver', region = 'CO', postal_code = '80202' WHERE id = '{}';",
            books.chart_id, books.person_id, books.person_id
        ))
        .expect("seed coverage and claim identifiers");

    let claim_1 = create_claim(
        &books.db,
        &req("clm1"),
        &NewClaim {
            chart_id: &books.chart_id,
            coverage_id,
            procedure_ids: &[proc_1.procedure_id.as_str()],
        },
    )
    .expect("create claim 1");
    submit_claim_paper(&books.db, &req("sub1"), &claim_1).expect("submit claim 1");
    deny_claim(
        &books.db,
        &req("den1"),
        &claim_1,
        "CO-50",
        "Sensitive denial narrative text",
        NaiveDate::from_ymd_opt(2026, 12, 31).unwrap(),
    )
    .expect("deny claim 1");

    let claim_2 = create_claim(
        &books.db,
        &req("clm2"),
        &NewClaim {
            chart_id: &books.chart_id,
            coverage_id,
            procedure_ids: &[proc_2.procedure_id.as_str()],
        },
    )
    .expect("create claim 2");
    submit_claim_paper(&books.db, &req("sub2"), &claim_2).expect("submit claim 2");
    prakari::charges::post_charge(&books.db, &req("chg2"), &proc_2.procedure_id)
        .expect("post charge 2");
    adjudicate_claim(
        &books.db,
        &req("adj2"),
        &claim_2,
        &[EobLine {
            procedure_id: &proc_2.procedure_id,
            allowed_cents: 10_000,
            write_off_cents: 0,
            insurer_cents: 8_000,
            patient_cents: 2_000,
            open_cents: 0,
            reason_codes: &[],
        }],
    )
    .expect("adjudicate claim 2");

    stage_web_submission(
        &books.db,
        &NewWebSubmission {
            office_id: PRAKARI_OFFICE,
            source: "website",
            external_id: "sub-all-1",
            kind: WebSubmissionKind::OnlineBooking,
            raw_json: "{\"secret\":\"do-not-leak\"}",
        },
    )
    .expect("stage web submission");

    let task = create_staff_task(
        &books.db,
        &req("tsk1"),
        &NewStaffTask {
            office_id: PRAKARI_OFFICE,
            patient_id: Some(&books.patient_id),
            entity_kind: TaskEntityKind::Patient,
            entity_id: Some(&books.patient_id),
            title: "Secret task title",
            notes: Some("Secret task notes"),
            priority: TaskPriority::Important,
            assigned_user_id: None,
            assigned_role_id: None,
            due_on: Some(SqlDate(today)),
        },
    )
    .expect("create task");
    complete_staff_task(
        &books.db,
        &req("tsk2"),
        &task.task.id,
        Some("Secret completion note"),
    )
    .expect("complete task");

    let dup_person = create_person(
        &books.db,
        &req("pdup"),
        &NewPerson {
            first_name: "Dup",
            last_name: "Patient",
            birth_date: None,
            mobile_phone: None,
            email: None,
        },
    )
    .expect("create dup person");
    let dup_patient = create_patient(
        &books.db,
        &req("patdup"),
        &NewPatient {
            practice_id: PRAKARI_PRACTICE,
            person_id: &dup_person,
            home_office_id: PRAKARI_OFFICE,
        },
    )
    .expect("create dup patient");
    merge_patients(
        &books.db,
        &req("merge1"),
        &dup_patient,
        &books.patient_id,
        "Duplicate record secret reason",
    )
    .expect("merge patients");

    store_inbox(
        &books.db,
        &NewInboxMessage {
            source: "clearinghouse",
            external_id: "EFT-ALL-1",
            kind: "835",
            body: "Secret remittance body",
        },
    )
    .expect("store inbox");

    let page = read_domain_events(&books.db, &Reader { user_id: actor }, None, &[], None, 500)
        .expect("read all 16 events");
    let seen: BTreeSet<DomainEventType> = page.events.iter().map(|row| row.event_type).collect();
    let expected: BTreeSet<DomainEventType> = DomainEventType::ALL.into_iter().collect();
    assert_eq!(seen, expected, "every canonical v1 event must be emitted");

    for row in &page.events {
        assert!(!row.payload_json.contains("Sensitive denial narrative"));
        assert!(!row.payload_json.contains("do-not-leak"));
        assert!(!row.payload_json.contains("Secret task"));
        assert!(!row.payload_json.contains("Secret completion"));
        assert!(!row.payload_json.contains("Duplicate record secret"));
        assert!(!row.payload_json.contains("Secret remittance"));
    }
}

#[test]
fn every_mcp_delivery_state_and_event_follows_the_transition_table() {
    use prakari::mcp_delivery_lifecycle::{
        McpDeliveryAction, McpDeliveryEvent, McpDeliveryRefusal, McpDeliveryState, allowed_actions,
        transition,
    };

    let expected: &[(
        McpDeliveryState,
        McpDeliveryEvent,
        Result<McpDeliveryState, McpDeliveryRefusal>,
    )] = &[
        (
            McpDeliveryState::Pending,
            McpDeliveryEvent::Succeed,
            Ok(McpDeliveryState::Delivered),
        ),
        (
            McpDeliveryState::Pending,
            McpDeliveryEvent::RetryLater,
            Ok(McpDeliveryState::Failed),
        ),
        (
            McpDeliveryState::Pending,
            McpDeliveryEvent::Exhaust,
            Ok(McpDeliveryState::DeadLetter),
        ),
        (
            McpDeliveryState::Failed,
            McpDeliveryEvent::Succeed,
            Ok(McpDeliveryState::Delivered),
        ),
        (
            McpDeliveryState::Failed,
            McpDeliveryEvent::RetryLater,
            Ok(McpDeliveryState::Failed),
        ),
        (
            McpDeliveryState::Failed,
            McpDeliveryEvent::Exhaust,
            Ok(McpDeliveryState::DeadLetter),
        ),
        (
            McpDeliveryState::Delivered,
            McpDeliveryEvent::Succeed,
            Err(McpDeliveryRefusal::AlreadyDelivered),
        ),
        (
            McpDeliveryState::Delivered,
            McpDeliveryEvent::RetryLater,
            Err(McpDeliveryRefusal::AlreadyDelivered),
        ),
        (
            McpDeliveryState::Delivered,
            McpDeliveryEvent::Exhaust,
            Err(McpDeliveryRefusal::AlreadyDelivered),
        ),
        (
            McpDeliveryState::DeadLetter,
            McpDeliveryEvent::Succeed,
            Err(McpDeliveryRefusal::AlreadyDeadLettered),
        ),
        (
            McpDeliveryState::DeadLetter,
            McpDeliveryEvent::RetryLater,
            Err(McpDeliveryRefusal::AlreadyDeadLettered),
        ),
        (
            McpDeliveryState::DeadLetter,
            McpDeliveryEvent::Exhaust,
            Err(McpDeliveryRefusal::AlreadyDeadLettered),
        ),
    ];

    assert_eq!(
        expected.len(),
        McpDeliveryState::ALL.len() * McpDeliveryEvent::ALL.len()
    );
    for (state, event, want) in expected {
        assert_eq!(transition(*state, *event), *want);
    }
    assert_eq!(
        allowed_actions(McpDeliveryState::Pending),
        vec![
            McpDeliveryAction::Succeed,
            McpDeliveryAction::RetryLater,
            McpDeliveryAction::Exhaust,
        ]
    );
    assert_eq!(
        allowed_actions(McpDeliveryState::Failed),
        vec![
            McpDeliveryAction::Succeed,
            McpDeliveryAction::RetryLater,
            McpDeliveryAction::Exhaust,
        ]
    );
    assert!(allowed_actions(McpDeliveryState::Delivered).is_empty());
    assert!(allowed_actions(McpDeliveryState::DeadLetter).is_empty());
    for state in McpDeliveryState::ALL {
        assert_eq!(McpDeliveryState::parse(state.as_str()), Some(state));
    }
}

#[test]
fn mcp_event_subscription_and_delivery_indexes_cover_every_foreign_key() {
    let books = books();
    let sub_expected: &[(&str, &[&str])] = &[
        ("mcp_event_subscription_client", &["api_client_id"]),
        ("mcp_event_subscription_office", &["office_id"]),
        ("mcp_event_subscription_command", &["command_id"]),
    ];
    for (name, cols) in sub_expected {
        assert_eq!(
            index_table(&books.db, name).as_deref(),
            Some("mcp_event_subscription")
        );
        let actual = index_columns(&books.db, name);
        let want: Vec<String> = cols.iter().map(|c| (*c).to_string()).collect();
        assert_eq!(actual, want);
    }
    let sub_leading: BTreeSet<String> = sub_expected
        .iter()
        .filter_map(|(_, cols)| cols.first().map(|c| (*c).to_string()))
        .collect();
    for fk_col in fk_columns(&books.db, "mcp_event_subscription") {
        assert!(
            sub_leading.contains(&fk_col),
            "mcp_event_subscription FK column {fk_col} must have a leading index"
        );
    }

    let del_expected: &[(&str, &[&str])] = &[
        (
            "mcp_event_delivery_subscription",
            &["subscription_id", "delivery_state"],
        ),
        ("mcp_event_delivery_cursor", &["event_cursor"]),
        (
            "mcp_event_delivery_due",
            &["delivery_state", "next_attempt_at"],
        ),
    ];
    for (name, cols) in del_expected {
        assert_eq!(
            index_table(&books.db, name).as_deref(),
            Some("mcp_event_delivery")
        );
        let actual = index_columns(&books.db, name);
        let want: Vec<String> = cols.iter().map(|c| (*c).to_string()).collect();
        assert_eq!(actual, want);
    }
    let del_leading: BTreeSet<String> = del_expected
        .iter()
        .filter_map(|(_, cols)| cols.first().map(|c| (*c).to_string()))
        .collect();
    for fk_col in fk_columns(&books.db, "mcp_event_delivery") {
        assert!(
            del_leading.contains(&fk_col),
            "mcp_event_delivery FK column {fk_col} must have a leading index"
        );
    }
}
