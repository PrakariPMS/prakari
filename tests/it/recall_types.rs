use std::collections::BTreeSet;

use crate::common::*;
use prakari::clinical_corrections::{self, ClinicalStream};
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::lists;
use prakari::local_time::LocalRange;
use prakari::patients::{self, NewPatient, NewPerson};
use prakari::permissions::Permission;
use prakari::recall_types::{
    self, NewRecallType, PatientRecallInput, RecallDueByType, RecallTypeError,
};
use prakari::schedule::{self, NewAppointment, ResourceSegment};

const PROPHY_CODE_ID: &str = "01JA0000000000000000000501";
const PERIO_CODE_ID: &str = "01JA0000000000000000000502";
const BITEWINGS_CODE_ID: &str = "01JA0000000000000000000503";
const PANO_CODE_ID: &str = "01JA0000000000000000000504";
const CHILD_PROPHY_CODE_ID: &str = "01JA0000000000000000000505";
const OPERATORY: &str = "01JA0000000000000000000510";
const MISSING_ID: &str = "01JA00000000000000000009ZZ";

fn req<'a>(user_id: &'a str, key: &'a str, hash: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id,
        idempotency_key: key,
        request_hash: hash,
    }
}

fn seed_dental_codes(books: &Books) {
    for (id, code) in [
        (PROPHY_CODE_ID, "D1110"),
        (PERIO_CODE_ID, "D4910"),
        (BITEWINGS_CODE_ID, "D0274"),
        (PANO_CODE_ID, "D0330"),
        (CHILD_PROPHY_CODE_ID, "D1120"),
    ] {
        insert_code(&books.db, id, code);
    }
}

fn seed_booking_resources(books: &Books) {
    insert_prakari_operatory(&books.db, OPERATORY, PRAKARI_OFFICE);
    insert_prakari_provider_office(
        &books.db,
        PRAKARI_PROVIDER,
        PRAKARI_OFFICE,
        "2026-01-01",
        None,
    );
    for weekday in 0..7 {
        for (provider_id, operatory_id) in [(Some(PRAKARI_PROVIDER), None), (None, Some(OPERATORY))]
        {
            insert_prakari_availability_rule(
                &books.db,
                &WeeklyRule {
                    office_id: PRAKARI_OFFICE,
                    provider_id,
                    operatory_id,
                    weekday,
                    start_time: "00:00",
                    end_time: "23:00",
                    effective_from: "2026-01-01",
                    effective_to: None,
                },
            );
        }
    }
}

fn add_patient_at_office(
    books: &Books,
    key: &str,
    first_name: &str,
    last_name: &str,
    office_id: &str,
) -> (String, String) {
    let person_id = patients::create_person(
        &books.db,
        &request(&format!("{key}-person"), &format!("{key}-person")),
        &NewPerson {
            first_name,
            last_name,
            birth_date: Some(date("1985-04-12")),
            email: None,
            mobile_phone: None,
        },
    )
    .unwrap();
    let patient_id = patients::create_patient(
        &books.db,
        &request(&format!("{key}-patient"), &format!("{key}-patient")),
        &NewPatient {
            person_id: &person_id,
            practice_id: PRAKARI_PRACTICE,
            home_office_id: office_id,
        },
    )
    .unwrap();
    let chart_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM chart WHERE patient_id = ?1 AND role = 'office'",
            [&patient_id],
            |row| row.get(0),
        )
        .unwrap();
    (patient_id, chart_id)
}

fn index_columns(db: &prakari::db::Db, index_name: &str) -> Vec<String> {
    db.conn()
        .prepare("SELECT name FROM pragma_index_info(?1) ORDER BY seqno")
        .unwrap()
        .query_map([index_name], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn index_table(db: &prakari::db::Db, index_name: &str) -> String {
    db.conn()
        .query_row(
            "SELECT tbl_name FROM sqlite_master WHERE type = 'index' AND name = ?1",
            [index_name],
            |row| row.get(0),
        )
        .unwrap()
}

fn foreign_key_columns(db: &prakari::db::Db, table: &str) -> BTreeSet<String> {
    db.conn()
        .prepare(&format!(
            "SELECT \"from\" FROM pragma_foreign_key_list('{table}')"
        ))
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn indexed_leading_columns(db: &prakari::db::Db, table: &str) -> BTreeSet<String> {
    db.conn()
        .prepare(&format!(
            "SELECT info.name \
             FROM pragma_index_list('{table}') list \
             JOIN pragma_index_info(list.name) info \
             WHERE info.seqno = 0"
        ))
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn denied_rows(db: &prakari::db::Db, user_id: &str) -> Vec<(String, Option<String>)> {
    db.conn()
        .prepare(
            "SELECT action, permission FROM audit_event \
             WHERE outcome = 'denied' AND user_id = ?1 ORDER BY position",
        )
        .unwrap()
        .query_map([user_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn recall_type_trigger_and_patient_recall_schema_checks_uniques_and_fk_indexes_are_enforced() {
    let books = books();
    seed_dental_codes(&books);
    let db = &books.db;

    for (index_name, table, expected_cols) in [
        ("recall_type_practice", "recall_type", vec!["practice_id"]),
        ("recall_type_command", "recall_type", vec!["command_id"]),
        (
            "recall_type_trigger_code_proc",
            "recall_type_trigger_code",
            vec!["procedure_code_id"],
        ),
        ("patient_recall_chart", "patient_recall", vec!["chart_id"]),
        (
            "patient_recall_type",
            "patient_recall",
            vec!["recall_type_id"],
        ),
        (
            "patient_recall_command",
            "patient_recall",
            vec!["command_id"],
        ),
    ] {
        assert_eq!(index_table(db, index_name), table);
        assert_eq!(
            index_columns(db, index_name),
            expected_cols
                .into_iter()
                .map(str::to_string)
                .collect::<Vec<_>>()
        );
    }

    for table in ["recall_type", "recall_type_trigger_code", "patient_recall"] {
        let fks = foreign_key_columns(db, table);
        let indexed = indexed_leading_columns(db, table);
        for fk in &fks {
            assert!(
                indexed.contains(fk),
                "missing FK index on {table}.{fk}; indexed={indexed:?}"
            );
        }
    }

    let prophy_id = recall_types::create_recall_type(
        db,
        &req(PRAKARI_ACTOR, "rt-seed", "rt-seed"),
        &NewRecallType {
            name: "Prophy",
            default_interval_months: 6,
            trigger_code_ids: &[PROPHY_CODE_ID],
        },
    )
    .unwrap();
    let command_id: String = db
        .conn()
        .query_row(
            "SELECT command_id FROM recall_type WHERE id = ?1",
            [&prophy_id],
            |row| row.get(0),
        )
        .unwrap();

    assert!(
        db.conn()
            .execute(
                "INSERT INTO recall_type (id, practice_id, name, default_interval_months, active, command_id) \
                 VALUES ('rt-blank', ?1, '   ', 6, 1, ?2)",
                rusqlite::params![PRAKARI_PRACTICE, &command_id],
            )
            .is_err()
    );
    assert!(
        db.conn()
            .execute(
                "INSERT INTO recall_type (id, practice_id, name, default_interval_months, active, command_id) \
                 VALUES ('rt-zero', ?1, 'Zero', 0, 1, ?2)",
                rusqlite::params![PRAKARI_PRACTICE, &command_id],
            )
            .is_err()
    );
    assert!(
        db.conn()
            .execute(
                "INSERT INTO recall_type (id, practice_id, name, default_interval_months, active, command_id) \
                 VALUES ('rt-high', ?1, 'High', 121, 1, ?2)",
                rusqlite::params![PRAKARI_PRACTICE, &command_id],
            )
            .is_err()
    );
    assert!(
        db.conn()
            .execute(
                "INSERT INTO recall_type (id, practice_id, name, default_interval_months, active, command_id) \
                 VALUES ('rt-bad-active', ?1, 'BadActive', 6, 2, ?2)",
                rusqlite::params![PRAKARI_PRACTICE, &command_id],
            )
            .is_err()
    );
    assert!(
        db.conn()
            .execute(
                "INSERT INTO recall_type (id, practice_id, name, default_interval_months, active, command_id) \
                 VALUES ('rt-dup', ?1, 'Prophy', 6, 1, ?2)",
                rusqlite::params![PRAKARI_PRACTICE, &command_id],
            )
            .is_err()
    );

    assert!(
        db.conn()
            .execute(
                "INSERT INTO recall_type_trigger_code (recall_type_id, procedure_code_id) \
                 VALUES (?1, ?2)",
                rusqlite::params![&prophy_id, PROPHY_CODE_ID],
            )
            .is_err()
    );

    assert!(
        db.conn()
            .execute(
                "INSERT INTO patient_recall \
                 (id, chart_id, recall_type_id, interval_months_override, disabled, disabled_reason, note, command_id) \
                 VALUES ('pr-zero', ?1, ?2, 0, 0, NULL, NULL, ?3)",
                rusqlite::params![&books.chart_id, &prophy_id, &command_id],
            )
            .is_err()
    );
    assert!(
        db.conn()
            .execute(
                "INSERT INTO patient_recall \
                 (id, chart_id, recall_type_id, interval_months_override, disabled, disabled_reason, note, command_id) \
                 VALUES ('pr-high', ?1, ?2, 121, 0, NULL, NULL, ?3)",
                rusqlite::params![&books.chart_id, &prophy_id, &command_id],
            )
            .is_err()
    );
    assert!(
        db.conn()
            .execute(
                "INSERT INTO patient_recall \
                 (id, chart_id, recall_type_id, interval_months_override, disabled, disabled_reason, note, command_id) \
                 VALUES ('pr-bad-flag', ?1, ?2, 6, 2, NULL, NULL, ?3)",
                rusqlite::params![&books.chart_id, &prophy_id, &command_id],
            )
            .is_err()
    );
    assert!(
        db.conn()
            .execute(
                "INSERT INTO patient_recall \
                 (id, chart_id, recall_type_id, interval_months_override, disabled, disabled_reason, note, command_id) \
                 VALUES ('pr-disabled-no-reason', ?1, ?2, NULL, 1, NULL, NULL, ?3)",
                rusqlite::params![&books.chart_id, &prophy_id, &command_id],
            )
            .is_err()
    );
    assert!(
        db.conn()
            .execute(
                "INSERT INTO patient_recall \
                 (id, chart_id, recall_type_id, interval_months_override, disabled, disabled_reason, note, command_id) \
                 VALUES ('pr-enabled-with-reason', ?1, ?2, NULL, 0, 'Not needed', NULL, ?3)",
                rusqlite::params![&books.chart_id, &prophy_id, &command_id],
            )
            .is_err()
    );
    assert!(
        db.conn()
            .execute(
                "INSERT INTO patient_recall \
                 (id, chart_id, recall_type_id, interval_months_override, disabled, disabled_reason, note, command_id) \
                 VALUES ('pr-blank-reason', ?1, ?2, NULL, 1, '   ', NULL, ?3)",
                rusqlite::params![&books.chart_id, &prophy_id, &command_id],
            )
            .is_err()
    );
    assert!(
        db.conn()
            .execute(
                "INSERT INTO patient_recall \
                 (id, chart_id, recall_type_id, interval_months_override, disabled, disabled_reason, note, command_id) \
                 VALUES ('pr-blank-note', ?1, ?2, NULL, 0, NULL, '   ', ?3)",
                rusqlite::params![&books.chart_id, &prophy_id, &command_id],
            )
            .is_err()
    );

    recall_types::set_patient_recall(
        db,
        &req(PRAKARI_ACTOR, "pr-valid", "pr-valid"),
        &PatientRecallInput {
            chart_id: &books.chart_id,
            recall_type_id: &prophy_id,
            interval_months_override: Some(3),
            disabled: false,
            disabled_reason: None,
            note: Some("Frequent cleaning"),
        },
    )
    .unwrap();
    assert!(
        db.conn()
            .execute(
                "INSERT INTO patient_recall \
                 (id, chart_id, recall_type_id, interval_months_override, disabled, disabled_reason, note, command_id) \
                 VALUES ('pr-dup', ?1, ?2, 6, 0, NULL, NULL, ?3)",
                rusqlite::params![&books.chart_id, &prophy_id, &command_id],
            )
            .is_err()
    );
}

#[test]
fn perio_patient_with_three_month_override_is_due_at_three_months_while_bitewings_tracks_independently()
 {
    let books = books();
    seed_dental_codes(&books);

    let prophy_id = recall_types::create_recall_type(
        &books.db,
        &req(PRAKARI_ACTOR, "rt-prophy", "rt-prophy"),
        &NewRecallType {
            name: "Prophy",
            default_interval_months: 6,
            trigger_code_ids: &[PROPHY_CODE_ID],
        },
    )
    .unwrap();
    let perio_id = recall_types::create_recall_type(
        &books.db,
        &req(PRAKARI_ACTOR, "rt-perio", "rt-perio"),
        &NewRecallType {
            name: "Perio maintenance",
            default_interval_months: 6,
            trigger_code_ids: &[PERIO_CODE_ID],
        },
    )
    .unwrap();
    let bitewings_id = recall_types::create_recall_type(
        &books.db,
        &req(PRAKARI_ACTOR, "rt-bw", "rt-bw"),
        &NewRecallType {
            name: "Bitewings",
            default_interval_months: 12,
            trigger_code_ids: &[BITEWINGS_CODE_ID],
        },
    )
    .unwrap();
    let pano_id = recall_types::create_recall_type(
        &books.db,
        &req(PRAKARI_ACTOR, "rt-pano", "rt-pano"),
        &NewRecallType {
            name: "Panoramic",
            default_interval_months: 60,
            trigger_code_ids: &[PANO_CODE_ID],
        },
    )
    .unwrap();

    recall_types::set_patient_recall(
        &books.db,
        &req(PRAKARI_ACTOR, "perio-3m", "perio-3m"),
        &PatientRecallInput {
            chart_id: &books.chart_id,
            recall_type_id: &perio_id,
            interval_months_override: Some(3),
            disabled: false,
            disabled_reason: None,
            note: Some("Stage III perio maintenance"),
        },
    )
    .unwrap();

    complete_on(
        &books.db,
        "p-perio",
        &books.chart_id,
        PERIO_CODE_ID,
        date("2026-06-01"),
    );
    complete_on(
        &books.db,
        "p-bw",
        &books.chart_id,
        BITEWINGS_CODE_ID,
        date("2025-09-01"),
    );
    complete_on(
        &books.db,
        "p-pano",
        &books.chart_id,
        PANO_CODE_ID,
        date("2025-01-01"),
    );

    let day_before =
        lists::recall_due_by_type(&books.db, &READER, PRAKARI_OFFICE, None, date("2026-08-31"))
            .unwrap();
    assert_eq!(day_before, Vec::new());

    let due_on_sept_first =
        lists::recall_due_by_type(&books.db, &READER, PRAKARI_OFFICE, None, date("2026-09-01"))
            .unwrap();
    assert_eq!(
        due_on_sept_first,
        vec![
            RecallDueByType {
                patient_id: books.patient_id.clone(),
                chart_id: books.chart_id.clone(),
                recall_type_id: bitewings_id.clone(),
                recall_type_name: "Bitewings".to_string(),
                interval_months: 12,
                last_service_date: date("2025-09-01"),
                due_on: date("2026-09-01"),
                has_future_appointment: false,
            },
            RecallDueByType {
                patient_id: books.patient_id.clone(),
                chart_id: books.chart_id.clone(),
                recall_type_id: perio_id.clone(),
                recall_type_name: "Perio maintenance".to_string(),
                interval_months: 3,
                last_service_date: date("2026-06-01"),
                due_on: date("2026-09-01"),
                has_future_appointment: false,
            },
        ]
    );

    let only_perio = lists::recall_due_by_type(
        &books.db,
        &READER,
        PRAKARI_OFFICE,
        Some(&perio_id),
        date("2026-09-01"),
    )
    .unwrap();
    assert_eq!(only_perio.len(), 1);
    assert_eq!(only_perio[0].recall_type_id, perio_id);
    assert_eq!(only_perio[0].interval_months, 3);
    assert_eq!(only_perio[0].due_on, date("2026-09-01"));

    let only_pano_early = lists::recall_due_by_type(
        &books.db,
        &READER,
        PRAKARI_OFFICE,
        Some(&pano_id),
        date("2029-12-31"),
    )
    .unwrap();
    assert!(only_pano_early.is_empty());

    let only_pano_due = lists::recall_due_by_type(
        &books.db,
        &READER,
        PRAKARI_OFFICE,
        Some(&pano_id),
        date("2030-01-01"),
    )
    .unwrap();
    assert_eq!(only_pano_due.len(), 1);
    assert_eq!(only_pano_due[0].due_on, date("2030-01-01"));
    assert_eq!(only_pano_due[0].interval_months, 60);

    let (clamp_patient, clamp_chart) =
        add_patient_at_office(&books, "clamp", "Maren", "Solberg", PRAKARI_OFFICE);
    recall_types::set_patient_recall(
        &books.db,
        &req(PRAKARI_ACTOR, "clamp-3m", "clamp-3m"),
        &PatientRecallInput {
            chart_id: &clamp_chart,
            recall_type_id: &prophy_id,
            interval_months_override: Some(3),
            disabled: false,
            disabled_reason: None,
            note: None,
        },
    )
    .unwrap();
    complete_on(
        &books.db,
        "p-clamp",
        &clamp_chart,
        PROPHY_CODE_ID,
        date("2026-01-31"),
    );

    let before_clamp = lists::recall_due_by_type(
        &books.db,
        &READER,
        PRAKARI_OFFICE,
        Some(&prophy_id),
        date("2026-04-29"),
    )
    .unwrap();
    assert!(before_clamp.is_empty());

    let at_clamp = lists::recall_due_by_type(
        &books.db,
        &READER,
        PRAKARI_OFFICE,
        Some(&prophy_id),
        date("2026-04-30"),
    )
    .unwrap();
    assert_eq!(at_clamp.len(), 1);
    assert_eq!(at_clamp[0].patient_id, clamp_patient);
    assert_eq!(at_clamp[0].due_on, date("2026-04-30"));
}

#[test]
fn disabled_patient_recall_is_excluded_from_due_list_while_other_enabled_types_remain_due() {
    let books = books();
    seed_dental_codes(&books);

    let perio_id = recall_types::create_recall_type(
        &books.db,
        &req(PRAKARI_ACTOR, "rt-perio", "rt-perio"),
        &NewRecallType {
            name: "Perio maintenance",
            default_interval_months: 3,
            trigger_code_ids: &[PERIO_CODE_ID],
        },
    )
    .unwrap();
    let bitewings_id = recall_types::create_recall_type(
        &books.db,
        &req(PRAKARI_ACTOR, "rt-bw", "rt-bw"),
        &NewRecallType {
            name: "Bitewings",
            default_interval_months: 12,
            trigger_code_ids: &[BITEWINGS_CODE_ID],
        },
    )
    .unwrap();

    complete_on(
        &books.db,
        "p-perio",
        &books.chart_id,
        PERIO_CODE_ID,
        date("2026-05-01"),
    );
    complete_on(
        &books.db,
        "p-bw",
        &books.chart_id,
        BITEWINGS_CODE_ID,
        date("2025-05-01"),
    );

    recall_types::set_patient_recall(
        &books.db,
        &req(PRAKARI_ACTOR, "disable-perio", "disable-perio"),
        &PatientRecallInput {
            chart_id: &books.chart_id,
            recall_type_id: &perio_id,
            interval_months_override: None,
            disabled: true,
            disabled_reason: Some("Alternating with external periodontist"),
            note: Some("Review next year"),
        },
    )
    .unwrap();

    let due_while_disabled = recall_types::recall_due_by_type(
        &books.db,
        &READER,
        PRAKARI_OFFICE,
        None,
        date("2026-11-04"),
    )
    .unwrap();
    assert_eq!(due_while_disabled.len(), 1);
    assert_eq!(due_while_disabled[0].recall_type_id, bitewings_id);
    assert_eq!(due_while_disabled[0].recall_type_name, "Bitewings");

    let filtered_disabled = recall_types::recall_due_by_type(
        &books.db,
        &READER,
        PRAKARI_OFFICE,
        Some(&perio_id),
        date("2026-11-04"),
    )
    .unwrap();
    assert!(filtered_disabled.is_empty());

    recall_types::set_patient_recall(
        &books.db,
        &req(PRAKARI_ACTOR, "reenable-perio", "reenable-perio"),
        &PatientRecallInput {
            chart_id: &books.chart_id,
            recall_type_id: &perio_id,
            interval_months_override: Some(3),
            disabled: false,
            disabled_reason: None,
            note: Some("Returned to practice"),
        },
    )
    .unwrap();

    let due_after_reenable = recall_types::recall_due_by_type(
        &books.db,
        &READER,
        PRAKARI_OFFICE,
        None,
        date("2026-11-04"),
    )
    .unwrap();
    assert_eq!(due_after_reenable.len(), 2);
    assert_eq!(due_after_reenable[0].recall_type_id, bitewings_id);
    assert_eq!(due_after_reenable[1].recall_type_id, perio_id);
}

#[test]
fn procedure_entered_in_error_does_not_reset_recall_due_date() {
    let books = books();
    seed_dental_codes(&books);

    let prophy_id = recall_types::create_recall_type(
        &books.db,
        &req(PRAKARI_ACTOR, "rt-prophy", "rt-prophy"),
        &NewRecallType {
            name: "Prophy",
            default_interval_months: 6,
            trigger_code_ids: &[PROPHY_CODE_ID],
        },
    )
    .unwrap();

    complete_on(
        &books.db,
        "p-jan",
        &books.chart_id,
        PROPHY_CODE_ID,
        date("2026-01-15"),
    );
    let erroneous_id = complete_on(
        &books.db,
        "p-sep",
        &books.chart_id,
        PROPHY_CODE_ID,
        date("2026-09-15"),
    );

    let before_eie = recall_types::recall_due_by_type(
        &books.db,
        &READER,
        PRAKARI_OFFICE,
        Some(&prophy_id),
        date("2026-11-04"),
    )
    .unwrap();
    assert!(before_eie.is_empty());

    clinical_corrections::enter_in_error(
        &books.db,
        &req(PRAKARI_ACTOR, "eie-sep", "eie-sep"),
        ClinicalStream::Procedure(&erroneous_id),
        "Posted to wrong patient",
    )
    .unwrap();

    let (_, only_eie_chart) =
        add_patient_at_office(&books, "only-eie", "Devon", "Kowalski", PRAKARI_OFFICE);
    let single_erroneous = complete_on(
        &books.db,
        "p-single",
        &only_eie_chart,
        PROPHY_CODE_ID,
        date("2026-01-10"),
    );
    clinical_corrections::enter_in_error(
        &books.db,
        &req(PRAKARI_ACTOR, "eie-single", "eie-single"),
        ClinicalStream::Procedure(&single_erroneous),
        "Duplicate entry",
    )
    .unwrap();

    let after_eie = recall_types::recall_due_by_type(
        &books.db,
        &READER,
        PRAKARI_OFFICE,
        Some(&prophy_id),
        date("2026-11-04"),
    )
    .unwrap();
    assert_eq!(
        after_eie,
        vec![RecallDueByType {
            patient_id: books.patient_id.clone(),
            chart_id: books.chart_id.clone(),
            recall_type_id: prophy_id,
            recall_type_name: "Prophy".to_string(),
            interval_months: 6,
            last_service_date: date("2026-01-15"),
            due_on: date("2026-07-15"),
            has_future_appointment: false,
        }]
    );
}

#[test]
fn future_appointment_trigger_replacement_inactive_type_and_per_patient_read_audit_are_enforced() {
    let books = books();
    seed_dental_codes(&books);
    seed_booking_resources(&books);

    let (second_patient_id, second_chart_id) =
        add_patient_at_office(&books, "second", "Tessa", "Alvarez", PRAKARI_OFFICE);

    let prophy_id = recall_types::create_recall_type(
        &books.db,
        &req(PRAKARI_ACTOR, "rt-prophy", "rt-prophy"),
        &NewRecallType {
            name: "Prophy",
            default_interval_months: 6,
            trigger_code_ids: &[PROPHY_CODE_ID],
        },
    )
    .unwrap();

    complete_on(
        &books.db,
        "p-1",
        &books.chart_id,
        PROPHY_CODE_ID,
        date("2026-01-10"),
    );
    complete_on(
        &books.db,
        "p-2",
        &second_chart_id,
        PROPHY_CODE_ID,
        date("2026-02-10"),
    );

    let range = LocalRange {
        starts_local: Some("2026-11-10T09:00:00"),
        ends_local: Some("2026-11-10T09:50:00"),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    let booked = schedule::book_appointment(
        &books.db,
        &req(PRAKARI_ACTOR, "book-future", "book-future"),
        &NewAppointment {
            patient_id: &second_patient_id,
            office_id: PRAKARI_OFFICE,
            visit: range,
            operatory: Some(ResourceSegment {
                resource_id: OPERATORY,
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
    .unwrap();

    let due = recall_types::recall_due_by_type(
        &books.db,
        &READER,
        PRAKARI_OFFICE,
        None,
        date("2026-11-04"),
    )
    .unwrap();
    assert_eq!(due.len(), 2);
    assert_eq!(due[0].patient_id, books.patient_id);
    assert!(!due[0].has_future_appointment);
    assert_eq!(due[1].patient_id, second_patient_id);
    assert!(due[1].has_future_appointment);

    let audited_patients: BTreeSet<String> = books
        .db
        .conn()
        .prepare(
            "SELECT patient_id FROM audit_event \
             WHERE action = 'recall_due_by_type' AND outcome = 'success' \
               AND patient_id IS NOT NULL",
        )
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        audited_patients,
        BTreeSet::from([books.patient_id.clone(), second_patient_id.clone()])
    );

    schedule::cancel_appointment(
        &books.db,
        &req(PRAKARI_ACTOR, "cancel-future", "cancel-future"),
        &booked.appointment_id,
    )
    .unwrap();
    let due_after_cancel = recall_types::recall_due_by_type(
        &books.db,
        &READER,
        PRAKARI_OFFICE,
        None,
        date("2026-11-04"),
    )
    .unwrap();
    assert!(!due_after_cancel[1].has_future_appointment);

    recall_types::set_recall_type_triggers(
        &books.db,
        &req(PRAKARI_ACTOR, "swap-triggers", "swap-triggers"),
        &prophy_id,
        &[CHILD_PROPHY_CODE_ID],
    )
    .unwrap();
    let after_swap = recall_types::recall_due_by_type(
        &books.db,
        &READER,
        PRAKARI_OFFICE,
        None,
        date("2026-11-04"),
    )
    .unwrap();
    assert!(after_swap.is_empty());

    complete_on(
        &books.db,
        "p-child",
        &second_chart_id,
        CHILD_PROPHY_CODE_ID,
        date("2026-02-15"),
    );
    let with_child_trigger = recall_types::recall_due_by_type(
        &books.db,
        &READER,
        PRAKARI_OFFICE,
        None,
        date("2026-11-04"),
    )
    .unwrap();
    assert_eq!(with_child_trigger.len(), 1);
    assert_eq!(with_child_trigger[0].patient_id, second_patient_id);

    recall_types::set_recall_type_active(
        &books.db,
        &req(PRAKARI_ACTOR, "deactivate", "deactivate"),
        &prophy_id,
        false,
    )
    .unwrap();
    assert!(
        recall_types::recall_due_by_type(
            &books.db,
            &READER,
            PRAKARI_OFFICE,
            None,
            date("2026-11-04"),
        )
        .unwrap()
        .is_empty()
    );
    assert!(
        recall_types::recall_due_by_type(
            &books.db,
            &READER,
            PRAKARI_OFFICE,
            Some(&prophy_id),
            date("2026-11-04"),
        )
        .unwrap()
        .is_empty()
    );
}

#[test]
fn catalog_commands_require_practice_wide_setup_catalog_enforce_refusals_and_are_idempotent() {
    let books = books();
    seed_dental_codes(&books);
    insert_prakari_chicago_office(&books.db);

    insert_user_with_template(&books.db, "fd-rt", "Front Desk", "fd");
    insert_user(&books.db, "om-scoped", "Office Manager Scoped");
    assign_template(&books.db, "om-scoped", "om", Some(PRAKARI_OFFICE));

    for user_id in ["fd-rt", "om-scoped"] {
        let create_err = recall_types::create_recall_type(
            &books.db,
            &req(user_id, "k-create", "h-create"),
            &NewRecallType {
                name: "Prophy",
                default_interval_months: 6,
                trigger_code_ids: &[PROPHY_CODE_ID],
            },
        );
        assert!(matches!(
            create_err,
            Err(CommandError::Forbidden {
                permission: Permission::SetupCatalog
            })
        ));
        let active_err = recall_types::set_recall_type_active(
            &books.db,
            &req(user_id, "k-active", "h-active"),
            MISSING_ID,
            false,
        );
        assert!(matches!(
            active_err,
            Err(CommandError::Forbidden {
                permission: Permission::SetupCatalog
            })
        ));
        let trig_err = recall_types::set_recall_type_triggers(
            &books.db,
            &req(user_id, "k-trig", "h-trig"),
            MISSING_ID,
            &[PROPHY_CODE_ID],
        );
        assert!(matches!(
            trig_err,
            Err(CommandError::Forbidden {
                permission: Permission::SetupCatalog
            })
        ));
        assert_eq!(
            denied_rows(&books.db, user_id),
            vec![
                (
                    "create_recall_type".to_string(),
                    Some("setup.catalog".to_string())
                ),
                (
                    "set_recall_type_active".to_string(),
                    Some("setup.catalog".to_string())
                ),
                (
                    "set_recall_type_triggers".to_string(),
                    Some("setup.catalog".to_string())
                ),
            ]
        );
    }

    assert!(matches!(
        recall_types::create_recall_type(
            &books.db,
            &req(PRAKARI_ACTOR, "blank-name", "blank-name"),
            &NewRecallType {
                name: "   ",
                default_interval_months: 6,
                trigger_code_ids: &[],
            },
        ),
        Err(CommandError::RecallType(RecallTypeError::NameRequired))
    ));
    assert!(matches!(
        recall_types::create_recall_type(
            &books.db,
            &req(PRAKARI_ACTOR, "bad-int-0", "bad-int-0"),
            &NewRecallType {
                name: "BadZero",
                default_interval_months: 0,
                trigger_code_ids: &[],
            },
        ),
        Err(CommandError::RecallType(
            RecallTypeError::IntervalOutOfRange
        ))
    ));
    assert!(matches!(
        recall_types::create_recall_type(
            &books.db,
            &req(PRAKARI_ACTOR, "bad-int-121", "bad-int-121"),
            &NewRecallType {
                name: "BadHigh",
                default_interval_months: 121,
                trigger_code_ids: &[],
            },
        ),
        Err(CommandError::RecallType(
            RecallTypeError::IntervalOutOfRange
        ))
    ));
    assert!(matches!(
        recall_types::create_recall_type(
            &books.db,
            &req(PRAKARI_ACTOR, "bad-code", "bad-code"),
            &NewRecallType {
                name: "BadCode",
                default_interval_months: 6,
                trigger_code_ids: &[MISSING_ID],
            },
        ),
        Err(CommandError::RecallType(
            RecallTypeError::UnknownProcedureCode
        ))
    ));

    let created_id = recall_types::create_recall_type(
        &books.db,
        &req(PRAKARI_ACTOR, "idem-create", "hash-a"),
        &NewRecallType {
            name: "  Prophy  ",
            default_interval_months: 6,
            trigger_code_ids: &[PROPHY_CODE_ID, PROPHY_CODE_ID],
        },
    )
    .unwrap();
    let replayed_id = recall_types::create_recall_type(
        &books.db,
        &req(PRAKARI_ACTOR, "idem-create", "hash-a"),
        &NewRecallType {
            name: "  Prophy  ",
            default_interval_months: 6,
            trigger_code_ids: &[PROPHY_CODE_ID],
        },
    )
    .unwrap();
    assert_eq!(created_id, replayed_id);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM recall_type"), 1);

    assert!(matches!(
        recall_types::create_recall_type(
            &books.db,
            &req(PRAKARI_ACTOR, "idem-create", "hash-b"),
            &NewRecallType {
                name: "Other",
                default_interval_months: 6,
                trigger_code_ids: &[],
            },
        ),
        Err(CommandError::IdempotencyKeyReused { .. })
    ));
    assert!(matches!(
        recall_types::create_recall_type(
            &books.db,
            &req(PRAKARI_ACTOR, "dup-name", "dup-name"),
            &NewRecallType {
                name: "Prophy",
                default_interval_months: 6,
                trigger_code_ids: &[],
            },
        ),
        Err(CommandError::RecallType(RecallTypeError::DuplicateName))
    ));

    assert!(matches!(
        recall_types::set_recall_type_active(
            &books.db,
            &req(PRAKARI_ACTOR, "unknown-rt-act", "unknown-rt-act"),
            MISSING_ID,
            false,
        ),
        Err(CommandError::RecallType(RecallTypeError::UnknownRecallType))
    ));
    assert!(matches!(
        recall_types::set_recall_type_triggers(
            &books.db,
            &req(PRAKARI_ACTOR, "unknown-rt-trig", "unknown-rt-trig"),
            MISSING_ID,
            &[PROPHY_CODE_ID],
        ),
        Err(CommandError::RecallType(RecallTypeError::UnknownRecallType))
    ));
    assert!(matches!(
        recall_types::set_recall_type_triggers(
            &books.db,
            &req(PRAKARI_ACTOR, "unknown-code-trig", "unknown-code-trig"),
            &created_id,
            &[MISSING_ID],
        ),
        Err(CommandError::RecallType(
            RecallTypeError::UnknownProcedureCode
        ))
    ));
}

#[test]
fn set_patient_recall_enforces_office_scoped_patient_edit_before_lookup_refusals_and_idempotency() {
    let books = books();
    seed_dental_codes(&books);
    insert_prakari_chicago_office(&books.db);

    let (_, chicago_chart_id) =
        add_patient_at_office(&books, "chi", "Hana", "Watanabe", PRAKARI_CHICAGO_OFFICE);

    let prophy_id = recall_types::create_recall_type(
        &books.db,
        &req(PRAKARI_ACTOR, "rt-prophy", "rt-prophy"),
        &NewRecallType {
            name: "Prophy",
            default_interval_months: 6,
            trigger_code_ids: &[PROPHY_CODE_ID],
        },
    )
    .unwrap();

    insert_user_with_template(&books.db, "hyg-no-edit", "Hygienist", "hyg");
    for (key, target_chart) in [
        ("hyg-denver", books.chart_id.as_str()),
        ("hyg-unknown", MISSING_ID),
    ] {
        let err = recall_types::set_patient_recall(
            &books.db,
            &req("hyg-no-edit", key, key),
            &PatientRecallInput {
                chart_id: target_chart,
                recall_type_id: &prophy_id,
                interval_months_override: Some(3),
                disabled: false,
                disabled_reason: None,
                note: None,
            },
        );
        assert!(matches!(
            err,
            Err(CommandError::Forbidden {
                permission: Permission::PatientEdit
            })
        ));
    }
    assert_eq!(
        denied_rows(&books.db, "hyg-no-edit"),
        vec![
            (
                "set_patient_recall".to_string(),
                Some("patient.edit".to_string())
            ),
            (
                "set_patient_recall".to_string(),
                Some("patient.edit".to_string())
            ),
        ]
    );

    insert_user(&books.db, "fd-denver", "Denver Front Desk");
    assign_template(&books.db, "fd-denver", "fd", Some(PRAKARI_OFFICE));

    for (key, target_chart) in [
        ("chi-chart", chicago_chart_id.as_str()),
        ("unknown-chart", MISSING_ID),
    ] {
        let err = recall_types::set_patient_recall(
            &books.db,
            &req("fd-denver", key, key),
            &PatientRecallInput {
                chart_id: target_chart,
                recall_type_id: &prophy_id,
                interval_months_override: Some(4),
                disabled: false,
                disabled_reason: None,
                note: None,
            },
        );
        assert!(matches!(
            err,
            Err(CommandError::Forbidden {
                permission: Permission::PatientEdit
            })
        ));
    }
    assert_eq!(denied_rows(&books.db, "fd-denver").len(), 2);

    let first_id = recall_types::set_patient_recall(
        &books.db,
        &req("fd-denver", "denver-ok", "denver-hash"),
        &PatientRecallInput {
            chart_id: &books.chart_id,
            recall_type_id: &prophy_id,
            interval_months_override: Some(4),
            disabled: false,
            disabled_reason: None,
            note: Some("  High caries risk  "),
        },
    )
    .unwrap();
    let replayed_id = recall_types::set_patient_recall(
        &books.db,
        &req("fd-denver", "denver-ok", "denver-hash"),
        &PatientRecallInput {
            chart_id: &books.chart_id,
            recall_type_id: &prophy_id,
            interval_months_override: Some(4),
            disabled: false,
            disabled_reason: None,
            note: Some("  High caries risk  "),
        },
    )
    .unwrap();
    assert_eq!(first_id, replayed_id);
    let stored_note: Option<String> = books
        .db
        .conn()
        .query_row(
            "SELECT note FROM patient_recall WHERE id = ?1",
            [&first_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored_note, Some("High caries risk".to_string()));

    assert!(matches!(
        recall_types::set_patient_recall(
            &books.db,
            &req("fd-denver", "denver-ok", "other-hash"),
            &PatientRecallInput {
                chart_id: &books.chart_id,
                recall_type_id: &prophy_id,
                interval_months_override: Some(3),
                disabled: false,
                disabled_reason: None,
                note: None,
            },
        ),
        Err(CommandError::IdempotencyKeyReused { .. })
    ));

    assert!(matches!(
        recall_types::set_patient_recall(
            &books.db,
            &req(PRAKARI_ACTOR, "unknown-chart-all", "unknown-chart-all"),
            &PatientRecallInput {
                chart_id: MISSING_ID,
                recall_type_id: &prophy_id,
                interval_months_override: None,
                disabled: false,
                disabled_reason: None,
                note: None,
            },
        ),
        Err(CommandError::RecallType(RecallTypeError::UnknownChart))
    ));
    assert!(matches!(
        recall_types::set_patient_recall(
            &books.db,
            &req(PRAKARI_ACTOR, "unknown-rt-pr", "unknown-rt-pr"),
            &PatientRecallInput {
                chart_id: &books.chart_id,
                recall_type_id: MISSING_ID,
                interval_months_override: None,
                disabled: false,
                disabled_reason: None,
                note: None,
            },
        ),
        Err(CommandError::RecallType(RecallTypeError::UnknownRecallType))
    ));
    assert!(matches!(
        recall_types::set_patient_recall(
            &books.db,
            &req(PRAKARI_ACTOR, "dis-no-reason", "dis-no-reason"),
            &PatientRecallInput {
                chart_id: &books.chart_id,
                recall_type_id: &prophy_id,
                interval_months_override: None,
                disabled: true,
                disabled_reason: Some("   "),
                note: None,
            },
        ),
        Err(CommandError::RecallType(
            RecallTypeError::DisabledReasonRequired
        ))
    ));
    assert!(matches!(
        recall_types::set_patient_recall(
            &books.db,
            &req(PRAKARI_ACTOR, "en-with-reason", "en-with-reason"),
            &PatientRecallInput {
                chart_id: &books.chart_id,
                recall_type_id: &prophy_id,
                interval_months_override: None,
                disabled: false,
                disabled_reason: Some("Should not be set"),
                note: None,
            },
        ),
        Err(CommandError::RecallType(
            RecallTypeError::DisabledReasonNotAllowed
        ))
    ));
    assert!(matches!(
        recall_types::set_patient_recall(
            &books.db,
            &req(PRAKARI_ACTOR, "bad-override", "bad-override"),
            &PatientRecallInput {
                chart_id: &books.chart_id,
                recall_type_id: &prophy_id,
                interval_months_override: Some(121),
                disabled: false,
                disabled_reason: None,
                note: None,
            },
        ),
        Err(CommandError::RecallType(
            RecallTypeError::IntervalOutOfRange
        ))
    ));
}

#[test]
fn recall_due_by_type_enforces_office_scoped_schedule_view_before_lookup_and_scopes_to_office() {
    let books = books();
    seed_dental_codes(&books);
    insert_prakari_chicago_office(&books.db);

    let (chicago_patient_id, chicago_chart_id) =
        add_patient_at_office(&books, "chi", "Hana", "Watanabe", PRAKARI_CHICAGO_OFFICE);

    let prophy_id = recall_types::create_recall_type(
        &books.db,
        &req(PRAKARI_ACTOR, "rt-prophy", "rt-prophy"),
        &NewRecallType {
            name: "Prophy",
            default_interval_months: 6,
            trigger_code_ids: &[PROPHY_CODE_ID],
        },
    )
    .unwrap();

    complete_on(
        &books.db,
        "p-denver",
        &books.chart_id,
        PROPHY_CODE_ID,
        date("2026-01-10"),
    );
    complete_on(
        &books.db,
        "p-chi",
        &chicago_chart_id,
        PROPHY_CODE_ID,
        date("2026-01-10"),
    );

    insert_user_with_template(&books.db, "acc-no-sched", "Outside Accountant", "acc");
    for office_id in [PRAKARI_OFFICE, MISSING_ID] {
        let err = recall_types::recall_due_by_type(
            &books.db,
            &Reader {
                user_id: "acc-no-sched",
            },
            office_id,
            None,
            date("2026-11-04"),
        );
        assert!(matches!(
            err,
            Err(CommandError::Forbidden {
                permission: Permission::ScheduleView
            })
        ));
    }
    assert_eq!(
        denied_rows(&books.db, "acc-no-sched"),
        vec![
            (
                "recall_due_by_type".to_string(),
                Some("schedule.view".to_string())
            ),
            (
                "recall_due_by_type".to_string(),
                Some("schedule.view".to_string())
            ),
        ]
    );

    insert_user(&books.db, "fd-denver", "Denver Front Desk");
    assign_template(&books.db, "fd-denver", "fd", Some(PRAKARI_OFFICE));
    let denver_reader = Reader {
        user_id: "fd-denver",
    };

    let denver_rows = recall_types::recall_due_by_type(
        &books.db,
        &denver_reader,
        PRAKARI_OFFICE,
        Some(&prophy_id),
        date("2026-11-04"),
    )
    .unwrap();
    assert_eq!(denver_rows.len(), 1);
    assert_eq!(denver_rows[0].patient_id, books.patient_id);

    for forbidden_office in [PRAKARI_CHICAGO_OFFICE, MISSING_ID] {
        let err = recall_types::recall_due_by_type(
            &books.db,
            &denver_reader,
            forbidden_office,
            None,
            date("2026-11-04"),
        );
        assert!(matches!(
            err,
            Err(CommandError::Forbidden {
                permission: Permission::ScheduleView
            })
        ));
    }
    assert_eq!(denied_rows(&books.db, "fd-denver").len(), 2);

    let chicago_rows = recall_types::recall_due_by_type(
        &books.db,
        &READER,
        PRAKARI_CHICAGO_OFFICE,
        Some(&prophy_id),
        date("2026-11-04"),
    )
    .unwrap();
    assert_eq!(chicago_rows.len(), 1);
    assert_eq!(chicago_rows[0].patient_id, chicago_patient_id);

    assert!(matches!(
        recall_types::recall_due_by_type(&books.db, &READER, MISSING_ID, None, date("2026-11-04"),),
        Err(CommandError::RecallType(RecallTypeError::UnknownOffice))
    ));
    assert!(matches!(
        recall_types::recall_due_by_type(
            &books.db,
            &READER,
            PRAKARI_OFFICE,
            Some(MISSING_ID),
            date("2026-11-04"),
        ),
        Err(CommandError::RecallType(RecallTypeError::UnknownRecallType))
    ));
}

#[test]
fn deceased_patient_is_excluded_from_recall_due_by_type_while_living_patient_remains() {
    let books = books();
    seed_dental_codes(&books);

    let prophy_id = recall_types::create_recall_type(
        &books.db,
        &request("dec-prophy", "dec-prophy"),
        &NewRecallType {
            name: "Prophy",
            default_interval_months: 6,
            trigger_code_ids: &[PROPHY_CODE_ID],
        },
    )
    .unwrap();

    let (living_patient_id, living_chart_id) =
        add_patient_at_office(&books, "living-pat", "Nora", "Chen", PRAKARI_OFFICE);

    complete_on(
        &books.db,
        "dec-proc-1",
        &books.chart_id,
        PROPHY_CODE_ID,
        date("2026-01-15"),
    );
    complete_on(
        &books.db,
        "dec-proc-2",
        &living_chart_id,
        PROPHY_CODE_ID,
        date("2026-01-15"),
    );

    let before = recall_types::recall_due_by_type(
        &books.db,
        &READER,
        PRAKARI_OFFICE,
        Some(&prophy_id),
        date("2026-11-04"),
    )
    .unwrap();
    let before_ids: BTreeSet<&str> = before.iter().map(|row| row.patient_id.as_str()).collect();
    assert_eq!(
        before_ids,
        BTreeSet::from([books.patient_id.as_str(), living_patient_id.as_str()])
    );

    patients::record_person_deceased(
        &books.db,
        &request("dec-mark", "dec-mark"),
        &books.person_id,
        date("2026-10-01"),
    )
    .unwrap();

    for filter in [None, Some(prophy_id.as_str())] {
        let after = recall_types::recall_due_by_type(
            &books.db,
            &READER,
            PRAKARI_OFFICE,
            filter,
            date("2026-11-04"),
        )
        .unwrap();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].patient_id, living_patient_id);
        assert_eq!(after[0].chart_id, living_chart_id);
        assert_eq!(after[0].recall_type_id, prophy_id);
    }
}
