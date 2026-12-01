use chrono::{FixedOffset, TimeZone};
use prakari::commands::{CommandError, CommandRequest};
use prakari::db::{Clock, Db};
use prakari::labs::{self, Lab};
use prakari::organization::SetupError;
use prakari::permissions::Permission;

use crate::common::*;

const OTHER_USER: &str = "01JA0000000000000000000098";
const NO_CATALOG_ROLE: &str = "test-role-no-setup-catalog";

fn db_on_practice_day(year: i32, month: u32, day: u32) -> Db {
    let instant = FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(year, month, day, 10, 0, 0)
        .unwrap();
    let db = Db::create_prakari_in_memory(Clock::Fixed(instant)).unwrap();
    prakari_fixture(&db);
    insert_prakari_actor(&db);
    db
}

fn req<'a>(key: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id: PRAKARI_ACTOR,
        idempotency_key: key,
        request_hash: key,
    }
}

type AuditRow = (String, String, String, Option<String>, Option<String>);
type FailureAuditRow = (String, String, Option<String>, Option<String>);

fn audit_rows(db: &Db, action: &str) -> Vec<AuditRow> {
    db.conn()
        .prepare(
            "SELECT outcome, target_table, target_id, patient_id, permission \
             FROM audit_event WHERE action = ?1 ORDER BY position",
        )
        .unwrap()
        .query_map([action], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn failure_audit_rows(db: &Db, action: &str) -> Vec<FailureAuditRow> {
    audit_rows(db, action)
        .into_iter()
        .map(|(outcome, table, target_id, patient, permission)| {
            assert!(!target_id.is_empty());
            (outcome, table, patient, permission)
        })
        .collect()
}

fn index_columns(db: &Db, table: &str) -> Vec<Vec<String>> {
    let names: Vec<String> = db
        .conn()
        .prepare(&format!("SELECT name FROM pragma_index_list('{table}')"))
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    names
        .into_iter()
        .map(|name| {
            db.conn()
                .prepare(&format!(
                    "SELECT name FROM pragma_index_info('{name}') ORDER BY seqno"
                ))
                .unwrap()
                .query_map([], |row| row.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        })
        .collect()
}

#[test]
fn a_ten_business_day_case_sent_the_friday_before_thanksgiving_is_due_december_seventh() {
    let db = db_on_practice_day(2026, 11, 20);
    let lab_id = labs::set_lab(&db, &req("lab-1"), "Dental Arts", Some("555-0142"), 10).unwrap();
    labs::set_holiday(&db, &req("hol-1"), date("2026-11-26"), "Thanksgiving").unwrap();
    let listed = labs::lab_directory(&db, &READER).unwrap();
    assert_eq!(
        listed,
        vec![Lab {
            id: lab_id,
            name: "Dental Arts".to_string(),
            phone: Some("555-0142".to_string()),
            turnaround_business_days: 10,
            due_on: date("2026-12-07"),
        }]
    );
}

#[test]
fn without_the_holiday_the_same_case_is_due_december_fourth() {
    let db = db_on_practice_day(2026, 11, 20);
    let lab_id = labs::set_lab(&db, &req("lab-1"), "Dental Arts", Some("555-0142"), 10).unwrap();
    let listed = labs::lab_directory(&db, &READER).unwrap();
    assert_eq!(
        listed,
        vec![Lab {
            id: lab_id,
            name: "Dental Arts".to_string(),
            phone: Some("555-0142".to_string()),
            turnaround_business_days: 10,
            due_on: date("2026-12-04"),
        }]
    );
}

#[test]
fn removing_the_holiday_restores_december_fourth() {
    let db = db_on_practice_day(2026, 11, 20);
    labs::set_lab(&db, &req("lab-1"), "Dental Arts", None, 10).unwrap();
    labs::set_holiday(&db, &req("hol-1"), date("2026-11-26"), "Thanksgiving").unwrap();
    labs::set_holiday(
        &db,
        &req("hol-rename"),
        date("2026-11-26"),
        "Thanksgiving Day",
    )
    .unwrap();
    let stored_name: String = db
        .conn()
        .query_row(
            "SELECT name FROM holiday WHERE on_date = '2026-11-26'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored_name, "Thanksgiving Day");
    assert_eq!(
        labs::lab_directory(&db, &READER).unwrap()[0].due_on,
        date("2026-12-07")
    );
    labs::remove_holiday(&db, &req("hol-rm"), date("2026-11-26")).unwrap();
    assert_eq!(count(&db, "SELECT COUNT(*) FROM holiday"), 0);
    assert_eq!(
        labs::lab_directory(&db, &READER).unwrap()[0].due_on,
        date("2026-12-04")
    );
    assert_eq!(
        audit_rows(&db, "remove_holiday"),
        vec![(
            "success".to_string(),
            "holiday".to_string(),
            "2026-11-26".to_string(),
            None,
            None,
        )]
    );
}

#[test]
fn a_holiday_on_a_saturday_does_not_push_the_due_date() {
    let db = db_on_practice_day(2026, 11, 20);
    labs::set_lab(&db, &req("lab-1"), "Dental Arts", None, 10).unwrap();
    labs::set_holiday(&db, &req("hol-1"), date("2026-11-26"), "Thanksgiving").unwrap();
    labs::set_holiday(
        &db,
        &req("hol-2"),
        date("2026-11-28"),
        "Saturday After Thanksgiving",
    )
    .unwrap();
    assert_eq!(
        labs::lab_directory(&db, &READER).unwrap()[0].due_on,
        date("2026-12-07")
    );
}

#[test]
fn a_case_sent_on_a_saturday_with_one_day_is_due_monday() {
    let db = db_on_practice_day(2026, 11, 21);
    labs::set_lab(&db, &req("lab-1"), "Express Lab", None, 1).unwrap();
    assert_eq!(
        labs::lab_directory(&db, &READER).unwrap()[0].due_on,
        date("2026-11-23")
    );
}

#[test]
fn the_due_date_follows_the_practice_day_not_the_utc_day() {
    let thursday_evening_denver_friday_utc = FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(2026, 11, 19, 20, 0, 0)
        .unwrap();
    let db =
        Db::create_prakari_in_memory(Clock::Fixed(thursday_evening_denver_friday_utc)).unwrap();
    prakari_fixture(&db);
    insert_prakari_actor(&db);
    assert_eq!(db.now_utc().date(), date("2026-11-20"));
    labs::set_lab(&db, &req("lab-1"), "Next Day Lab", None, 1).unwrap();
    assert_eq!(
        labs::lab_directory(&db, &READER).unwrap()[0].due_on,
        date("2026-11-20")
    );
}

#[test]
fn setting_a_lab_again_updates_its_phone_and_turnaround_on_the_same_row() {
    let db = db_on_practice_day(2026, 11, 20);
    let first_id = labs::set_lab(&db, &req("lab-1"), " Dental Arts ", Some("555-0100"), 5).unwrap();
    let second_id =
        labs::set_lab(&db, &req("lab-2"), "Dental Arts", Some(" 555-0199 "), 12).unwrap();
    assert_eq!(second_id, first_id);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM lab"), 1);
    let listed = labs::lab_directory(&db, &READER).unwrap();
    assert_eq!(
        listed,
        vec![Lab {
            id: first_id.clone(),
            name: "Dental Arts".to_string(),
            phone: Some("555-0199".to_string()),
            turnaround_business_days: 12,
            due_on: date("2026-12-08"),
        }]
    );
    assert_eq!(
        audit_rows(&db, "set_lab"),
        vec![
            (
                "success".to_string(),
                "lab".to_string(),
                first_id.clone(),
                None,
                None,
            ),
            (
                "success".to_string(),
                "lab".to_string(),
                first_id,
                None,
                None,
            ),
        ]
    );
}

#[test]
fn a_user_without_setup_catalog_cannot_set_a_lab_or_a_holiday() {
    let db = db_on_practice_day(2026, 11, 20);
    labs::set_holiday(&db, &req("seed-hol"), date("2026-11-26"), "Thanksgiving").unwrap();
    insert_user(&db, OTHER_USER, "Assistant");
    create_role(
        &db,
        NO_CATALOG_ROLE,
        "No Catalog",
        &[Permission::ChartRecord],
    );
    assign_role(&db, OTHER_USER, NO_CATALOG_ROLE, None);
    let other_req = |key: &'static str| CommandRequest {
        user_id: OTHER_USER,
        idempotency_key: key,
        request_hash: key,
    };

    assert!(matches!(
        labs::set_lab(&db, &other_req("no-lab"), "Dental Arts", None, 10),
        Err(CommandError::Forbidden {
            permission: Permission::SetupCatalog,
        })
    ));
    assert_eq!(count(&db, "SELECT COUNT(*) FROM lab"), 0);
    assert_eq!(
        failure_audit_rows(&db, "set_lab"),
        vec![(
            "denied".to_string(),
            "command".to_string(),
            None,
            Some("setup.catalog".to_string()),
        )]
    );

    assert!(matches!(
        labs::set_holiday(&db, &other_req("no-hol"), date("2026-12-25"), "Christmas"),
        Err(CommandError::Forbidden {
            permission: Permission::SetupCatalog,
        })
    ));
    assert_eq!(count(&db, "SELECT COUNT(*) FROM holiday"), 1);
    assert_eq!(
        failure_audit_rows(&db, "set_holiday").last().cloned(),
        Some((
            "denied".to_string(),
            "command".to_string(),
            None,
            Some("setup.catalog".to_string()),
        ))
    );

    assert!(matches!(
        labs::remove_holiday(&db, &other_req("no-rm"), date("2026-11-26")),
        Err(CommandError::Forbidden {
            permission: Permission::SetupCatalog,
        })
    ));
    assert_eq!(count(&db, "SELECT COUNT(*) FROM holiday"), 1);
    assert_eq!(
        failure_audit_rows(&db, "remove_holiday"),
        vec![(
            "denied".to_string(),
            "command".to_string(),
            None,
            Some("setup.catalog".to_string()),
        )]
    );
}

#[test]
fn setting_a_lab_with_a_blank_name_is_refused() {
    let db = db_on_practice_day(2026, 11, 20);
    let outcome = labs::set_lab(&db, &req("blank-lab"), "   ", Some("555-0142"), 10);
    let err = match outcome {
        Err(CommandError::Setup(err)) => err,
        other => panic!("expected SetupError, got {other:?}"),
    };
    assert_eq!(err, SetupError::LabNeedsName);
    assert_eq!(err.code(), "lab_needs_name");
    assert_eq!(err.sentence(), "Enter the name of the lab.");
    assert_eq!(count(&db, "SELECT COUNT(*) FROM lab"), 0);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM command"), 0);
    assert_eq!(
        failure_audit_rows(&db, "set_lab"),
        vec![("failed".to_string(), "command".to_string(), None, None)]
    );
}

#[test]
fn setting_a_lab_with_turnaround_outside_one_to_sixty_is_refused() {
    let db = db_on_practice_day(2026, 11, 20);
    for (key, days) in [("zero-days", 0), ("sixty-one-days", 61)] {
        let outcome = labs::set_lab(&db, &req(key), "Dental Arts", None, days);
        let err = match outcome {
            Err(CommandError::Setup(err)) => err,
            other => panic!("expected SetupError for {days}, got {other:?}"),
        };
        assert_eq!(err, SetupError::LabTurnaroundOutOfRange);
        assert_eq!(err.code(), "lab_turnaround_out_of_range");
        assert_eq!(err.sentence(), "Turnaround must be 1 to 60 business days.");
    }
    assert_eq!(count(&db, "SELECT COUNT(*) FROM lab"), 0);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM command"), 0);
    assert_eq!(
        failure_audit_rows(&db, "set_lab"),
        vec![
            ("failed".to_string(), "command".to_string(), None, None),
            ("failed".to_string(), "command".to_string(), None, None),
        ]
    );
}

#[test]
fn setting_a_holiday_with_a_blank_name_is_refused() {
    let db = db_on_practice_day(2026, 11, 20);
    let outcome = labs::set_holiday(&db, &req("blank-hol"), date("2026-11-26"), "  ");
    let err = match outcome {
        Err(CommandError::Setup(err)) => err,
        other => panic!("expected SetupError, got {other:?}"),
    };
    assert_eq!(err, SetupError::HolidayNeedsName);
    assert_eq!(err.code(), "holiday_needs_name");
    assert_eq!(err.sentence(), "Enter the name of the holiday.");
    assert_eq!(count(&db, "SELECT COUNT(*) FROM holiday"), 0);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM command"), 0);
    assert_eq!(
        failure_audit_rows(&db, "set_holiday"),
        vec![("failed".to_string(), "command".to_string(), None, None)]
    );
}

#[test]
fn removing_a_date_that_is_not_a_holiday_is_refused() {
    let db = db_on_practice_day(2026, 11, 20);
    let outcome = labs::remove_holiday(&db, &req("missing-hol"), date("2026-11-26"));
    let err = match outcome {
        Err(CommandError::Setup(err)) => err,
        other => panic!("expected SetupError, got {other:?}"),
    };
    assert_eq!(err, SetupError::HolidayNotFound);
    assert_eq!(err.code(), "holiday_not_found");
    assert_eq!(err.sentence(), "That date is not a holiday.");
    assert_eq!(count(&db, "SELECT COUNT(*) FROM holiday"), 0);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM command"), 0);
    assert_eq!(
        failure_audit_rows(&db, "remove_holiday"),
        vec![("failed".to_string(), "command".to_string(), None, None)]
    );
}

#[test]
fn the_schema_refuses_turnaround_zero_and_sixty_one() {
    let db = db_on_practice_day(2026, 11, 20);
    for (id, days) in [("lab-0", 0), ("lab-61", 61)] {
        let outcome = db.conn().execute(
            "INSERT INTO lab (id, practice_id, name, turnaround_business_days) \
             VALUES (?1, ?2, 'Dental Arts', ?3)",
            rusqlite::params![id, PRAKARI_PRACTICE, days],
        );
        assert!(outcome.is_err(), "expected CHECK refusal for {days}");
    }
    assert!(
        db.conn()
            .execute(
                "INSERT INTO lab (id, practice_id, name, turnaround_business_days) \
                 VALUES ('lab-1', ?1, 'Fast Lab', 1)",
                [PRAKARI_PRACTICE],
            )
            .is_ok()
    );
    assert!(
        db.conn()
            .execute(
                "INSERT INTO lab (id, practice_id, name, turnaround_business_days) \
                 VALUES ('lab-60', ?1, 'Slow Lab', 60)",
                [PRAKARI_PRACTICE],
            )
            .is_ok()
    );
}

#[test]
fn the_schema_refuses_a_blank_lab_name() {
    let db = db_on_practice_day(2026, 11, 20);
    for (id, name) in [("lab-empty", ""), ("lab-spaces", "   ")] {
        let outcome = db.conn().execute(
            "INSERT INTO lab (id, practice_id, name, turnaround_business_days) \
             VALUES (?1, ?2, ?3, 10)",
            [id, PRAKARI_PRACTICE, name],
        );
        assert!(outcome.is_err(), "expected CHECK refusal for {name:?}");
    }
}

#[test]
fn the_schema_refuses_a_blank_lab_phone() {
    let db = db_on_practice_day(2026, 11, 20);
    for (id, phone) in [("lab-empty", ""), ("lab-spaces", "   ")] {
        let outcome = db.conn().execute(
            "INSERT INTO lab (id, practice_id, name, phone, turnaround_business_days) \
             VALUES (?1, ?2, 'Dental Arts', ?3, 10)",
            [id, PRAKARI_PRACTICE, phone],
        );
        assert!(outcome.is_err(), "expected CHECK refusal for {phone:?}");
    }
}

#[test]
fn the_schema_refuses_a_second_lab_with_the_same_name() {
    let db = db_on_practice_day(2026, 11, 20);
    db.conn()
        .execute(
            "INSERT INTO lab (id, practice_id, name, turnaround_business_days) \
             VALUES ('lab-1', ?1, 'Dental Arts', 10)",
            [PRAKARI_PRACTICE],
        )
        .unwrap();
    let duplicate = db.conn().execute(
        "INSERT INTO lab (id, practice_id, name, turnaround_business_days) \
         VALUES ('lab-2', ?1, 'Dental Arts', 5)",
        [PRAKARI_PRACTICE],
    );
    assert!(duplicate.is_err());
}

#[test]
fn the_schema_refuses_a_blank_holiday_name() {
    let db = db_on_practice_day(2026, 11, 20);
    for (on_date, name) in [("2026-11-26", ""), ("2026-11-27", "   ")] {
        let outcome = db.conn().execute(
            "INSERT INTO holiday (practice_id, on_date, name) VALUES (?1, ?2, ?3)",
            [PRAKARI_PRACTICE, on_date, name],
        );
        assert!(outcome.is_err(), "expected CHECK refusal for {name:?}");
    }
}

#[test]
fn the_schema_refuses_a_second_holiday_on_the_same_date() {
    let db = db_on_practice_day(2026, 11, 20);
    db.conn()
        .execute(
            "INSERT INTO holiday (practice_id, on_date, name) \
             VALUES (?1, '2026-11-26', 'Thanksgiving')",
            [PRAKARI_PRACTICE],
        )
        .unwrap();
    let duplicate = db.conn().execute(
        "INSERT INTO holiday (practice_id, on_date, name) \
         VALUES (?1, '2026-11-26', 'Duplicate')",
        [PRAKARI_PRACTICE],
    );
    assert!(duplicate.is_err());
}

#[test]
fn the_schema_indexes_the_practice_foreign_key_on_lab_and_holiday() {
    let db = db_on_practice_day(2026, 11, 20);
    let lab_indexes = index_columns(&db, "lab");
    assert!(
        lab_indexes
            .iter()
            .any(|cols| cols.first().map(String::as_str) == Some("practice_id")),
        "lab indexes: {lab_indexes:?}"
    );
    let holiday_indexes = index_columns(&db, "holiday");
    assert!(
        holiday_indexes
            .iter()
            .any(|cols| cols.first().map(String::as_str) == Some("practice_id")),
        "holiday indexes: {holiday_indexes:?}"
    );
}

#[test]
fn the_directory_lists_labs_by_name() {
    let db = db_on_practice_day(2026, 11, 20);
    let zenith_id = labs::set_lab(&db, &req("lab-z"), "Zenith", Some("555-0200"), 7).unwrap();
    let acme_id = labs::set_lab(&db, &req("lab-a"), "Acme", None, 3).unwrap();
    let listed = labs::lab_directory(&db, &READER).unwrap();
    assert_eq!(
        listed,
        vec![
            Lab {
                id: acme_id,
                name: "Acme".to_string(),
                phone: None,
                turnaround_business_days: 3,
                due_on: date("2026-11-25"),
            },
            Lab {
                id: zenith_id,
                name: "Zenith".to_string(),
                phone: Some("555-0200".to_string()),
                turnaround_business_days: 7,
                due_on: date("2026-12-01"),
            },
        ]
    );
}

#[test]
fn the_directory_is_readable_with_setup_catalog_or_chart_record_and_denied_without_either() {
    let db = db_on_practice_day(2026, 11, 20);
    let lab_id = labs::set_lab(&db, &req("lab-1"), "Dental Arts", Some("555-0142"), 10).unwrap();
    let catalog_user = "01JA0000000000000000000095";
    let record_user = "01JA0000000000000000000096";
    let neither_user = "01JA0000000000000000000097";
    insert_user(&db, catalog_user, "Catalog Only");
    insert_user(&db, record_user, "Record Only");
    insert_user(&db, neither_user, "Neither");
    create_role(
        &db,
        "role-catalog-only",
        "Catalog Only",
        &[Permission::SetupCatalog],
    );
    create_role(
        &db,
        "role-record-only",
        "Record Only",
        &[Permission::ChartRecord],
    );
    create_role(
        &db,
        "role-neither",
        "Neither",
        &[Permission::PatientView, Permission::ScheduleView],
    );
    assign_role(&db, catalog_user, "role-catalog-only", None);
    assign_role(&db, record_user, "role-record-only", None);
    assign_role(&db, neither_user, "role-neither", None);

    let from_catalog = labs::lab_directory(
        &db,
        &prakari::commands::Reader {
            user_id: catalog_user,
        },
    )
    .unwrap();
    assert_eq!(from_catalog.len(), 1);
    assert_eq!(from_catalog[0].id, lab_id);

    let from_record = labs::lab_directory(
        &db,
        &prakari::commands::Reader {
            user_id: record_user,
        },
    )
    .unwrap();
    assert_eq!(from_record, from_catalog);

    let denied = labs::lab_directory(
        &db,
        &prakari::commands::Reader {
            user_id: neither_user,
        },
    );
    assert!(matches!(
        denied,
        Err(CommandError::Forbidden {
            permission: Permission::ChartRecord,
        })
    ));
    assert_eq!(
        failure_audit_rows(&db, "lab_directory"),
        vec![(
            "denied".to_string(),
            "query".to_string(),
            None,
            Some("chart.record".to_string()),
        )]
    );
}
