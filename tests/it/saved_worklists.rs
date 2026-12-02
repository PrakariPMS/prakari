use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::demo::{self, DEMO_OFFICE_ID, EVERY_WEEKDAY};
use prakari::permissions::Permission;
use prakari::saved_worklists::{
    self, ColumnPredicate, NewSavedWorklist, PredicateOp, SavedWorklistError, SavedWorklistFilters,
    SavedWorklistRefusal, SortDir, UpdateSavedWorklist,
};

use crate::common::prakari_db;

fn grant_role(
    db: &prakari::db::Db,
    user_id: &str,
    role_id: &str,
    office_id: Option<&str>,
    permissions: &[Permission],
) {
    db.conn()
        .execute(
            "INSERT INTO user (id, name) VALUES (?1, ?2)",
            rusqlite::params![user_id, format!("User {user_id}")],
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO role (id, name) VALUES (?1, ?2)",
            rusqlite::params![role_id, role_id],
        )
        .unwrap();
    for permission in permissions {
        db.conn()
            .execute(
                "INSERT INTO role_permission (role_id, permission) VALUES (?1, ?2)",
                rusqlite::params![role_id, permission.as_str()],
            )
            .unwrap();
    }
    db.conn()
        .execute(
            "INSERT INTO user_role (id, user_id, role_id, office_id, effective_from) \
             VALUES (?1, ?2, ?3, ?4, '2020-01-01')",
            rusqlite::params![
                format!("ur-{user_id}-{role_id}"),
                user_id,
                role_id,
                office_id
            ],
        )
        .unwrap();
}

#[test]
fn saved_worklist_schema_enforces_checks_and_fk_indexes() {
    let db = prakari_db();
    demo::seed_demo_today(&db, &EVERY_WEEKDAY).unwrap();
    let owner_id = prakari::users::owner_user_id(&db).unwrap().unwrap();
    let practice_id: String = db
        .conn()
        .query_row("SELECT id FROM practice LIMIT 1", [], |row| row.get(0))
        .unwrap();
    let cmd_id: String = db
        .conn()
        .query_row("SELECT id FROM command LIMIT 1", [], |row| row.get(0))
        .unwrap();

    for index in [
        "saved_worklist_practice",
        "saved_worklist_created_by",
        "saved_worklist_command",
    ] {
        let found: i64 = db
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = ?1",
                [index],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(found, 1, "missing index {index}");
    }

    let bad_sort = db.conn().execute(
        "INSERT INTO saved_worklist (id, practice_id, name, source_report, filters_json, columns_json, sort_column, sort_dir, shared, created_by, created_at, updated_at, retired, command_id) \
         VALUES ('01SWBADSORT000000000000000', ?1, 'Bad', 'unconfirmed', '{}', '[]', NULL, 'sideways', 0, ?2, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 0, ?3)",
        rusqlite::params![practice_id, owner_id, cmd_id],
    );
    assert!(bad_sort.is_err());

    let blank_name = db.conn().execute(
        "INSERT INTO saved_worklist (id, practice_id, name, source_report, filters_json, columns_json, sort_column, sort_dir, shared, created_by, created_at, updated_at, retired, command_id) \
         VALUES ('01SWBLANK00000000000000000', ?1, '   ', 'unconfirmed', '{}', '[]', NULL, 'asc', 0, ?2, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 0, ?3)",
        rusqlite::params![practice_id, owner_id, cmd_id],
    );
    assert!(blank_name.is_err());
}

#[test]
fn saved_worklist_validation_rejects_unknown_sources_filters_columns_and_predicates() {
    let db = prakari_db();
    demo::seed_demo_today(&db, &EVERY_WEEKDAY).unwrap();
    let owner_id = prakari::users::owner_user_id(&db).unwrap().unwrap();

    let unknown_source = saved_worklists::create_saved_worklist(
        &db,
        &CommandRequest {
            user_id: &owner_id,
            idempotency_key: "sw-val-1",
            request_hash: "h1",
        },
        &NewSavedWorklist {
            name: "SQL Injection",
            source_report: "SELECT * FROM patient",
            filters: &SavedWorklistFilters::default(),
            columns: &[],
            sort_column: None,
            sort_dir: SortDir::Asc,
            shared: false,
        },
    );
    assert!(matches!(
        unknown_source,
        Err(CommandError::SavedWorklist(SavedWorklistError::Refused(
            SavedWorklistRefusal::UnknownSourceReport(_)
        )))
    ));

    let unsupported_filter = saved_worklists::create_saved_worklist(
        &db,
        &CommandRequest {
            user_id: &owner_id,
            idempotency_key: "sw-val-2",
            request_hash: "h2",
        },
        &NewSavedWorklist {
            name: "Bad Filter",
            source_report: "unconfirmed",
            filters: &SavedWorklistFilters {
                carrier_id: Some("01CARRIER".to_string()),
                ..SavedWorklistFilters::default()
            },
            columns: &[],
            sort_column: None,
            sort_dir: SortDir::Asc,
            shared: false,
        },
    );
    assert!(matches!(
        unsupported_filter,
        Err(CommandError::SavedWorklist(SavedWorklistError::Refused(
            SavedWorklistRefusal::UnsupportedFilter(_)
        )))
    ));

    let unknown_col = saved_worklists::create_saved_worklist(
        &db,
        &CommandRequest {
            user_id: &owner_id,
            idempotency_key: "sw-val-3",
            request_hash: "h3",
        },
        &NewSavedWorklist {
            name: "Bad Col",
            source_report: "unconfirmed",
            filters: &SavedWorklistFilters::default(),
            columns: &["nonexistent_col".to_string()],
            sort_column: None,
            sort_dir: SortDir::Asc,
            shared: false,
        },
    );
    assert!(matches!(
        unknown_col,
        Err(CommandError::SavedWorklist(SavedWorklistError::Refused(
            SavedWorklistRefusal::UnknownColumn(_)
        )))
    ));

    let bad_sort_col = saved_worklists::create_saved_worklist(
        &db,
        &CommandRequest {
            user_id: &owner_id,
            idempotency_key: "sw-val-4",
            request_hash: "h4",
        },
        &NewSavedWorklist {
            name: "Bad Sort Col",
            source_report: "unconfirmed",
            filters: &SavedWorklistFilters::default(),
            columns: &[],
            sort_column: Some("bogus"),
            sort_dir: SortDir::Desc,
            shared: false,
        },
    );
    assert!(matches!(
        bad_sort_col,
        Err(CommandError::SavedWorklist(SavedWorklistError::Refused(
            SavedWorklistRefusal::UnknownColumn(_)
        )))
    ));

    let dup_col = saved_worklists::create_saved_worklist(
        &db,
        &CommandRequest {
            user_id: &owner_id,
            idempotency_key: "sw-val-5",
            request_hash: "h5",
        },
        &NewSavedWorklist {
            name: "Dup Col",
            source_report: "unconfirmed",
            filters: &SavedWorklistFilters::default(),
            columns: &["patient".to_string(), "patient".to_string()],
            sort_column: None,
            sort_dir: SortDir::Asc,
            shared: false,
        },
    );
    assert!(matches!(
        dup_col,
        Err(CommandError::SavedWorklist(SavedWorklistError::Refused(
            SavedWorklistRefusal::DuplicateColumn(_)
        )))
    ));
}

#[test]
fn saved_worklists_run_shape_export_enforce_rbac_and_audit_phi() {
    let db = prakari_db();
    demo::seed_demo_today(&db, &EVERY_WEEKDAY).unwrap();
    let owner_id = prakari::users::owner_user_id(&db).unwrap().unwrap();
    let schedule_only_id = "01SWUSER000000000000000001";
    grant_role(
        &db,
        schedule_only_id,
        "sw-schedule-only",
        Some(DEMO_OFFICE_ID),
        &[Permission::ScheduleView, Permission::PatientView],
    );

    let created = saved_worklists::create_saved_worklist(
        &db,
        &CommandRequest {
            user_id: &owner_id,
            idempotency_key: "sw-unconf-1",
            request_hash: "hu1",
        },
        &NewSavedWorklist {
            name: "Morning Unconfirmed",
            source_report: "unconfirmed",
            filters: &SavedWorklistFilters {
                office_id: Some(DEMO_OFFICE_ID.to_string()),
                ..SavedWorklistFilters::default()
            },
            columns: &["patient".to_string(), "visit".to_string()],
            sort_column: Some("patient"),
            sort_dir: SortDir::Desc,
            shared: true,
        },
    )
    .unwrap();
    assert_eq!(created.name, "Morning Unconfirmed");
    assert_eq!(created.columns, vec!["patient", "visit"]);
    assert_eq!(created.created_by, owner_id);

    let replayed = saved_worklists::create_saved_worklist(
        &db,
        &CommandRequest {
            user_id: &owner_id,
            idempotency_key: "sw-unconf-1",
            request_hash: "hu1",
        },
        &NewSavedWorklist {
            name: "Morning Unconfirmed",
            source_report: "unconfirmed",
            filters: &SavedWorklistFilters {
                office_id: Some(DEMO_OFFICE_ID.to_string()),
                ..SavedWorklistFilters::default()
            },
            columns: &["patient".to_string(), "visit".to_string()],
            sort_column: Some("patient"),
            sort_dir: SortDir::Desc,
            shared: true,
        },
    )
    .unwrap();
    assert_eq!(replayed.id, created.id);

    let owner_reader = Reader { user_id: &owner_id };
    let shaped =
        saved_worklists::run_saved_worklist(&db, &owner_reader, &created.id, None).unwrap();
    assert_eq!(shaped.title, "Morning Unconfirmed");
    let col_keys: Vec<&str> = shaped.columns.iter().map(|c| c.key.as_str()).collect();
    assert_eq!(col_keys, vec!["patient", "visit"]);
    assert!(!shaped.rows.is_empty());

    let shared_denials = saved_worklists::create_saved_worklist(
        &db,
        &CommandRequest {
            user_id: &owner_id,
            idempotency_key: "sw-denials-1",
            request_hash: "hd1",
        },
        &NewSavedWorklist {
            name: "Shared Denials",
            source_report: "denials",
            filters: &SavedWorklistFilters::default(),
            columns: &[],
            sort_column: None,
            sort_dir: SortDir::Asc,
            shared: true,
        },
    )
    .unwrap();

    let private_wl = saved_worklists::create_saved_worklist(
        &db,
        &CommandRequest {
            user_id: &owner_id,
            idempotency_key: "sw-private-1",
            request_hash: "hp1",
        },
        &NewSavedWorklist {
            name: "Owner Private Unconfirmed",
            source_report: "unconfirmed",
            filters: &SavedWorklistFilters::default(),
            columns: &[],
            sort_column: None,
            sort_dir: SortDir::Asc,
            shared: false,
        },
    )
    .unwrap();

    let sched_reader = Reader {
        user_id: schedule_only_id,
    };
    let sched_list = saved_worklists::list_saved_worklists(&db, &sched_reader).unwrap();
    assert!(sched_list.iter().any(|w| w.id == created.id));
    assert!(!sched_list.iter().any(|w| w.id == shared_denials.id));
    assert!(!sched_list.iter().any(|w| w.id == private_wl.id));

    let denied_run =
        saved_worklists::run_saved_worklist(&db, &sched_reader, &shared_denials.id, None);
    assert!(matches!(
        denied_run,
        Err(CommandError::Forbidden {
            permission: Permission::ClaimView
        })
    ));

    let hidden_private =
        saved_worklists::run_saved_worklist(&db, &sched_reader, &private_wl.id, None);
    assert!(matches!(
        hidden_private,
        Err(CommandError::SavedWorklist(SavedWorklistError::Refused(
            SavedWorklistRefusal::NotFound
        )))
    ));

    let no_phi_export =
        saved_worklists::export_saved_worklist_csv(&db, &sched_reader, &created.id, None).unwrap();
    assert!(!no_phi_export.phi);
    assert!(!no_phi_export.columns.iter().any(|c| c == "Patient"));

    let phi_export =
        saved_worklists::export_saved_worklist_csv(&db, &owner_reader, &created.id, None).unwrap();
    assert!(phi_export.phi);
    assert!(phi_export.columns.iter().any(|c| c == "Patient"));
    let export_audits: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM report_export WHERE user_id = ?1 AND report = 'unconfirmed'",
            [&owner_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(export_audits, 1);

    let first_patient_name = match &shaped.rows[0].cells[0] {
        prakari::reports::model::Cell::Text(text) => text.clone(),
        other => panic!("expected patient name text, got {other:?}"),
    };
    let updated = saved_worklists::update_saved_worklist(
        &db,
        &CommandRequest {
            user_id: &owner_id,
            idempotency_key: "sw-unconf-upd",
            request_hash: "hu2",
        },
        &created.id,
        &UpdateSavedWorklist {
            name: "Single Patient Unconfirmed",
            filters: &SavedWorklistFilters {
                office_id: Some(DEMO_OFFICE_ID.to_string()),
                predicates: vec![ColumnPredicate {
                    column: "patient".to_string(),
                    op: PredicateOp::Eq,
                    value: first_patient_name.clone(),
                }],
                ..SavedWorklistFilters::default()
            },
            columns: &["patient".to_string(), "visit".to_string()],
            sort_column: Some("visit"),
            sort_dir: SortDir::Asc,
            shared: true,
        },
    )
    .unwrap();
    let filtered_report =
        saved_worklists::run_saved_worklist(&db, &owner_reader, &updated.id, None).unwrap();
    assert!(!filtered_report.rows.is_empty());
    for row in &filtered_report.rows {
        assert_eq!(
            row.cells[0],
            prakari::reports::model::Cell::Text(first_patient_name.clone())
        );
    }

    let not_owner_retire = saved_worklists::retire_saved_worklist(
        &db,
        &CommandRequest {
            user_id: schedule_only_id,
            idempotency_key: "sw-retire-denied",
            request_hash: "hr0",
        },
        &created.id,
    );
    assert!(matches!(
        not_owner_retire,
        Err(CommandError::SavedWorklist(SavedWorklistError::Refused(
            SavedWorklistRefusal::NotOwner
        )))
    ));

    let retired = saved_worklists::retire_saved_worklist(
        &db,
        &CommandRequest {
            user_id: &owner_id,
            idempotency_key: "sw-retire-ok",
            request_hash: "hr1",
        },
        &created.id,
    )
    .unwrap();
    assert!(retired.retired);
    assert!(
        !saved_worklists::list_saved_worklists(&db, &owner_reader)
            .unwrap()
            .iter()
            .any(|w| w.id == created.id)
    );
}
