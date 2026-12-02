use crate::common::*;
use chrono::{Days, TimeDelta};
use prakari::commands::{CommandError, Reader};
use prakari::dates::{SqlDate, date_text, instant_text};
use prakari::demo::{self, DEMO_OFFICE_ID, DEMO_PRACTICE_ID, DEMO_USER_ID, EVERY_WEEKDAY};
use prakari::exceptions::{
    self, DailyExceptionsFilter, ExceptionAction, ExceptionError, ExceptionKind, ExceptionRefusal,
    ExceptionSeverity, ThresholdUpdate,
};
use prakari::integrations::{self, IntegrationKind};
use prakari::permissions::Permission;
use prakari::tasks::{self, NewStaffTask, TaskEntityKind, TaskPriority};

fn grant_role(
    db: &prakari::db::Db,
    user_id: &str,
    role_id: &str,
    office_id: Option<&str>,
    perms: &[Permission],
) {
    db.conn()
        .execute(
            "INSERT OR IGNORE INTO user (id, name) VALUES (?1, ?2)",
            [user_id, user_id],
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT OR IGNORE INTO role (id, name) VALUES (?1, ?2)",
            [role_id, role_id],
        )
        .unwrap();
    for permission in perms {
        db.conn()
            .execute(
                "INSERT OR IGNORE INTO role_permission (role_id, permission) VALUES (?1, ?2)",
                [role_id, permission.as_str()],
            )
            .unwrap();
    }
    let assignment_id = format!("ur-{user_id}-{role_id}-{}", office_id.unwrap_or("all"));
    db.conn()
        .execute(
            "INSERT INTO user_role (id, user_id, role_id, office_id, effective_from) \
             VALUES (?1, ?2, ?3, ?4, '2020-01-01')",
            rusqlite::params![assignment_id, user_id, role_id, office_id],
        )
        .unwrap();
}

#[test]
fn exception_threshold_schema_indexes_and_checks_hold() {
    let db = prakari_db();
    let mut index_cols: Vec<String> = Vec::new();
    let mut statement = db
        .conn()
        .prepare("SELECT name FROM pragma_index_list('exception_threshold')")
        .unwrap();
    let names: Vec<String> = statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    for name in names {
        let mut info = db
            .conn()
            .prepare(&format!("SELECT name FROM pragma_index_info('{name}')"))
            .unwrap();
        let cols: Vec<String> = info
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        index_cols.extend(cols);
    }
    assert!(index_cols.contains(&"updated_by_user_id".to_string()));
    assert!(index_cols.contains(&"command_id".to_string()));

    let bad_kind = db.conn().execute(
        "INSERT INTO exception_threshold (kind, fyi_threshold, important_threshold, urgent_threshold, updated_at, updated_by_user_id, command_id) \
         VALUES ('bogus', 1, 2, 3, '2026-11-03T00:00:00Z', '00000000000000000000000000', 'c1')",
        [],
    );
    assert!(bad_kind.is_err());
}

#[test]
fn threshold_updates_validate_order_enforce_setup_office_and_reclassify_immediately() {
    let db = prakari_db();
    let today = demo::seed_demo_today(&db, &EVERY_WEEKDAY).unwrap();
    let owner_id = prakari::users::owner_user_id(&db).unwrap().unwrap();
    let office_only_user = "01EX0000000000000000000001";
    grant_role(
        &db,
        office_only_user,
        "office-setup-only",
        Some(DEMO_OFFICE_ID),
        &[Permission::SetupOffice],
    );

    let office_scoped = exceptions::set_exception_thresholds(
        &db,
        &prakari::commands::CommandRequest {
            user_id: office_only_user,
            idempotency_key: "thresh-office-denied",
            request_hash: "h1",
        },
        &[ThresholdUpdate {
            kind: ExceptionKind::AgedOrDeniedClaims,
            fyi_threshold: 10,
            important_threshold: 20,
            urgent_threshold: 30,
        }],
    );
    assert!(matches!(
        office_scoped,
        Err(CommandError::Forbidden {
            permission: Permission::SetupOffice
        })
    ));

    let bad_aging_order = exceptions::set_exception_thresholds(
        &db,
        &prakari::commands::CommandRequest {
            user_id: &owner_id,
            idempotency_key: "thresh-bad-aging",
            request_hash: "h2",
        },
        &[ThresholdUpdate {
            kind: ExceptionKind::AgedOrDeniedClaims,
            fyi_threshold: 30,
            important_threshold: 20,
            urgent_threshold: 45,
        }],
    );
    assert!(matches!(
        bad_aging_order,
        Err(CommandError::Exception(ExceptionError::Refused(
            ExceptionRefusal::InvalidThresholdOrder(ExceptionKind::AgedOrDeniedClaims)
        )))
    ));

    let bad_lookahead_order = exceptions::set_exception_thresholds(
        &db,
        &prakari::commands::CommandRequest {
            user_id: &owner_id,
            idempotency_key: "thresh-bad-lookahead",
            request_hash: "h3",
        },
        &[ThresholdUpdate {
            kind: ExceptionKind::UnconfirmedVisits,
            fyi_threshold: 1,
            important_threshold: 2,
            urgent_threshold: 3,
        }],
    );
    assert!(matches!(
        bad_lookahead_order,
        Err(CommandError::Exception(ExceptionError::Refused(
            ExceptionRefusal::InvalidThresholdOrder(ExceptionKind::UnconfirmedVisits)
        )))
    ));

    let aged_day = today.checked_sub_days(Days::new(35)).unwrap();
    let submitted_ts = format!("{}T12:00:00Z", date_text(aged_day));
    let claim_id: String = db
        .conn()
        .query_row(
            "SELECT id FROM claim WHERE status = 'submitted' LIMIT 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    db.conn()
        .execute(
            "UPDATE claim SET submitted_at = ?1 WHERE id = ?2",
            rusqlite::params![submitted_ts, claim_id],
        )
        .unwrap();

    let reader = Reader { user_id: &owner_id };
    let before = exceptions::daily_exceptions(
        &db,
        &reader,
        &DailyExceptionsFilter {
            office_id: Some(DEMO_OFFICE_ID),
            kind: Some(ExceptionKind::AgedOrDeniedClaims),
            severity: None,
        },
    )
    .unwrap();
    let item_before = before
        .items
        .iter()
        .find(|item| item.target_id == claim_id)
        .expect("35-day submitted claim should appear");
    assert_eq!(item_before.severity, ExceptionSeverity::Important);
    assert_eq!(item_before.age_days, 35);

    let updated = exceptions::set_exception_thresholds(
        &db,
        &prakari::commands::CommandRequest {
            user_id: &owner_id,
            idempotency_key: "thresh-claim-urgent-30",
            request_hash: "h4",
        },
        &[ThresholdUpdate {
            kind: ExceptionKind::AgedOrDeniedClaims,
            fyi_threshold: 15,
            important_threshold: 25,
            urgent_threshold: 30,
        }],
    )
    .unwrap();
    let claim_thresh = updated
        .iter()
        .find(|t| t.kind == ExceptionKind::AgedOrDeniedClaims)
        .unwrap();
    assert_eq!(claim_thresh.urgent_threshold, 30);

    let after = exceptions::daily_exceptions(
        &db,
        &reader,
        &DailyExceptionsFilter {
            office_id: Some(DEMO_OFFICE_ID),
            kind: Some(ExceptionKind::AgedOrDeniedClaims),
            severity: None,
        },
    )
    .unwrap();
    let item_after = after
        .items
        .iter()
        .find(|item| item.target_id == claim_id)
        .unwrap();
    assert_eq!(item_after.severity, ExceptionSeverity::Urgent);
}

#[test]
fn daily_exceptions_aggregates_domains_enforces_rbac_and_avoids_duplicate_audit_flood() {
    let db = prakari_db();
    let today = demo::seed_demo_today(&db, &EVERY_WEEKDAY).unwrap();
    let owner_id = prakari::users::owner_user_id(&db).unwrap().unwrap();
    let full_reader_id = "01EX0000000000000000000010";
    grant_role(
        &db,
        full_reader_id,
        "full-exceptions",
        None,
        &[
            Permission::ScheduleView,
            Permission::ScheduleBook,
            Permission::PatientView,
            Permission::PatientEdit,
            Permission::ChartView,
            Permission::NoteView,
            Permission::NoteSign,
            Permission::ClaimView,
            Permission::MoneyViewLedger,
            Permission::SetupOffice,
        ],
    );
    let clinical_only_id = "01EX0000000000000000000011";
    grant_role(
        &db,
        clinical_only_id,
        "clinical-only-exceptions",
        Some(DEMO_OFFICE_ID),
        &[
            Permission::ScheduleView,
            Permission::PatientView,
            Permission::ChartView,
            Permission::NoteView,
        ],
    );
    let no_perm_id = "01EX0000000000000000000012";
    grant_role(&db, no_perm_id, "no-perm-exceptions", None, &[]);

    let past_due = today.checked_sub_days(Days::new(4)).unwrap();
    let task_detail = tasks::create_staff_task(
        &db,
        &prakari::commands::CommandRequest {
            user_id: DEMO_USER_ID,
            idempotency_key: "ex-overdue-task",
            request_hash: "ht1",
        },
        &NewStaffTask {
            office_id: DEMO_OFFICE_ID,
            patient_id: None,
            entity_kind: TaskEntityKind::None,
            entity_id: None,
            title: "Call lab for shade match",
            notes: None,
            priority: TaskPriority::Important,
            assigned_user_id: None,
            assigned_role_id: None,
            due_on: Some(SqlDate(past_due)),
        },
    )
    .unwrap();

    let integration_id = integrations::register_integration(
        &db,
        DEMO_PRACTICE_ID,
        "Clearinghouse Bridge",
        IntegrationKind::Clearinghouse,
        "Office manager",
        None,
    )
    .unwrap();
    let _ = owner_id;
    let failure_at = instant_text(db.now_utc() - TimeDelta::days(2));
    db.conn()
        .execute(
            "UPDATE integration SET status = 'failing', last_failure_at = ?1, last_error = 'timeout' WHERE id = ?2",
            rusqlite::params![failure_at, integration_id],
        )
        .unwrap();

    let aged_claim_day = today.checked_sub_days(Days::new(20)).unwrap();
    let aged_claim_ts = format!("{}T12:00:00Z", date_text(aged_claim_day));
    db.conn()
        .execute(
            "UPDATE claim SET submitted_at = ?1 WHERE id = (SELECT id FROM claim WHERE status = 'submitted' LIMIT 1)",
            [aged_claim_ts],
        )
        .unwrap();

    let (note_chart_id, note_event_id): (String, String) = db
        .conn()
        .query_row("SELECT chart_id, id FROM chart_event LIMIT 1", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();
    let old_note_ts = format!(
        "{}T10:00:00Z",
        date_text(today.checked_sub_days(Days::new(5)).unwrap())
    );
    db.conn()
        .execute(
            "INSERT INTO note (id, chart_id, body, revision_event_id, signed_event_id, signed_revision_event_id, last_event_id) \
             VALUES ('01EXNOTE000000000000000001', ?1, 'Draft exam note', ?2, NULL, NULL, ?2)",
            rusqlite::params![note_chart_id, note_event_id],
        )
        .unwrap();
    let _ = old_note_ts;

    let full_reader = Reader {
        user_id: full_reader_id,
    };
    let feed = exceptions::daily_exceptions(
        &db,
        &full_reader,
        &DailyExceptionsFilter {
            office_id: Some(DEMO_OFFICE_ID),
            kind: None,
            severity: None,
        },
    )
    .unwrap();
    assert_eq!(
        feed.urgent_count + feed.important_count + feed.fyi_count,
        feed.items.len()
    );
    assert!(
        feed.items
            .iter()
            .any(|item| item.kind == ExceptionKind::UnconfirmedVisits)
    );
    assert!(feed.items.iter().any(|item| {
        item.kind == ExceptionKind::OverdueStaffTasks
            && item.target_id == task_detail.task.id
            && item
                .allowed_actions
                .contains(&ExceptionAction::CompleteTask)
    }));
    assert!(
        feed.items
            .iter()
            .any(|item| item.kind == ExceptionKind::IntegrationSyncFailures
                && item.target_id == integration_id)
    );
    assert!(
        feed.items
            .iter()
            .any(|item| item.kind == ExceptionKind::AgedOrDeniedClaims)
    );

    let audit_count_first: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event WHERE user_id = ?1 AND action = 'daily_exceptions' AND outcome = 'success'",
            [full_reader_id],
            |row| row.get(0),
        )
        .unwrap();
    assert!(audit_count_first > 0);

    let _second = exceptions::daily_exceptions(
        &db,
        &full_reader,
        &DailyExceptionsFilter {
            office_id: Some(DEMO_OFFICE_ID),
            kind: None,
            severity: None,
        },
    )
    .unwrap();
    let audit_count_second: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event WHERE user_id = ?1 AND action = 'daily_exceptions' AND outcome = 'success'",
            [full_reader_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(audit_count_second, audit_count_first);

    let clinical_feed = exceptions::daily_exceptions(
        &db,
        &Reader {
            user_id: clinical_only_id,
        },
        &DailyExceptionsFilter {
            office_id: Some(DEMO_OFFICE_ID),
            kind: None,
            severity: None,
        },
    )
    .unwrap();
    for item in &clinical_feed.items {
        assert!(!matches!(
            item.kind,
            ExceptionKind::AgedOrDeniedClaims
                | ExceptionKind::OverduePaymentPlans
                | ExceptionKind::EligibilityReverification
                | ExceptionKind::IntegrationSyncFailures
        ));
    }
    assert!(
        clinical_feed
            .items
            .iter()
            .any(|item| item.kind == ExceptionKind::UnconfirmedVisits)
    );

    let denied_known = exceptions::daily_exceptions(
        &db,
        &Reader {
            user_id: no_perm_id,
        },
        &DailyExceptionsFilter {
            office_id: Some(DEMO_OFFICE_ID),
            kind: None,
            severity: None,
        },
    );
    let denied_unknown = exceptions::daily_exceptions(
        &db,
        &Reader {
            user_id: no_perm_id,
        },
        &DailyExceptionsFilter {
            office_id: Some("01EXMISSING000000000000000"),
            kind: None,
            severity: None,
        },
    );
    assert!(matches!(denied_known, Err(CommandError::Forbidden { .. })));
    assert!(matches!(
        denied_unknown,
        Err(CommandError::Forbidden { .. })
    ));
    let denied_audits: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event WHERE user_id = ?1 AND action = 'daily_exceptions' AND outcome = 'denied'",
            [no_perm_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(denied_audits, 2);
}
