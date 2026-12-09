use crate::common::{self, *};
use chrono::NaiveDate;
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::db::Db;
use prakari::lists::RecallKind;
use prakari::local_time::ZoneError;
use prakari::patients::{
    self, NewPatient, NewPerson, NewResponsibleParty, PatientRecallPlan, PeopleTextQuery,
    PersonDetails, PersonError, PersonHit, PersonMatch, PersonQuery, ProviderOfRecord, RecallPlan,
    Sex,
};
use prakari::permissions::Permission;
use prakari::registration::{
    self, DuplicateCandidate, NewRegistration, Registered, Registrant, RegistrationError,
    RegistrationView, ResponsibleView,
};

fn rows(db: &Db, table: &str) -> i64 {
    db.conn()
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .unwrap()
}

fn request<'a>(idempotency_key: &'a str, request_hash: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id: PRAKARI_ACTOR,
        idempotency_key,
        request_hash,
    }
}

fn patient_db() -> Db {
    let db = prakari_db();
    prakari_fixture(&db);
    insert_prakari_actor(&db);
    db
}

fn ada() -> NewPerson<'static> {
    NewPerson {
        first_name: "Ada",
        last_name: "Lovelace",
        birth_date: NaiveDate::from_ymd_opt(1990, 12, 10),
        mobile_phone: None,
        email: None,
    }
}

fn person(db: &Db) -> String {
    patients::create_person(db, &request("person-key", "person-hash"), &ada()).unwrap()
}

fn new_patient(person_id: &str) -> NewPatient<'_> {
    NewPatient {
        person_id,
        practice_id: PRAKARI_PRACTICE,
        home_office_id: PRAKARI_OFFICE,
    }
}

fn patient(db: &Db) -> String {
    let person_id = person(db);
    patients::create_patient(
        db,
        &request("patient-key", "patient-hash"),
        &new_patient(&person_id),
    )
    .unwrap()
}

fn insert_chart(
    db: &Db,
    id: &str,
    patient_id: &str,
    name: Option<&str>,
    role: &str,
) -> rusqlite::Result<usize> {
    db.conn().execute(
        "INSERT INTO chart (id, patient_id, name, role, document_folder) VALUES (?1, ?2, ?3, ?4, ?1)",
        rusqlite::params![id, patient_id, name, role],
    )
}

fn constraint_message(outcome: rusqlite::Result<usize>) -> String {
    outcome.unwrap_err().to_string()
}

fn block_chart_inserts(db: &Db) {
    db.conn()
        .execute_batch(
            "CREATE TRIGGER chart_insert_refused BEFORE INSERT ON chart \
             BEGIN SELECT RAISE(ABORT, 'chart insert refused'); END;",
        )
        .unwrap();
}

#[test]
fn create_person_stores_the_name_and_birth_date_under_one_command() {
    let db = patient_db();
    let person_id = person(&db);
    let stored: (String, String, Option<String>, String) = db
        .conn()
        .query_row(
            "SELECT first_name, last_name, birth_date, record_state FROM person WHERE id = ?1",
            [&person_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(
        stored,
        (
            "Ada".to_string(),
            "Lovelace".to_string(),
            Some("1990-12-10".to_string()),
            "active".to_string()
        )
    );
    let operation: String = db
        .conn()
        .query_row(
            "SELECT operation FROM command WHERE result = ?1",
            [&person_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(operation, "create_person");
}

#[test]
fn create_person_without_a_birth_date_stores_null() {
    let db = patient_db();
    let person_id = patients::create_person(
        &db,
        &request("key-1", "hash-1"),
        &NewPerson {
            birth_date: None,
            ..ada()
        },
    )
    .unwrap();
    let birth_date: Option<String> = db
        .conn()
        .query_row(
            "SELECT birth_date FROM person WHERE id = ?1",
            [&person_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(birth_date, None);
}

#[test]
fn create_patient_inserts_exactly_one_office_chart_for_the_patient() {
    let db = patient_db();
    let patient_id = patient(&db);
    let charts: Vec<(String, Option<String>, String, String)> = db
        .conn()
        .prepare(
            "SELECT role, name, record_state, document_folder FROM chart WHERE patient_id = ?1",
        )
        .unwrap()
        .query_map([&patient_id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(charts.len(), 1);
    let (role, name, record_state, document_folder) = &charts[0];
    assert_eq!(role, "office");
    assert_eq!(name, &None);
    assert_eq!(record_state, "active");
    assert!(!document_folder.is_empty());
}

#[test]
fn create_patient_stores_the_person_practice_and_home_office_it_was_given() {
    let db = patient_db();
    let person_id = person(&db);
    let patient_id = patients::create_patient(
        &db,
        &request("patient-key", "patient-hash"),
        &new_patient(&person_id),
    )
    .unwrap();
    let stored: (String, String, String, String) = db
        .conn()
        .query_row(
            "SELECT person_id, practice_id, home_office_id, record_state FROM patient WHERE id = ?1",
            [&patient_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(
        stored,
        (
            person_id,
            PRAKARI_PRACTICE.to_string(),
            PRAKARI_OFFICE.to_string(),
            "active".to_string()
        )
    );
}

#[test]
fn a_failed_office_chart_insert_rolls_back_the_patient_and_its_command() {
    let db = patient_db();
    let person_id = person(&db);
    block_chart_inserts(&db);
    let outcome = patients::create_patient(
        &db,
        &request("patient-key", "patient-hash"),
        &new_patient(&person_id),
    );
    assert!(matches!(outcome, Err(CommandError::Database(_))));
    assert_eq!(rows(&db, "patient"), 0);
    assert_eq!(rows(&db, "chart"), 0);
    let patient_commands: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM command WHERE operation = 'create_patient'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(patient_commands, 0);
    let successes: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event WHERE outcome = 'success' AND action = 'create_patient'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(successes, 0);
}

#[test]
fn a_failed_create_patient_audits_the_failure_without_a_patient() {
    let db = patient_db();
    let person_id = person(&db);
    block_chart_inserts(&db);
    patients::create_patient(
        &db,
        &request("patient-key", "patient-hash"),
        &new_patient(&person_id),
    )
    .unwrap_err();
    let failure: (String, String, Option<String>, Option<String>) = db
        .conn()
        .query_row(
            "SELECT action, outcome, patient_id, command_id FROM audit_event WHERE outcome <> 'success'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(
        failure,
        (
            "create_patient".to_string(),
            "failed".to_string(),
            None,
            None
        )
    );
}

#[test]
fn create_patient_refuses_a_home_office_from_another_database() {
    let db = patient_db();
    let other_practice = "01JA0000000000000000000040";
    let other_db = prakari_db();
    prakari_fixture_for_practice(&other_db, other_practice);
    insert_prakari_office(
        &other_db,
        "01JA0000000000000000000041",
        other_practice,
        PRAKARI_BUILDING,
    );
    let person_id = person(&db);
    let outcome = patients::create_patient(
        &db,
        &request("patient-key", "patient-hash"),
        &NewPatient {
            home_office_id: "01JA0000000000000000000041",
            ..new_patient(&person_id)
        },
    );
    assert!(matches!(outcome, Err(CommandError::Database(_))));
    assert_eq!(rows(&db, "patient"), 0);
    assert_eq!(rows(&db, "chart"), 0);
}

#[test]
fn a_second_office_chart_for_the_same_patient_violates_chart_one_office_role() {
    let db = patient_db();
    let patient_id = patient(&db);
    let message = constraint_message(insert_chart(
        &db,
        "01JA0000000000000000000050",
        &patient_id,
        None,
        "office",
    ));
    assert!(message.contains("UNIQUE"), "{message}");
    assert!(message.contains("chart.patient_id"), "{message}");
    assert_eq!(rows(&db, "chart"), 1);
}

#[test]
fn a_patient_may_have_any_number_of_named_imported_charts_beside_the_office_chart() {
    let db = patient_db();
    let patient_id = patient(&db);
    insert_chart(
        &db,
        "01JA0000000000000000000051",
        &patient_id,
        Some("Old Practice"),
        "imported",
    )
    .unwrap();
    insert_chart(
        &db,
        "01JA0000000000000000000052",
        &patient_id,
        Some("Another Practice"),
        "imported",
    )
    .unwrap();
    assert_eq!(rows(&db, "chart"), 3);
}

#[test]
fn an_imported_chart_without_a_name_violates_the_name_check() {
    let db = patient_db();
    let patient_id = patient(&db);
    let message = constraint_message(insert_chart(
        &db,
        "01JA0000000000000000000053",
        &patient_id,
        None,
        "imported",
    ));
    assert!(message.contains("CHECK"), "{message}");
    assert_eq!(rows(&db, "chart"), 1);
}

#[test]
fn an_office_chart_that_stores_a_name_violates_the_name_check() {
    let db = patient_db();
    let person_id = person(&db);
    db.conn()
        .execute(
            "INSERT INTO patient (id, person_id, practice_id, home_office_id) VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![
                "01JA0000000000000000000060",
                person_id,
                PRAKARI_PRACTICE,
                PRAKARI_OFFICE
            ],
        )
        .unwrap();
    let message = constraint_message(insert_chart(
        &db,
        "01JA0000000000000000000054",
        "01JA0000000000000000000060",
        Some("Main Street Dental"),
        "office",
    ));
    assert!(message.contains("CHECK"), "{message}");
    assert_eq!(rows(&db, "chart"), 0);
}

#[test]
fn create_patient_writes_exactly_one_success_audit_event_in_its_transaction() {
    let db = patient_db();
    let patient_id = patient(&db);
    let command_id: String = db
        .conn()
        .query_row(
            "SELECT id FROM command WHERE operation = 'create_patient'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(rows(&db, "audit_event"), 1);
    let audit: (
        String,
        String,
        String,
        String,
        Option<String>,
        Option<String>,
        String,
    ) = db
        .conn()
        .query_row(
            "SELECT occurred_at, user_id, action, target_table, patient_id, command_id, outcome \
             FROM audit_event",
            [],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(
        audit,
        (
            "2026-11-04T02:00:00.000Z".to_string(),
            PRAKARI_ACTOR.to_string(),
            "create_patient".to_string(),
            "patient".to_string(),
            Some(patient_id.clone()),
            Some(command_id),
            "success".to_string()
        )
    );
    let target_id: String = db
        .conn()
        .query_row("SELECT target_id FROM audit_event", [], |row| row.get(0))
        .unwrap();
    assert_eq!(target_id, patient_id);
}

#[test]
fn repeating_create_patient_with_the_same_key_and_hash_adds_no_patient_chart_or_audit_event() {
    let db = patient_db();
    let person_id = person(&db);
    let first = patients::create_patient(
        &db,
        &request("patient-key", "patient-hash"),
        &new_patient(&person_id),
    )
    .unwrap();
    let repeated = patients::create_patient(
        &db,
        &request("patient-key", "patient-hash"),
        &new_patient(&person_id),
    )
    .unwrap();
    assert_eq!(repeated, first);
    assert_eq!(rows(&db, "patient"), 1);
    assert_eq!(rows(&db, "chart"), 1);
    assert_eq!(rows(&db, "audit_event"), 1);
}

#[test]
fn audit_events_cannot_name_a_patient_that_does_not_exist() {
    let db = patient_db();
    let outcome = db.conn().execute(
        "INSERT INTO audit_event (id, position, occurred_at, user_id, action, target_table, target_id, patient_id, outcome) \
         VALUES (?2, (SELECT COALESCE(MAX(position), 0) + 1 FROM audit_event), '2026-11-04T02:00:00.000Z', ?1, 'read', 'patient', 'x', '01JA0000000000000000000099', 'success')",
        [PRAKARI_ACTOR, &prakari::ids::new_ulid(&db).unwrap()],
    );
    assert!(constraint_message(outcome).contains("FOREIGN KEY"));
}

#[test]
fn audit_events_without_a_patient_still_insert() {
    let db = patient_db();
    db.conn()
        .execute(
            "INSERT INTO audit_event (id, position, occurred_at, user_id, action, target_table, target_id, outcome) \
             VALUES (?2, (SELECT COALESCE(MAX(position), 0) + 1 FROM audit_event), '2026-11-04T02:00:00.000Z', ?1, 'read', 'office', 'x', 'success')",
            [PRAKARI_ACTOR, &prakari::ids::new_ulid(&db).unwrap()],
        )
        .unwrap();
    assert_eq!(rows(&db, "audit_event"), 1);
}

const IMMUTABLE_AUDIT: &str = "01JA00000000000000000000A1";
const IMMUTABLE_AUDIT_COMMAND: &str = "01JA00000000000000000000C1";

type StoredAudit = (
    String,
    i64,
    String,
    String,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    String,
    Option<String>,
);

fn expected_audit(patient_id: &str) -> StoredAudit {
    (
        IMMUTABLE_AUDIT.to_string(),
        9001,
        "2026-11-04T03:15:27.000Z".to_string(),
        PRAKARI_ACTOR.to_string(),
        "fixture_read".to_string(),
        "office".to_string(),
        "target-fixture-9".to_string(),
        Some(patient_id.to_string()),
        Some(IMMUTABLE_AUDIT_COMMAND.to_string()),
        "success".to_string(),
        Some("chart.view".to_string()),
    )
}

fn insert_populated_audit(db: &Db, patient_id: &str) {
    db.conn()
        .execute(
            "INSERT INTO command \
             (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
             VALUES (?1, ?2, 'fixture_note', 'audit-immutability', 'hash', 'stored', \
                     '2026-11-04T03:15:27.000Z')",
            [IMMUTABLE_AUDIT_COMMAND, PRAKARI_ACTOR],
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO audit_event \
             (id, position, occurred_at, user_id, action, target_table, target_id, \
              patient_id, command_id, outcome, permission) \
             VALUES (?1, 9001, '2026-11-04T03:15:27.000Z', ?2, 'fixture_read', 'office', \
                     'target-fixture-9', ?3, ?4, 'success', 'chart.view')",
            rusqlite::params![
                IMMUTABLE_AUDIT,
                PRAKARI_ACTOR,
                patient_id,
                IMMUTABLE_AUDIT_COMMAND
            ],
        )
        .unwrap();
}

fn stored_audit(db: &Db, id: &str) -> StoredAudit {
    db.conn()
        .query_row(
            "SELECT id, position, occurred_at, user_id, action, target_table, target_id, \
                    patient_id, command_id, outcome, permission \
             FROM audit_event WHERE id = ?1",
            [id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                    row.get(7)?,
                    row.get(8)?,
                    row.get(9)?,
                    row.get(10)?,
                ))
            },
        )
        .unwrap()
}

#[test]
fn updating_an_audit_event_is_refused_and_every_column_stays() {
    let db = patient_db();
    let patient_id = patient(&db);
    insert_populated_audit(&db, &patient_id);
    let expected = expected_audit(&patient_id);
    assert_eq!(stored_audit(&db, IMMUTABLE_AUDIT), expected);
    let outcome = db.conn().execute(
        "UPDATE audit_event SET action = 'fixture_edited' WHERE id = ?1",
        [IMMUTABLE_AUDIT],
    );
    assert_eq!(constraint_message(outcome), "audit event is immutable");
    assert_eq!(stored_audit(&db, IMMUTABLE_AUDIT), expected);
}

#[test]
fn deleting_an_audit_event_is_refused_and_the_row_stays() {
    let db = patient_db();
    let patient_id = patient(&db);
    insert_populated_audit(&db, &patient_id);
    let expected = expected_audit(&patient_id);
    assert_eq!(stored_audit(&db, IMMUTABLE_AUDIT), expected);
    let outcome = db
        .conn()
        .execute("DELETE FROM audit_event WHERE id = ?1", [IMMUTABLE_AUDIT]);
    assert_eq!(constraint_message(outcome), "audit event is immutable");
    assert_eq!(stored_audit(&db, IMMUTABLE_AUDIT), expected);
    assert_eq!(
        rows_where(
            &db,
            "SELECT COUNT(*) FROM audit_event WHERE id = ?1",
            IMMUTABLE_AUDIT
        ),
        1
    );
}

fn rows_where(db: &Db, sql: &str, id: &str) -> i64 {
    db.conn().query_row(sql, [id], |row| row.get(0)).unwrap()
}

fn date(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).unwrap()
}

fn guarantor(db: &Db) -> String {
    patients::create_person(
        db,
        &request("guarantor-key", "guarantor-hash"),
        &NewPerson {
            first_name: "Charles",
            last_name: "Babbage",
            birth_date: NaiveDate::from_ymd_opt(1960, 3, 4),
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap()
}

fn set_party(
    db: &Db,
    key: &str,
    patient_id: &str,
    person_id: &str,
    effective_from: NaiveDate,
) -> Result<String, CommandError> {
    patients::set_responsible_party(
        db,
        &request(key, key),
        &NewResponsibleParty {
            patient_id,
            person_id,
            effective_from,
        },
    )
}

fn party_rows(db: &Db, patient_id: &str) -> Vec<(String, String, Option<String>)> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT person_id, effective_from, effective_to FROM responsible_party \
             WHERE patient_id = ?1 ORDER BY effective_from",
        )
        .unwrap();
    statement
        .query_map([patient_id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn insert_closed_party(db: &Db, patient_id: &str, person_id: &str, from: &str, to: &str) {
    db.conn()
        .execute(
            "INSERT INTO responsible_party (id, patient_id, person_id, effective_from, effective_to) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![format!("closed-{from}"), patient_id, person_id, from, to],
        )
        .unwrap();
}

fn commands_of(db: &Db, operation: &str) -> i64 {
    db.conn()
        .query_row(
            "SELECT COUNT(*) FROM command WHERE operation = ?1",
            [operation],
            |row| row.get(0),
        )
        .unwrap()
}

fn audit_rows(
    db: &Db,
    outcome: &str,
    action: &str,
) -> Vec<(Option<String>, Option<String>, String)> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT patient_id, command_id, target_table FROM audit_event \
             WHERE outcome = ?1 AND action = ?2 ORDER BY position",
        )
        .unwrap();
    statement
        .query_map([outcome, action], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn table_row_counts(db: &Db) -> Vec<(String, i64)> {
    let names: Vec<String> = db
        .conn()
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    names
        .into_iter()
        .map(|name| {
            let count = rows(db, &name);
            (name, count)
        })
        .collect()
}

fn count_of<'a>(counts: &'a [(String, i64)], table: &str) -> &'a i64 {
    &counts.iter().find(|(name, _)| name == table).unwrap().1
}

fn query<'a>(
    first_name: &'a str,
    last_name: &'a str,
    birth_date: Option<NaiveDate>,
) -> PersonQuery<'a> {
    PersonQuery {
        first_name,
        last_name,
        birth_date,
    }
}

#[test]
fn set_responsible_party_ends_the_open_row_on_the_day_the_new_row_starts() {
    let db = patient_db();
    let patient_id = patient(&db);
    let first = guarantor(&db);
    let second = person(&db);
    set_party(&db, "party-1", &patient_id, &first, date(2026, 1, 1)).unwrap();
    set_party(&db, "party-2", &patient_id, &second, date(2026, 6, 1)).unwrap();
    assert_eq!(
        party_rows(&db, &patient_id),
        vec![
            (
                first,
                "2026-01-01".to_string(),
                Some("2026-06-01".to_string())
            ),
            (second, "2026-06-01".to_string(), None),
        ]
    );
}

#[test]
fn set_responsible_party_refuses_an_interval_overlapping_a_closed_row() {
    let db = patient_db();
    let patient_id = patient(&db);
    let guarantor_id = guarantor(&db);
    insert_closed_party(&db, &patient_id, &guarantor_id, "2026-01-01", "2026-03-01");
    let outcome = set_party(&db, "party-1", &patient_id, &guarantor_id, date(2026, 2, 1));
    assert!(matches!(outcome, Err(CommandError::Database(_))));
    assert_eq!(party_rows(&db, &patient_id).len(), 1);
    set_party(&db, "party-2", &patient_id, &guarantor_id, date(2026, 3, 1)).unwrap();
    assert_eq!(party_rows(&db, &patient_id).len(), 2);
}

#[test]
fn set_responsible_party_refuses_a_start_on_or_before_the_open_row_start() {
    let db = patient_db();
    let patient_id = patient(&db);
    let guarantor_id = guarantor(&db);
    set_party(&db, "party-1", &patient_id, &guarantor_id, date(2026, 6, 1)).unwrap();
    for (key, start) in [
        ("same-day", date(2026, 6, 1)),
        ("earlier", date(2026, 5, 1)),
    ] {
        let outcome = set_party(&db, key, &patient_id, &guarantor_id, start);
        assert!(matches!(outcome, Err(CommandError::Database(_))), "{key}");
    }
    assert_eq!(
        party_rows(&db, &patient_id),
        vec![(guarantor_id, "2026-06-01".to_string(), None)]
    );
}

#[test]
fn a_failed_overlap_leaves_the_open_row_open_and_no_command_row() {
    let db = patient_db();
    let patient_id = patient(&db);
    let guarantor_id = guarantor(&db);
    set_party(&db, "party-1", &patient_id, &guarantor_id, date(2026, 6, 1)).unwrap();
    let before = party_rows(&db, &patient_id);
    set_party(&db, "party-2", &patient_id, &guarantor_id, date(2026, 6, 1)).unwrap_err();
    assert_eq!(party_rows(&db, &patient_id), before);
    assert_eq!(commands_of(&db, "set_responsible_party"), 1);
    let command_rows: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM command WHERE idempotency_key = 'party-2'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(command_rows, 0);
}

#[test]
fn a_failed_overlap_writes_one_failed_audit_event_naming_the_patient_and_no_command() {
    let db = patient_db();
    let patient_id = patient(&db);
    let guarantor_id = guarantor(&db);
    set_party(&db, "party-1", &patient_id, &guarantor_id, date(2026, 6, 1)).unwrap();
    set_party(&db, "party-2", &patient_id, &guarantor_id, date(2026, 5, 1)).unwrap_err();
    assert_eq!(
        audit_rows(&db, "failed", "set_responsible_party"),
        vec![(Some(patient_id), None, "command".to_string())]
    );
    assert_eq!(audit_rows(&db, "success", "set_responsible_party").len(), 1);
}

#[test]
fn a_failed_set_responsible_party_for_an_unknown_patient_still_audits_the_failure() {
    let db = patient_db();
    let guarantor_id = guarantor(&db);
    let outcome = set_party(
        &db,
        "party-1",
        "01JA0000000000000000000099",
        &guarantor_id,
        date(2026, 6, 1),
    );
    assert!(matches!(outcome, Err(CommandError::Database(_))));
    assert_eq!(
        audit_rows(&db, "failed", "set_responsible_party"),
        vec![(None, None, "command".to_string())]
    );
}

#[test]
fn set_responsible_party_writes_one_success_audit_event_sharing_the_command_id() {
    let db = patient_db();
    let patient_id = patient(&db);
    let guarantor_id = guarantor(&db);
    let party_id = set_party(&db, "party-1", &patient_id, &guarantor_id, date(2026, 1, 1)).unwrap();
    let command_id: String = db
        .conn()
        .query_row(
            "SELECT id FROM command WHERE operation = 'set_responsible_party'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        audit_rows(&db, "success", "set_responsible_party"),
        vec![(
            Some(patient_id),
            Some(command_id),
            "responsible_party".to_string()
        )]
    );
    let target_id: String = db
        .conn()
        .query_row(
            "SELECT target_id FROM audit_event WHERE action = 'set_responsible_party'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(target_id, party_id);
    assert!(audit_rows(&db, "failed", "set_responsible_party").is_empty());
}

#[test]
fn a_refused_success_audit_event_rolls_back_the_responsible_party_and_its_command() {
    let db = patient_db();
    let patient_id = patient(&db);
    let guarantor_id = guarantor(&db);
    db.conn()
        .execute_batch(
            "CREATE TRIGGER success_audit_refused BEFORE INSERT ON audit_event \
             WHEN NEW.outcome = 'success' AND NEW.action = 'set_responsible_party' \
             BEGIN SELECT RAISE(ABORT, 'success audit refused'); END;",
        )
        .unwrap();
    let outcome = set_party(&db, "party-1", &patient_id, &guarantor_id, date(2026, 1, 1));
    assert!(matches!(outcome, Err(CommandError::Database(_))));
    assert!(party_rows(&db, &patient_id).is_empty());
    assert_eq!(commands_of(&db, "set_responsible_party"), 0);
    assert_eq!(audit_rows(&db, "failed", "set_responsible_party").len(), 1);
}

#[test]
fn repeating_set_responsible_party_with_the_same_key_adds_no_row_or_audit_event() {
    let db = patient_db();
    let patient_id = patient(&db);
    let guarantor_id = guarantor(&db);
    let first = set_party(&db, "party-1", &patient_id, &guarantor_id, date(2026, 1, 1)).unwrap();
    let repeated = set_party(&db, "party-1", &patient_id, &guarantor_id, date(2026, 1, 1)).unwrap();
    assert_eq!(repeated, first);
    assert_eq!(party_rows(&db, &patient_id).len(), 1);
    assert_eq!(audit_rows(&db, "success", "set_responsible_party").len(), 1);
}

#[test]
fn a_patient_can_be_their_own_responsible_party() {
    let db = patient_db();
    let patient_id = patient(&db);
    let own_person: String = db
        .conn()
        .query_row(
            "SELECT person_id FROM patient WHERE id = ?1",
            [&patient_id],
            |row| row.get(0),
        )
        .unwrap();
    set_party(&db, "party-1", &patient_id, &own_person, date(2026, 1, 1)).unwrap();
    assert_eq!(party_rows(&db, &patient_id)[0].0, own_person);
}

#[test]
fn search_people_returns_a_guarantor_who_is_not_a_patient() {
    let db = patient_db();
    let patient_id = patient(&db);
    let guarantor_id = guarantor(&db);
    set_party(&db, "party-1", &patient_id, &guarantor_id, date(2026, 1, 1)).unwrap();
    let found = patients::search_people(
        &db,
        &READER,
        &query("Charles", "Babbage", Some(date(1960, 3, 4))),
    )
    .unwrap();
    assert_eq!(
        found,
        vec![PersonMatch {
            person_id: guarantor_id,
            first_name: "Charles".to_string(),
            last_name: "Babbage".to_string(),
            birth_date: Some(date(1960, 3, 4)),
            patient_id: None,
        }]
    );
}

#[test]
fn search_people_returns_a_patient_with_the_patient_id() {
    let db = patient_db();
    let patient_id = patient(&db);
    let found = patients::search_people(
        &db,
        &READER,
        &query("Ada", "Lovelace", Some(date(1990, 12, 10))),
    )
    .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].patient_id, Some(patient_id));
}

#[test]
fn search_people_returns_same_name_and_birth_date_as_candidates_and_merges_nothing() {
    let db = patient_db();
    let first = person(&db);
    let second = patients::create_person(&db, &request("person-2", "person-2"), &ada()).unwrap();
    patients::create_patient(
        &db,
        &request("patient-1", "patient-1"),
        &new_patient(&first),
    )
    .unwrap();
    let before = table_row_counts(&db);
    let found = patients::search_people(
        &db,
        &READER,
        &query("Ada", "Lovelace", Some(date(1990, 12, 10))),
    )
    .unwrap();
    let mut found_ids: Vec<String> = found.iter().map(|m| m.person_id.clone()).collect();
    found_ids.sort();
    let mut expected = vec![first, second];
    expected.sort();
    assert_eq!(found_ids, expected);
    let after = table_row_counts(&db);
    for ((name, count_before), (_, count_after)) in before.iter().zip(&after) {
        if name != "audit_event" {
            assert_eq!(count_before, count_after, "{name}");
        }
    }
    assert!(
        after
            .iter()
            .all(|(name, count)| name != "patient_merge" || *count == 0)
    );
    assert_eq!(*count_of(&after, "person"), 2);
    assert_eq!(*count_of(&after, "patient"), 1);
}

#[test]
fn search_people_matches_names_without_regard_to_case_and_filters_by_birth_date() {
    let db = patient_db();
    person(&db);
    let lowered = patients::search_people(&db, &READER, &query("ada", "LOVELACE", None)).unwrap();
    assert_eq!(lowered.len(), 1);
    let other_birth_date = patients::search_people(
        &db,
        &READER,
        &query("Ada", "Lovelace", Some(date(1991, 12, 10))),
    )
    .unwrap();
    assert!(other_birth_date.is_empty());
    let other_name = patients::search_people(&db, &READER, &query("Ada", "Byron", None)).unwrap();
    assert!(other_name.is_empty());
}

#[test]
fn search_people_hides_persons_entered_in_error() {
    let db = patient_db();
    let person_id = person(&db);
    db.conn()
        .execute(
            "UPDATE person SET record_state = 'entered_in_error' WHERE id = ?1",
            [&person_id],
        )
        .unwrap();
    let found = patients::search_people(&db, &READER, &query("Ada", "Lovelace", None)).unwrap();
    assert!(found.is_empty());
}

#[test]
fn search_people_writes_one_read_audit_event_per_patient_found_and_no_command() {
    let db = patient_db();
    let patient_id = patient(&db);
    guarantor(&db);
    let commands_before = rows(&db, "command");
    patients::search_people(&db, &READER, &query("Ada", "Lovelace", None)).unwrap();
    patients::search_people(&db, &READER, &query("Charles", "Babbage", None)).unwrap();
    assert_eq!(
        audit_rows(&db, "success", "search_people"),
        vec![(Some(patient_id.clone()), None, "person".to_string())]
    );
    let audited_person: String = db
        .conn()
        .query_row(
            "SELECT target_id FROM audit_event WHERE action = 'search_people'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let patient_person: String = db
        .conn()
        .query_row(
            "SELECT person_id FROM patient WHERE id = ?1",
            [&patient_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(audited_person, patient_person);
    assert_eq!(rows(&db, "command"), commands_before);
}

#[test]
fn search_people_refuses_the_system_user() {
    let db = patient_db();
    let outcome = patients::search_people(
        &db,
        &Reader {
            user_id: prakari::db::SYSTEM_USER_ID,
        },
        &query("Ada", "Lovelace", None),
    );
    assert!(matches!(outcome, Err(CommandError::SystemUser)));
    let unknown = patients::search_people(
        &db,
        &Reader {
            user_id: "01JA0000000000000000000099",
        },
        &query("Ada", "Lovelace", None),
    );
    assert!(matches!(unknown, Err(CommandError::UnknownUser)));
    assert_eq!(rows(&db, "audit_event"), 0);
}

const TECHNICIAN: &str = "01JA0000000000000000000391";

#[test]
fn search_people_without_patient_view_is_forbidden_and_audits_no_match() {
    let db = patient_db();
    patient(&db);
    insert_user_with_template(&db, TECHNICIAN, "Technical Support", "it");
    let before = rows(&db, "audit_event");
    let outcome = patients::search_people(
        &db,
        &Reader {
            user_id: TECHNICIAN,
        },
        &query("Ada", "Lovelace", None),
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::PatientView
        })
    ));
    assert_eq!(rows(&db, "audit_event"), before + 1);
    let denied: (String, String, String, Option<String>, String) = db
        .conn()
        .query_row(
            "SELECT action, target_table, target_id, patient_id, permission FROM audit_event \
             WHERE user_id = ?1 AND outcome = 'denied'",
            [TECHNICIAN],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(
        denied,
        (
            "search_people".to_string(),
            "query".to_string(),
            "search_people".to_string(),
            None,
            "patient.view".to_string()
        )
    );
}

const MAYA_PHONE: &str = "5550142000";
const MAYA_BIRTH: &str = "1991-04-12";
const OVERRIDE_REASON: &str = "Twins, same birthday";
const OVERRIDE_ACTION: &str = "override_duplicate_patient";
const TURNS_EIGHTEEN_TOMORROW_LOCALLY: &str = "2008-11-04";
const TURNS_EIGHTEEN_TODAY_LOCALLY: &str = "2008-11-03";

fn maya() -> NewPerson<'static> {
    NewPerson {
        first_name: "Maya",
        last_name: "Chen",
        birth_date: Some(common::date(MAYA_BIRTH)),
        mobile_phone: Some("(555) 014-2000"),
        email: Some("Maya.Chen@Example.com"),
    }
}

fn registering(person: NewPerson<'_>) -> NewRegistration<'_> {
    NewRegistration {
        registrant: Registrant::New(person),
        home_office_id: PRAKARI_OFFICE,
        responsible_person_id: None,
        duplicate_override: None,
        referral_source_id: None,
        referral_note: None,
        referring_provider_id: None,
        incoming_referral_reason: None,
    }
}

fn register(
    db: &Db,
    key: &str,
    registration: &NewRegistration,
) -> Result<Registered, CommandError> {
    registration::register_patient(db, &request(key, "hash"), registration)
}

fn registered(db: &Db, key: &str, person: NewPerson<'_>) -> Registered {
    register(db, key, &registering(person)).unwrap()
}

fn stranger(first_name: &'static str, last_name: &'static str, birth: &str) -> NewPerson<'static> {
    NewPerson {
        first_name,
        last_name,
        birth_date: Some(common::date(birth)),
        mobile_phone: None,
        email: None,
    }
}

fn audit_count(db: &Db, action: &str, outcome: &str) -> i64 {
    db.conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event WHERE action = ?1 AND outcome = ?2",
            [action, outcome],
            |row| row.get(0),
        )
        .unwrap()
}

fn duplicate_candidates(outcome: Result<Registered, CommandError>) -> Vec<DuplicateCandidate> {
    match outcome {
        Err(CommandError::Registration(RegistrationError::DuplicateCandidates(candidates))) => {
            candidates
        }
        other => panic!("expected duplicate candidates, got {other:?}"),
    }
}

fn open_responsible_person(db: &Db, patient_id: &str) -> (String, String) {
    db.conn()
        .query_row(
            "SELECT person_id, effective_from FROM responsible_party \
             WHERE patient_id = ?1 AND effective_to IS NULL",
            [patient_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
}

fn override_reason_of(db: &Db, patient_id: &str) -> Option<String> {
    db.conn()
        .query_row(
            "SELECT duplicate_override_reason FROM patient WHERE id = ?1",
            [patient_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn table_counts(db: &Db) -> [i64; 4] {
    ["person", "patient", "chart", "responsible_party"].map(|table| rows(db, table))
}

fn contact_of(db: &Db, person_id: &str) -> (Option<String>, Option<String>) {
    db.conn()
        .query_row(
            "SELECT mobile_phone, email FROM person WHERE id = ?1",
            [person_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
}

#[test]
fn create_person_stores_the_mobile_phone_as_digits_and_the_email_as_typed() {
    let db = patient_db();
    let person_id = patients::create_person(&db, &request("person-key", "hash"), &maya()).unwrap();
    assert_eq!(
        contact_of(&db, &person_id),
        (
            Some(MAYA_PHONE.to_string()),
            Some("Maya.Chen@Example.com".to_string())
        )
    );
}

#[test]
fn create_person_with_empty_contact_fields_stores_null() {
    let db = patient_db();
    let person_id = patients::create_person(
        &db,
        &request("person-key", "hash"),
        &NewPerson {
            mobile_phone: Some(" - "),
            email: Some(""),
            ..ada()
        },
    )
    .unwrap();
    assert_eq!(contact_of(&db, &person_id), (None, None));
}

#[test]
fn register_patient_writes_person_patient_office_chart_and_own_responsible_party_in_one_command() {
    let db = patient_db();
    let done = registered(&db, "register", maya());
    let stored: (String, String, Option<String>, String, String) = db
        .conn()
        .query_row(
            "SELECT person.first_name, person.last_name, person.birth_date, \
                    patient.home_office_id, patient.practice_id \
             FROM patient JOIN person ON person.id = patient.person_id WHERE patient.id = ?1",
            [&done.patient_id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(
        stored,
        (
            "Maya".to_string(),
            "Chen".to_string(),
            Some(MAYA_BIRTH.to_string()),
            PRAKARI_OFFICE.to_string(),
            PRAKARI_PRACTICE.to_string()
        )
    );
    assert_eq!(office_chart(&db, &done.patient_id), done.chart_id);
    assert_eq!(table_counts(&db), [1, 1, 1, 1]);
    assert_eq!(
        open_responsible_person(&db, &done.patient_id),
        (done.person_id.clone(), "2026-11-03".to_string())
    );
    let operation: String = db
        .conn()
        .query_row(
            "SELECT operation FROM command WHERE result = ?1",
            [&done.patient_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(operation, "register_patient");
    assert_eq!(audit_count(&db, "register_patient", "success"), 1);
    assert_eq!(override_reason_of(&db, &done.patient_id), None);
}

#[test]
fn register_patient_stores_the_contact_fields_on_the_person() {
    let db = patient_db();
    let done = registered(&db, "register", maya());
    assert_eq!(
        contact_of(&db, &done.person_id),
        (
            Some(MAYA_PHONE.to_string()),
            Some("Maya.Chen@Example.com".to_string())
        )
    );
}

#[test]
fn register_patient_without_a_birth_date_is_refused_and_writes_nothing() {
    let db = patient_db();
    let outcome = register(
        &db,
        "register",
        &registering(NewPerson {
            birth_date: None,
            ..maya()
        }),
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Registration(
            RegistrationError::BirthDateRequired
        ))
    ));
    assert_eq!(table_counts(&db), [0, 0, 0, 0]);
}

#[test]
fn register_patient_for_an_unknown_office_is_refused_and_writes_nothing() {
    let db = patient_db();
    let outcome = register(
        &db,
        "register",
        &NewRegistration {
            home_office_id: "01JA0000000000000000000099",
            ..registering(maya())
        },
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Registration(RegistrationError::Zone(
            ZoneError::UnknownOffice
        )))
    ));
    assert_eq!(table_counts(&db), [0, 0, 0, 0]);
}

#[test]
fn a_failed_office_chart_insert_rolls_back_the_whole_registration() {
    let db = patient_db();
    block_chart_inserts(&db);
    let outcome = register(&db, "register", &registering(maya()));
    assert!(matches!(outcome, Err(CommandError::Database(_))));
    assert_eq!(table_counts(&db), [0, 0, 0, 0]);
    assert_eq!(audit_count(&db, "register_patient", "success"), 0);
}

#[test]
fn repeating_register_patient_with_the_same_key_and_hash_registers_one_patient() {
    let db = patient_db();
    let first = register(&db, "register", &registering(maya())).unwrap();
    let repeated = register(&db, "register", &registering(maya())).unwrap();
    assert_eq!(repeated, first);
    assert_eq!(table_counts(&db), [1, 1, 1, 1]);
}

#[test]
fn register_patient_refuses_the_same_last_name_and_birth_date_with_the_candidates() {
    let db = patient_db();
    let existing = registered(&db, "existing", maya());
    execute(
        &db,
        "INSERT INTO external_identifier (source, entity_type, raw_value, target_id) \
         VALUES ('test', 'chart_number', 'C-1042', ?1)",
        [&existing.patient_id],
    );
    let guarantor = new_person(&db, "guarantor", "Hal");
    execute(
        &db,
        "UPDATE person SET last_name = 'CHEN', birth_date = ?2 WHERE id = ?1",
        [&guarantor, MAYA_BIRTH],
    );
    let before = table_counts(&db);
    let audits_before = rows(&db, "audit_event");
    let candidates = duplicate_candidates(register(
        &db,
        "again",
        &registering(NewPerson {
            first_name: "Maia",
            last_name: "chen",
            mobile_phone: None,
            email: None,
            ..maya()
        }),
    ));
    let mut expected = vec![
        DuplicateCandidate {
            person_id: existing.person_id.clone(),
            patient_id: Some(existing.patient_id.clone()),
            display_name: "Maya Chen".to_string(),
            birth_date: Some(common::date(MAYA_BIRTH)),
            mobile_phone: Some(MAYA_PHONE.to_string()),
            chart_number: Some("C-1042".to_string()),
        },
        DuplicateCandidate {
            person_id: guarantor,
            patient_id: None,
            display_name: "Hal CHEN".to_string(),
            birth_date: Some(common::date(MAYA_BIRTH)),
            mobile_phone: None,
            chart_number: None,
        },
    ];
    expected.sort_by(|left, right| left.person_id.cmp(&right.person_id));
    assert_eq!(candidates, expected);
    assert_eq!(table_counts(&db), before);
    assert_eq!(rows(&db, "audit_event"), audits_before + 1);
    assert_eq!(audit_count(&db, "register_patient", "failed"), 1);
}

#[test]
fn register_patient_refuses_the_same_mobile_phone_under_another_name_and_birth_date() {
    let db = patient_db();
    let existing = registered(&db, "existing", maya());
    let candidates = duplicate_candidates(register(
        &db,
        "again",
        &registering(NewPerson {
            mobile_phone: Some("555.014.2000"),
            ..stranger("Noor", "Abdel", "1975-01-02")
        }),
    ));
    assert_eq!(
        candidates
            .iter()
            .map(|candidate| candidate.person_id.as_str())
            .collect::<Vec<_>>(),
        vec![existing.person_id.as_str()]
    );
    assert_eq!(rows(&db, "patient"), 1);
}

#[test]
fn register_patient_accepts_a_neighbour_who_shares_only_the_last_name_or_only_the_birth_date() {
    let db = patient_db();
    registered(&db, "existing", maya());
    registered(&db, "same-surname", stranger("Li", "Chen", "1980-02-02"));
    registered(&db, "same-birthday", stranger("Li", "Wong", MAYA_BIRTH));
    assert_eq!(rows(&db, "patient"), 3);
}

#[test]
fn register_patient_does_not_match_an_entered_in_error_person() {
    let db = patient_db();
    let existing = registered(&db, "existing", maya());
    execute(
        &db,
        "UPDATE person SET record_state = 'entered_in_error' WHERE id = ?1",
        [&existing.person_id],
    );
    registered(&db, "again", maya());
    assert_eq!(rows(&db, "patient"), 2);
}

#[test]
fn register_patient_with_an_override_reason_creates_the_patient_and_stores_the_reason() {
    let db = patient_db();
    registered(&db, "existing", maya());
    let done = register(
        &db,
        "again",
        &NewRegistration {
            duplicate_override: Some(OVERRIDE_REASON),
            ..registering(maya())
        },
    )
    .unwrap();
    assert_eq!(rows(&db, "patient"), 2);
    assert_eq!(
        override_reason_of(&db, &done.patient_id),
        Some(OVERRIDE_REASON.to_string())
    );
}

#[test]
fn an_overridden_registration_writes_one_override_audit_row_beside_the_registration_row() {
    let db = patient_db();
    registered(&db, "existing", maya());
    let done = register(
        &db,
        "again",
        &NewRegistration {
            duplicate_override: Some(OVERRIDE_REASON),
            ..registering(maya())
        },
    )
    .unwrap();
    assert_eq!(audit_count(&db, OVERRIDE_ACTION, "success"), 1);
    assert_eq!(audit_count(&db, "register_patient", "success"), 2);
    let override_row: (String, String, Option<String>) = db
        .conn()
        .query_row(
            "SELECT target_table, target_id, patient_id FROM audit_event WHERE action = ?1",
            [OVERRIDE_ACTION],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        override_row,
        (
            "patient".to_string(),
            done.patient_id.clone(),
            Some(done.patient_id)
        )
    );
}

#[test]
fn a_blank_override_reason_is_refused_and_writes_nothing() {
    let db = patient_db();
    registered(&db, "existing", maya());
    let before = table_counts(&db);
    let outcome = register(
        &db,
        "again",
        &NewRegistration {
            duplicate_override: Some("   "),
            ..registering(maya())
        },
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Registration(
            RegistrationError::OverrideReasonRequired
        ))
    ));
    assert_eq!(table_counts(&db), before);
    assert_eq!(audit_count(&db, OVERRIDE_ACTION, "success"), 0);
    assert_eq!(audit_count(&db, "register_patient", "failed"), 1);
}

#[test]
fn an_override_with_no_candidates_is_ignored() {
    let db = patient_db();
    let done = register(
        &db,
        "register",
        &NewRegistration {
            duplicate_override: Some(OVERRIDE_REASON),
            ..registering(maya())
        },
    )
    .unwrap();
    assert_eq!(override_reason_of(&db, &done.patient_id), None);
    assert_eq!(audit_count(&db, OVERRIDE_ACTION, "success"), 0);
}

#[test]
fn a_blank_override_with_no_candidates_is_ignored_too() {
    let db = patient_db();
    register(
        &db,
        "register",
        &NewRegistration {
            duplicate_override: Some(""),
            ..registering(maya())
        },
    )
    .unwrap();
    assert_eq!(rows(&db, "patient"), 1);
}

#[test]
fn an_existing_person_becoming_a_patient_runs_no_duplicate_check() {
    let db = patient_db();
    registered(&db, "existing", maya());
    let guarantor = new_person(&db, "guarantor", "Maya");
    execute(
        &db,
        "UPDATE person SET last_name = 'Chen', birth_date = ?2, mobile_phone = ?3 WHERE id = ?1",
        [&guarantor, MAYA_BIRTH, MAYA_PHONE],
    );
    let done = register(
        &db,
        "promote",
        &NewRegistration {
            registrant: Registrant::Existing(&guarantor),
            ..registering(maya())
        },
    )
    .unwrap();
    assert_eq!(done.person_id, guarantor);
    assert_eq!(rows(&db, "patient"), 2);
    assert_eq!(rows(&db, "person"), 2);
    assert_eq!(audit_count(&db, OVERRIDE_ACTION, "success"), 0);
}

#[test]
fn an_existing_person_without_a_birth_date_or_unknown_is_refused() {
    let db = patient_db();
    let guarantor = new_person(&db, "guarantor", "Hal");
    let undated = register(
        &db,
        "undated",
        &NewRegistration {
            registrant: Registrant::Existing(&guarantor),
            ..registering(maya())
        },
    );
    assert!(matches!(
        undated,
        Err(CommandError::Registration(
            RegistrationError::BirthDateRequired
        ))
    ));
    let unknown = register(
        &db,
        "unknown",
        &NewRegistration {
            registrant: Registrant::Existing("01JA0000000000000000000099"),
            ..registering(maya())
        },
    );
    assert!(matches!(
        unknown,
        Err(CommandError::Registration(RegistrationError::UnknownPerson))
    ));
    assert_eq!(rows(&db, "patient"), 0);
}

#[test]
fn a_minor_without_another_responsible_person_is_refused_on_the_home_office_local_day() {
    let db = patient_db();
    let outcome = register(
        &db,
        "child",
        &registering(stranger("Kit", "Chen", TURNS_EIGHTEEN_TOMORROW_LOCALLY)),
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Registration(
            RegistrationError::GuardianRequired
        ))
    ));
    assert_eq!(table_counts(&db), [0, 0, 0, 0]);
    assert_eq!(audit_count(&db, "register_patient", "failed"), 1);
}

#[test]
fn a_patient_who_turns_eighteen_on_the_local_day_registers_as_their_own_responsible_party() {
    let db = patient_db();
    let done = registered(
        &db,
        "adult",
        stranger("Kit", "Chen", TURNS_EIGHTEEN_TODAY_LOCALLY),
    );
    assert_eq!(
        open_responsible_person(&db, &done.patient_id).0,
        done.person_id
    );
}

#[test]
fn a_minor_registers_with_a_guardian_who_becomes_the_open_responsible_party() {
    let db = patient_db();
    let guardian = registered(&db, "guardian", maya());
    let child = register(
        &db,
        "child",
        &NewRegistration {
            responsible_person_id: Some(&guardian.person_id),
            ..registering(stranger("Kit", "Chen", "2017-06-01"))
        },
    )
    .unwrap();
    assert_eq!(
        open_responsible_person(&db, &child.patient_id),
        (guardian.person_id, "2026-11-03".to_string())
    );
}

#[test]
fn a_minor_who_names_themselves_as_responsible_is_still_refused() {
    let db = patient_db();
    let kit = new_person(&db, "kit", "Kit");
    execute(
        &db,
        "UPDATE person SET birth_date = '2017-06-01' WHERE id = ?1",
        [&kit],
    );
    let outcome = register(
        &db,
        "kit",
        &NewRegistration {
            registrant: Registrant::Existing(&kit),
            responsible_person_id: Some(&kit),
            ..registering(maya())
        },
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Registration(
            RegistrationError::GuardianRequired
        ))
    ));
}

#[test]
fn an_adult_can_name_another_responsible_person() {
    let db = patient_db();
    let spouse = registered(&db, "spouse", stranger("Sam", "Rivera", "1985-03-03"));
    let done = register(
        &db,
        "adult",
        &NewRegistration {
            responsible_person_id: Some(&spouse.person_id),
            ..registering(maya())
        },
    )
    .unwrap();
    assert_eq!(
        open_responsible_person(&db, &done.patient_id).0,
        spouse.person_id
    );
}

#[test]
fn an_unknown_responsible_person_is_refused_and_writes_nothing() {
    let db = patient_db();
    let outcome = register(
        &db,
        "adult",
        &NewRegistration {
            responsible_person_id: Some("01JA0000000000000000000099"),
            ..registering(maya())
        },
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Registration(RegistrationError::UnknownPerson))
    ));
    assert_eq!(table_counts(&db), [0, 0, 0, 0]);
}

#[test]
fn register_patient_without_patient_edit_is_denied_with_one_denied_audit_row() {
    let db = patient_db();
    insert_user_with_template(&db, TECHNICIAN, "Technical Support", "it");
    let outcome = registration::register_patient(
        &db,
        &request_by(TECHNICIAN, "register", "hash"),
        &registering(maya()),
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::PatientEdit
        })
    ));
    assert_eq!(audit_count(&db, "register_patient", "denied"), 1);
    assert_eq!(table_counts(&db), [0, 0, 0, 0]);
}

#[test]
fn search_persons_lists_patients_and_non_patients_by_name_with_the_patient_id_or_none() {
    let db = patient_db();
    let patient = registered(&db, "maya", maya());
    let guarantor = new_person(&db, "guarantor", "Mayan");
    let found = patients::search_persons(
        &db,
        &READER,
        &PeopleTextQuery {
            text: " MAYA ",
            limit: 20,
        },
    )
    .unwrap();
    assert_eq!(
        found,
        vec![
            PersonHit {
                person_id: patient.person_id.clone(),
                display_name: "Maya Chen".to_string(),
                birth_date: Some(common::date(MAYA_BIRTH)),
                patient_id: Some(patient.patient_id.clone()),
            },
            PersonHit {
                person_id: guarantor,
                display_name: "Mayan Hopper".to_string(),
                birth_date: None,
                patient_id: None,
            },
        ]
    );
}

#[test]
fn search_persons_with_blank_text_lists_nobody_and_honours_the_limit() {
    let db = patient_db();
    registered(&db, "maya", maya());
    registered(&db, "kai", stranger("Kai", "Chen", "1980-01-01"));
    let blank = patients::search_persons(
        &db,
        &READER,
        &PeopleTextQuery {
            text: "  ",
            limit: 20,
        },
    )
    .unwrap();
    assert!(blank.is_empty());
    let limited = patients::search_persons(
        &db,
        &READER,
        &PeopleTextQuery {
            text: "chen",
            limit: 1,
        },
    )
    .unwrap();
    assert_eq!(limited.len(), 1);
}

#[test]
fn search_persons_writes_one_read_audit_row_per_patient_hit_and_none_for_non_patients() {
    let db = patient_db();
    let patient = registered(&db, "maya", maya());
    new_person(&db, "guarantor", "Mayan");
    let query = PeopleTextQuery {
        text: "maya",
        limit: 20,
    };
    patients::search_persons(&db, &READER, &query).unwrap();
    patients::search_persons(&db, &READER, &query).unwrap();
    assert_eq!(audit_count(&db, "search_persons", "success"), 1);
    let audited: Option<String> = db
        .conn()
        .query_row(
            "SELECT patient_id FROM audit_event WHERE action = 'search_persons'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(audited, Some(patient.patient_id));
}

#[test]
fn search_persons_without_patient_view_is_forbidden_with_one_denied_row() {
    let db = patient_db();
    insert_user_with_template(&db, TECHNICIAN, "Technical Support", "it");
    let outcome = patients::search_persons(
        &db,
        &Reader {
            user_id: TECHNICIAN,
        },
        &PeopleTextQuery {
            text: "maya",
            limit: 20,
        },
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::PatientView
        })
    ));
    assert_eq!(audit_count(&db, "search_persons", "denied"), 1);
}

#[test]
fn search_preserves_alphabetical_substring_order_and_patient_id_tiebreak_under_limit() {
    let db = patient_db();
    registered(&db, "ann-zimmer", stranger("Ann", "Zimmer", "1985-01-01"));
    registered(&db, "anna-young", stranger("Anna", "Young", "1986-01-01"));
    registered(
        &db,
        "joanne-adams",
        stranger("Joanne", "Adams", "1987-01-01"),
    );

    let people_hits = patients::search_matching_people(
        &db,
        &READER,
        &PeopleTextQuery {
            text: "ann",
            limit: 2,
        },
    )
    .unwrap();
    let people_names: Vec<&str> = people_hits
        .iter()
        .map(|hit| hit.display_name.as_str())
        .collect();
    assert_eq!(people_names, vec!["Joanne Adams", "Anna Young"]);

    let person_hits = patients::search_persons(
        &db,
        &READER,
        &PeopleTextQuery {
            text: "ann",
            limit: 2,
        },
    )
    .unwrap();
    let person_names: Vec<&str> = person_hits
        .iter()
        .map(|hit| hit.display_name.as_str())
        .collect();
    assert_eq!(person_names, vec!["Joanne Adams", "Anna Young"]);

    registered(
        &db,
        "maria-garcia-lopez",
        stranger("Maria", "Garcia-Lopez", "1988-01-01"),
    );
    registered(
        &db,
        "mary-ann-smith",
        stranger("Mary Ann", "Smith", "1989-01-01"),
    );

    let compound = patients::search_matching_people(
        &db,
        &READER,
        &PeopleTextQuery {
            text: "lopez",
            limit: 10,
        },
    )
    .unwrap();
    assert_eq!(
        compound
            .iter()
            .map(|hit| hit.display_name.as_str())
            .collect::<Vec<_>>(),
        vec!["Maria Garcia-Lopez"]
    );

    let multi_first = patients::search_matching_people(
        &db,
        &READER,
        &PeopleTextQuery {
            text: "mary ann smi",
            limit: 10,
        },
    )
    .unwrap();
    assert_eq!(
        multi_first
            .iter()
            .map(|hit| hit.display_name.as_str())
            .collect::<Vec<_>>(),
        vec!["Mary Ann Smith"]
    );

    // Same-name tiebreak must follow patient.id even when person.id sorts oppositely.
    for (person_id, patient_id) in [("01PERS_A", "01PAT_Z2"), ("01PERS_B", "01PAT_Z1")] {
        db.conn()
            .execute(
                "INSERT INTO person (id, first_name, last_name, record_state)
                 VALUES (?1, 'Ann', 'Tie', ?2)",
                rusqlite::params![person_id, patients::ACTIVE_RECORD_STATE],
            )
            .unwrap();
        db.conn()
            .execute(
                "INSERT INTO patient (id, person_id, practice_id, home_office_id, record_state)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                rusqlite::params![
                    patient_id,
                    person_id,
                    PRAKARI_PRACTICE,
                    PRAKARI_OFFICE,
                    patients::ACTIVE_RECORD_STATE,
                ],
            )
            .unwrap();
    }
    let tied = patients::search_matching_people(
        &db,
        &READER,
        &PeopleTextQuery {
            text: "tie",
            limit: 1,
        },
    )
    .unwrap();
    assert_eq!(tied.len(), 1);
    assert_eq!(tied[0].patient_id, "01PAT_Z1");

    // Mid-word chart-number substring still matches and participates in alphabetical order.
    db.conn()
        .execute(
            "INSERT INTO external_identifier (source, entity_type, raw_value, target_id)
             VALUES ('legacy', 'chart_number', 'CH-DUP-77', '01PAT_Z1')",
            [],
        )
        .unwrap();
    let by_mid_chart = patients::search_matching_people(
        &db,
        &READER,
        &PeopleTextQuery {
            text: "dup-77",
            limit: 10,
        },
    )
    .unwrap();
    assert_eq!(by_mid_chart.len(), 1);
    assert_eq!(by_mid_chart[0].patient_id, "01PAT_Z1");
}

#[test]
fn registration_view_shows_demographics_self_as_responsible_party_and_one_read_audit_row() {
    let db = patient_db();
    let done = registered(&db, "maya", maya());
    let view = registration::registration_view(&db, &READER, &done.patient_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        view,
        RegistrationView {
            patient_id: done.patient_id.clone(),
            person_id: done.person_id.clone(),
            display_name: "Maya Chen".to_string(),
            birth_date: Some(common::date(MAYA_BIRTH)),
            mobile_phone: Some(MAYA_PHONE.to_string()),
            email: Some("Maya.Chen@Example.com".to_string()),
            chart_number: None,
            home_office_id: PRAKARI_OFFICE.to_string(),
            preferred_name: None,
            sex: None,
            language: None,
            interpreter_needed: false,
            provider_of_record: None,
            responsible_party: Some(ResponsibleView {
                person_id: done.person_id,
                display_name: "Maya Chen".to_string(),
                mobile_phone: Some(MAYA_PHONE.to_string()),
                is_self: true,
                is_guardian: false,
            }),
            coverage: Vec::new(),
            recall_plan: PatientRecallPlan {
                interval_months: None,
                kind: RecallKind::Prophy,
                from: None,
            },
            referral: None,
            incoming_referrals: Vec::new(),
            outreach_stop: None,
            communication_preference: None,
            marketing_consent: None,
            allowed_actions: vec![patients::PatientRecordAction::Merge],
            merged_into: None,
        }
    );
    let audit: (String, String, Option<String>) = db
        .conn()
        .query_row(
            "SELECT target_table, target_id, patient_id FROM audit_event \
             WHERE action = 'registration_view' AND outcome = 'success'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        audit,
        (
            "patient".to_string(),
            done.patient_id.clone(),
            Some(done.patient_id)
        )
    );
}

#[test]
fn registration_view_marks_the_responsible_party_of_a_minor_as_guardian_and_not_of_an_adult() {
    let db = patient_db();
    let guardian = registered(&db, "guardian", maya());
    let child = register(
        &db,
        "child",
        &NewRegistration {
            responsible_person_id: Some(&guardian.person_id),
            ..registering(stranger("Kit", "Chen", "2017-06-01"))
        },
    )
    .unwrap();
    let adult = register(
        &db,
        "adult",
        &NewRegistration {
            responsible_person_id: Some(&guardian.person_id),
            ..registering(stranger("Sam", "Rivera", "1985-03-03"))
        },
    )
    .unwrap();
    let flags = |patient_id: &str| {
        let party = registration::registration_view(&db, &READER, patient_id)
            .unwrap()
            .unwrap()
            .responsible_party
            .unwrap();
        (party.is_self, party.is_guardian)
    };
    assert_eq!(flags(&child.patient_id), (false, true));
    assert_eq!(flags(&adult.patient_id), (false, false));
}

#[test]
fn registration_view_of_an_unknown_patient_is_none_and_audits_nothing() {
    let db = patient_db();
    let before = rows(&db, "audit_event");
    let view = registration::registration_view(&db, &READER, "01JA0000000000000000000099").unwrap();
    assert_eq!(view, None);
    assert_eq!(rows(&db, "audit_event"), before);
}

#[test]
fn registration_view_without_patient_view_is_forbidden_with_one_denied_row_naming_the_patient() {
    let db = patient_db();
    let done = registered(&db, "maya", maya());
    insert_user_with_template(&db, TECHNICIAN, "Technical Support", "it");
    let outcome = registration::registration_view(
        &db,
        &Reader {
            user_id: TECHNICIAN,
        },
        &done.patient_id,
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::PatientView
        })
    ));
    let denied: (String, Option<String>) = db
        .conn()
        .query_row(
            "SELECT target_id, patient_id FROM audit_event \
             WHERE action = 'registration_view' AND outcome = 'denied'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(denied, (done.patient_id.clone(), Some(done.patient_id)));
}

#[test]
fn registering_an_existing_patient_by_person_id_is_refused_and_writes_only_a_failed_audit_row() {
    let db = patient_db();
    let done = registered(&db, "existing", maya());
    let before = table_counts(&db);
    let audits_before = rows(&db, "audit_event");
    let outcome = register(
        &db,
        "again",
        &NewRegistration {
            registrant: Registrant::Existing(&done.person_id),
            ..registering(maya())
        },
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Registration(
            RegistrationError::AlreadyAPatient
        ))
    ));
    assert_eq!(table_counts(&db), before);
    assert_eq!(rows(&db, "audit_event"), audits_before + 1);
    assert_eq!(audit_count(&db, "register_patient", "failed"), 1);
}

#[test]
fn the_database_refuses_a_second_patient_row_for_one_person() {
    let db = patient_db();
    let done = registered(&db, "existing", maya());
    let second = db.conn().execute(
        "INSERT INTO patient (id, person_id, practice_id, home_office_id) VALUES (?1, ?2, ?3, ?4)",
        [
            "01JA0000000000000000000098",
            &done.person_id,
            PRAKARI_PRACTICE,
            PRAKARI_OFFICE,
        ],
    );
    assert!(constraint_message(second).contains("UNIQUE"));
}

const CHECK_MESSAGE: &str = "CHECK constraint failed";
const LEFT_PROVIDER: &str = "01JA0000000000000000000093";

struct PersonColumns {
    preferred_name: Option<String>,
    sex: Option<String>,
    language: Option<String>,
    interpreter_needed: i64,
}

fn person_columns(db: &Db, patient_id: &str) -> PersonColumns {
    db.conn()
        .query_row(
            "SELECT person.preferred_name, person.sex, person.language, person.interpreter_needed \
             FROM person JOIN patient ON patient.person_id = person.id WHERE patient.id = ?1",
            [patient_id],
            |row| {
                Ok(PersonColumns {
                    preferred_name: row.get(0)?,
                    sex: row.get(1)?,
                    language: row.get(2)?,
                    interpreter_needed: row.get(3)?,
                })
            },
        )
        .unwrap()
}

fn blank_details(patient_id: &str) -> PersonDetails<'_> {
    PersonDetails {
        patient_id,
        preferred_name: None,
        sex: None,
        language: None,
        interpreter_needed: false,
    }
}

fn set_details(db: &Db, key: &str, details: &PersonDetails) -> Result<String, CommandError> {
    patients::set_person_details(db, &request(key, key), details)
}

fn person_refusal(outcome: Result<String, CommandError>) -> PersonError {
    match outcome {
        Err(CommandError::Person(refusal)) => refusal,
        other => panic!("expected a person refusal, got {other:?}"),
    }
}

fn set_provider(
    db: &Db,
    key: &str,
    patient_id: &str,
    provider_id: Option<&str>,
) -> Result<String, CommandError> {
    patients::set_provider_of_record(db, &request(key, key), patient_id, provider_id)
}

fn provider_of_record_id(db: &Db, patient_id: &str) -> Option<String> {
    db.conn()
        .query_row(
            "SELECT provider_of_record_id FROM patient WHERE id = ?1",
            [patient_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn practice_provider(db: &Db) {
    insert_prakari_provider(db, PRAKARI_PROVIDER);
    execute(
        db,
        "INSERT INTO provider (id, practice_id, name, terminated_on) \
         VALUES (?1, ?2, 'Dr. Departed', '2025-12-31')",
        [LEFT_PROVIDER, PRAKARI_PRACTICE],
    );
}

#[test]
fn set_person_details_stores_all_four_columns() {
    let db = patient_db();
    let patient_id = patient(&db);
    set_details(
        &db,
        "details",
        &PersonDetails {
            patient_id: &patient_id,
            preferred_name: Some("Countess"),
            sex: Some(Sex::Female),
            language: Some("hmn"),
            interpreter_needed: true,
        },
    )
    .unwrap();
    let stored = person_columns(&db, &patient_id);
    assert_eq!(stored.preferred_name.as_deref(), Some("Countess"));
    assert_eq!(stored.sex.as_deref(), Some("female"));
    assert_eq!(stored.language.as_deref(), Some("hmn"));
    assert_eq!(stored.interpreter_needed, 1);
}

#[test]
fn every_sex_is_stored_as_its_own_word() {
    let db = patient_db();
    let patient_id = patient(&db);
    for (sex, word) in [
        (Sex::Male, "male"),
        (Sex::Other, "other"),
        (Sex::Female, "female"),
    ] {
        set_details(
            &db,
            word,
            &PersonDetails {
                sex: Some(sex),
                ..blank_details(&patient_id)
            },
        )
        .unwrap();
        assert_eq!(person_columns(&db, &patient_id).sex.as_deref(), Some(word));
    }
}

#[test]
fn an_interpreter_with_no_language_is_refused_and_nothing_changes() {
    let db = patient_db();
    let patient_id = patient(&db);
    set_details(
        &db,
        "before",
        &PersonDetails {
            preferred_name: Some("Countess"),
            sex: Some(Sex::Other),
            language: Some("fr"),
            ..blank_details(&patient_id)
        },
    )
    .unwrap();
    for (key, language) in [("missing", None), ("empty", Some(""))] {
        let outcome = set_details(
            &db,
            key,
            &PersonDetails {
                preferred_name: Some("Changed"),
                language,
                interpreter_needed: true,
                ..blank_details(&patient_id)
            },
        );
        assert!(matches!(
            person_refusal(outcome),
            PersonError::InterpreterNeedsLanguage
        ));
    }
    let stored = person_columns(&db, &patient_id);
    assert_eq!(stored.preferred_name.as_deref(), Some("Countess"));
    assert_eq!(stored.sex.as_deref(), Some("other"));
    assert_eq!(stored.language.as_deref(), Some("fr"));
    assert_eq!(stored.interpreter_needed, 0);
    assert_eq!(commands_of(&db, "set_person_details"), 1);
}

#[test]
fn the_database_refuses_an_interpreter_with_no_language() {
    let db = patient_db();
    let patient_id = patient(&db);
    let outcome = db.conn().execute(
        "UPDATE person SET interpreter_needed = 1, language = NULL \
         WHERE id = (SELECT person_id FROM patient WHERE id = ?1)",
        [&patient_id],
    );
    assert!(constraint_message(outcome).contains(CHECK_MESSAGE));
}

#[test]
fn the_database_refuses_a_language_that_is_not_a_lowercase_code() {
    let db = patient_db();
    let patient_id = patient(&db);
    for language in ["ES", "Spanish", "e", "e1", ""] {
        let outcome = db.conn().execute(
            "UPDATE person SET language = ?2 \
             WHERE id = (SELECT person_id FROM patient WHERE id = ?1)",
            [patient_id.as_str(), language],
        );
        assert!(
            constraint_message(outcome).contains(CHECK_MESSAGE),
            "{language}"
        );
    }
}

#[test]
fn the_database_refuses_an_unknown_sex_and_an_empty_preferred_name() {
    let db = patient_db();
    let patient_id = patient(&db);
    for (column, value) in [("sex", "unknown"), ("preferred_name", "")] {
        let outcome = db.conn().execute(
            &format!(
                "UPDATE person SET {column} = ?2 \
                 WHERE id = (SELECT person_id FROM patient WHERE id = ?1)"
            ),
            [patient_id.as_str(), value],
        );
        assert!(
            constraint_message(outcome).contains(CHECK_MESSAGE),
            "{column}"
        );
    }
}

#[test]
fn a_language_must_be_a_two_or_three_letter_lowercase_code() {
    let db = patient_db();
    let patient_id = patient(&db);
    for language in ["ES", "Spanish", "spanish", "e", "e1", "es-MX", "spa1"] {
        let outcome = set_details(
            &db,
            language,
            &PersonDetails {
                language: Some(language),
                ..blank_details(&patient_id)
            },
        );
        assert!(
            matches!(person_refusal(outcome), PersonError::LanguageCodeInvalid),
            "{language}"
        );
    }
    assert_eq!(person_columns(&db, &patient_id).language, None);
    for language in ["es", "hmn"] {
        set_details(
            &db,
            language,
            &PersonDetails {
                language: Some(language),
                ..blank_details(&patient_id)
            },
        )
        .unwrap();
        assert_eq!(
            person_columns(&db, &patient_id).language.as_deref(),
            Some(language)
        );
    }
}

#[test]
fn an_invalid_language_is_reported_before_the_missing_language_of_an_interpreter() {
    let db = patient_db();
    let patient_id = patient(&db);
    let outcome = set_details(
        &db,
        "both",
        &PersonDetails {
            language: Some("ES"),
            interpreter_needed: true,
            ..blank_details(&patient_id)
        },
    );
    assert!(matches!(
        person_refusal(outcome),
        PersonError::LanguageCodeInvalid
    ));
}

#[test]
fn a_preferred_name_equal_to_the_first_name_is_stored_as_null() {
    let db = patient_db();
    let patient_id = patient(&db);
    for typed in ["Ada", "ada", "ADA"] {
        set_details(
            &db,
            typed,
            &PersonDetails {
                preferred_name: Some(typed),
                ..blank_details(&patient_id)
            },
        )
        .unwrap();
        assert_eq!(
            person_columns(&db, &patient_id).preferred_name,
            None,
            "{typed}"
        );
    }
    set_details(
        &db,
        "different",
        &PersonDetails {
            preferred_name: Some("Adie"),
            ..blank_details(&patient_id)
        },
    )
    .unwrap();
    assert_eq!(
        person_columns(&db, &patient_id).preferred_name.as_deref(),
        Some("Adie")
    );
}

#[test]
fn a_preferred_name_is_trimmed_before_it_is_stored_blanked_or_compared_with_the_first_name() {
    let db = patient_db();
    let patient_id = patient(&db);
    for (typed, stored) in [
        (" Adie ", Some("Adie")),
        ("  ", None),
        (" Ada ", None),
        ("\t", None),
    ] {
        set_details(
            &db,
            typed,
            &PersonDetails {
                preferred_name: Some(typed),
                ..blank_details(&patient_id)
            },
        )
        .unwrap();
        assert_eq!(
            person_columns(&db, &patient_id).preferred_name.as_deref(),
            stored,
            "{typed:?}"
        );
    }
}

#[test]
fn the_database_refuses_a_whitespace_only_preferred_name() {
    let db = patient_db();
    let patient_id = patient(&db);
    let outcome = db.conn().execute(
        "UPDATE person SET preferred_name = '  ' \
         WHERE id = (SELECT person_id FROM patient WHERE id = ?1)",
        [&patient_id],
    );
    assert!(constraint_message(outcome).contains(CHECK_MESSAGE));
}

#[test]
fn setting_details_replaces_all_four_columns_so_a_missing_value_clears_it() {
    let db = patient_db();
    let patient_id = patient(&db);
    set_details(
        &db,
        "full",
        &PersonDetails {
            patient_id: &patient_id,
            preferred_name: Some("Countess"),
            sex: Some(Sex::Female),
            language: Some("fr"),
            interpreter_needed: true,
        },
    )
    .unwrap();
    set_details(
        &db,
        "name-only",
        &PersonDetails {
            preferred_name: Some("Dima"),
            ..blank_details(&patient_id)
        },
    )
    .unwrap();
    let stored = person_columns(&db, &patient_id);
    assert_eq!(stored.preferred_name.as_deref(), Some("Dima"));
    assert_eq!(stored.sex, None);
    assert_eq!(stored.language, None);
    assert_eq!(stored.interpreter_needed, 0);
}

#[test]
fn an_empty_preferred_name_or_language_clears_the_column() {
    let db = patient_db();
    let patient_id = patient(&db);
    set_details(
        &db,
        "full",
        &PersonDetails {
            preferred_name: Some("Countess"),
            language: Some("fr"),
            ..blank_details(&patient_id)
        },
    )
    .unwrap();
    set_details(
        &db,
        "empty",
        &PersonDetails {
            preferred_name: Some(""),
            language: Some(""),
            ..blank_details(&patient_id)
        },
    )
    .unwrap();
    let stored = person_columns(&db, &patient_id);
    assert_eq!(stored.preferred_name, None);
    assert_eq!(stored.language, None);
}

#[test]
fn set_person_details_audits_the_person_with_the_patient() {
    let db = patient_db();
    let patient_id = patient(&db);
    let person_id: String = db
        .conn()
        .query_row(
            "SELECT person_id FROM patient WHERE id = ?1",
            [&patient_id],
            |row| row.get(0),
        )
        .unwrap();
    let returned = set_details(&db, "details", &blank_details(&patient_id)).unwrap();
    assert_eq!(returned, person_id);
    let command_id: String = db
        .conn()
        .query_row(
            "SELECT id FROM command WHERE operation = 'set_person_details'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        audit_rows(&db, "success", "set_person_details"),
        vec![(Some(patient_id), Some(command_id), "person".to_string())]
    );
    let target_id: String = db
        .conn()
        .query_row(
            "SELECT target_id FROM audit_event WHERE action = 'set_person_details'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(target_id, person_id);
}

#[test]
fn a_refused_set_person_details_audits_the_failure_with_the_patient() {
    let db = patient_db();
    let patient_id = patient(&db);
    set_details(
        &db,
        "refused",
        &PersonDetails {
            interpreter_needed: true,
            ..blank_details(&patient_id)
        },
    )
    .unwrap_err();
    assert_eq!(
        audit_rows(&db, "failed", "set_person_details"),
        vec![(Some(patient_id), None, "command".to_string())]
    );
    assert!(audit_rows(&db, "success", "set_person_details").is_empty());
}

#[test]
fn set_person_details_for_an_unknown_patient_is_refused() {
    let db = patient_db();
    let outcome = set_details(&db, "unknown", &blank_details("01JA0000000000000000000099"));
    assert!(matches!(
        person_refusal(outcome),
        PersonError::UnknownPatient
    ));
}

#[test]
fn set_person_details_for_a_patient_entered_in_error_is_refused_and_changes_nothing() {
    let db = patient_db();
    let patient_id = patient(&db);
    execute(
        &db,
        "UPDATE patient SET record_state = 'entered_in_error' WHERE id = ?1",
        [&patient_id],
    );
    let outcome = set_details(
        &db,
        "erroneous",
        &PersonDetails {
            preferred_name: Some("Countess"),
            ..blank_details(&patient_id)
        },
    );
    assert!(matches!(
        person_refusal(outcome),
        PersonError::PatientNotActive
    ));
    assert_eq!(person_columns(&db, &patient_id).preferred_name, None);
}

#[test]
fn repeating_set_person_details_with_the_same_key_adds_no_audit_event() {
    let db = patient_db();
    let patient_id = patient(&db);
    let first = set_details(&db, "same", &blank_details(&patient_id)).unwrap();
    let repeated = set_details(&db, "same", &blank_details(&patient_id)).unwrap();
    assert_eq!(repeated, first);
    assert_eq!(audit_rows(&db, "success", "set_person_details").len(), 1);
}

#[test]
fn set_provider_of_record_stores_the_provider_and_null_clears_it() {
    let db = patient_db();
    let patient_id = patient(&db);
    practice_provider(&db);
    set_provider(&db, "set", &patient_id, Some(PRAKARI_PROVIDER)).unwrap();
    assert_eq!(
        provider_of_record_id(&db, &patient_id).as_deref(),
        Some(PRAKARI_PROVIDER)
    );
    set_provider(&db, "clear", &patient_id, None).unwrap();
    assert_eq!(provider_of_record_id(&db, &patient_id), None);
}

#[test]
fn a_terminated_provider_cannot_become_the_provider_of_record() {
    let db = patient_db();
    let patient_id = patient(&db);
    practice_provider(&db);
    set_provider(&db, "set", &patient_id, Some(PRAKARI_PROVIDER)).unwrap();
    let outcome = set_provider(&db, "left", &patient_id, Some(LEFT_PROVIDER));
    assert!(matches!(
        person_refusal(outcome),
        PersonError::ProviderTerminated
    ));
    assert_eq!(
        provider_of_record_id(&db, &patient_id).as_deref(),
        Some(PRAKARI_PROVIDER)
    );
}

#[test]
fn an_unknown_provider_is_not_in_the_practice() {
    let db = patient_db();
    let patient_id = patient(&db);
    practice_provider(&db);
    let outcome = set_provider(
        &db,
        "nobody",
        &patient_id,
        Some("01JA0000000000000000000099"),
    );
    assert!(matches!(
        person_refusal(outcome),
        PersonError::ProviderNotInPractice
    ));
    assert_eq!(provider_of_record_id(&db, &patient_id), None);
}

#[test]
fn set_provider_of_record_audits_the_patient_and_refuses_a_patient_entered_in_error() {
    let db = patient_db();
    let patient_id = patient(&db);
    practice_provider(&db);
    let returned = set_provider(&db, "set", &patient_id, Some(PRAKARI_PROVIDER)).unwrap();
    assert_eq!(returned, patient_id);
    let command_id: String = db
        .conn()
        .query_row(
            "SELECT id FROM command WHERE operation = 'set_provider_of_record'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        audit_rows(&db, "success", "set_provider_of_record"),
        vec![(
            Some(patient_id.clone()),
            Some(command_id),
            "patient".to_string()
        )]
    );
    execute(
        &db,
        "UPDATE patient SET record_state = 'entered_in_error' WHERE id = ?1",
        [&patient_id],
    );
    let outcome = set_provider(&db, "late", &patient_id, None);
    assert!(matches!(
        person_refusal(outcome),
        PersonError::PatientNotActive
    ));
    assert_eq!(
        provider_of_record_id(&db, &patient_id).as_deref(),
        Some(PRAKARI_PROVIDER)
    );
}

struct RecallColumns {
    interval_months: Option<i64>,
    kind: String,
    from: Option<String>,
}

fn recall_columns(db: &Db, patient_id: &str) -> RecallColumns {
    db.conn()
        .query_row(
            "SELECT recall_interval_months, recall_kind, recall_from FROM patient WHERE id = ?1",
            [patient_id],
            |row| {
                Ok(RecallColumns {
                    interval_months: row.get(0)?,
                    kind: row.get(1)?,
                    from: row.get(2)?,
                })
            },
        )
        .unwrap()
}

fn plan<'a>(
    patient_id: &'a str,
    interval_months: Option<u32>,
    kind: RecallKind,
    restart: bool,
) -> RecallPlan<'a> {
    RecallPlan {
        patient_id,
        interval_months,
        kind,
        restart,
    }
}

fn set_plan(db: &Db, key: &str, plan: &RecallPlan) -> Result<String, CommandError> {
    patients::set_recall_plan(db, &request(key, key), plan)
}

#[test]
fn set_provider_of_record_for_an_unknown_patient_is_refused() {
    let db = patient_db();
    practice_provider(&db);
    let outcome = set_provider(&db, "unknown", "01JA0000000000000000000099", None);
    assert!(matches!(
        person_refusal(outcome),
        PersonError::UnknownPatient
    ));
}

#[test]
fn set_recall_plan_stores_the_interval_the_kind_the_restart_day_and_one_success_audit_on_the_patient()
 {
    let db = patient_db();
    let patient_id = patient(&db);
    let returned = set_plan(
        &db,
        "plan",
        &plan(&patient_id, Some(3), RecallKind::PerioMaintenance, true),
    )
    .unwrap();
    assert_eq!(returned, patient_id);
    let stored = recall_columns(&db, &patient_id);
    assert_eq!(stored.interval_months, Some(3));
    assert_eq!(stored.kind, "perio_maintenance");
    assert_eq!(stored.from.as_deref(), Some("2026-11-03"));
    let command_id: String = db
        .conn()
        .query_row(
            "SELECT id FROM command WHERE operation = 'set_recall_plan'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        audit_rows(&db, "success", "set_recall_plan"),
        vec![(
            Some(patient_id.clone()),
            Some(command_id),
            "patient".to_string()
        )]
    );
    let view = registration::registration_view(&db, &READER, &patient_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        view.recall_plan,
        PatientRecallPlan {
            interval_months: Some(3),
            kind: RecallKind::PerioMaintenance,
            from: Some(common::date("2026-11-03")),
        }
    );
    set_plan(
        &db,
        "clear",
        &plan(&patient_id, None, RecallKind::Prophy, false),
    )
    .unwrap();
    let cleared = recall_columns(&db, &patient_id);
    assert_eq!(cleared.interval_months, None);
    assert_eq!(cleared.kind, "prophy");
    assert_eq!(cleared.from.as_deref(), Some("2026-11-03"));
    let view = registration::registration_view(&db, &READER, &patient_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        view.recall_plan,
        PatientRecallPlan {
            interval_months: None,
            kind: RecallKind::Prophy,
            from: Some(common::date("2026-11-03")),
        }
    );
    assert_eq!(audit_rows(&db, "success", "set_recall_plan").len(), 2);
    assert_eq!(commands_of(&db, "set_recall_plan"), 2);
}

#[test]
fn set_recall_plan_accepts_1_and_60_months_and_refuses_0_and_61_without_writing() {
    let db = patient_db();
    let patient_id = patient(&db);
    set_plan(
        &db,
        "one",
        &plan(&patient_id, Some(1), RecallKind::Prophy, false),
    )
    .unwrap();
    assert_eq!(recall_columns(&db, &patient_id).interval_months, Some(1));
    set_plan(
        &db,
        "sixty",
        &plan(&patient_id, Some(60), RecallKind::Prophy, false),
    )
    .unwrap();
    assert_eq!(recall_columns(&db, &patient_id).interval_months, Some(60));
    let zero = set_plan(
        &db,
        "zero",
        &plan(&patient_id, Some(0), RecallKind::PerioMaintenance, true),
    );
    assert!(matches!(
        person_refusal(zero),
        PersonError::RecallIntervalInvalid
    ));
    let sixty_one = set_plan(
        &db,
        "sixty-one",
        &plan(&patient_id, Some(61), RecallKind::PerioMaintenance, true),
    );
    assert!(matches!(
        person_refusal(sixty_one),
        PersonError::RecallIntervalInvalid
    ));
    let stored = recall_columns(&db, &patient_id);
    assert_eq!(stored.interval_months, Some(60));
    assert_eq!(stored.kind, "prophy");
    assert_eq!(stored.from, None);
    assert_eq!(commands_of(&db, "set_recall_plan"), 2);
    assert_eq!(audit_rows(&db, "success", "set_recall_plan").len(), 2);
}

#[test]
fn set_recall_plan_refuses_a_patient_entered_in_error_and_an_unknown_patient_and_writes_nothing() {
    let db = patient_db();
    let patient_id = patient(&db);
    set_plan(
        &db,
        "plan",
        &plan(&patient_id, Some(4), RecallKind::Prophy, true),
    )
    .unwrap();
    let before = recall_columns(&db, &patient_id);
    assert_eq!(before.interval_months, Some(4));
    assert_eq!(before.kind, "prophy");
    assert_eq!(before.from.as_deref(), Some("2026-11-03"));
    execute(
        &db,
        "UPDATE patient SET record_state = 'entered_in_error' WHERE id = ?1",
        [&patient_id],
    );
    let inactive = set_plan(
        &db,
        "late",
        &plan(&patient_id, Some(12), RecallKind::PerioMaintenance, false),
    );
    assert!(matches!(
        person_refusal(inactive),
        PersonError::PatientNotActive
    ));
    let inactive_and_invalid = set_plan(
        &db,
        "late-zero",
        &plan(&patient_id, Some(0), RecallKind::PerioMaintenance, false),
    );
    assert!(matches!(
        person_refusal(inactive_and_invalid),
        PersonError::PatientNotActive
    ));
    let stored = recall_columns(&db, &patient_id);
    assert_eq!(stored.interval_months, Some(4));
    assert_eq!(stored.kind, "prophy");
    assert_eq!(stored.from.as_deref(), Some("2026-11-03"));
    let unknown = set_plan(
        &db,
        "missing",
        &plan(
            "01JA0000000000000000000099",
            Some(0),
            RecallKind::PerioMaintenance,
            true,
        ),
    );
    assert!(matches!(
        person_refusal(unknown),
        PersonError::UnknownPatient
    ));
    assert_eq!(commands_of(&db, "set_recall_plan"), 1);
    assert_eq!(audit_rows(&db, "success", "set_recall_plan").len(), 1);
}

#[test]
fn the_patient_recall_checks_refuse_an_interval_outside_1_to_60_and_an_unknown_kind() {
    let db = patient_db();
    let patient_id = patient(&db);
    let zero = db.conn().execute(
        "UPDATE patient SET recall_interval_months = 0 WHERE id = ?1",
        [&patient_id],
    );
    assert!(constraint_message(zero).contains(CHECK_MESSAGE));
    let sixty_one = db.conn().execute(
        "UPDATE patient SET recall_interval_months = 61 WHERE id = ?1",
        [&patient_id],
    );
    assert!(constraint_message(sixty_one).contains(CHECK_MESSAGE));
    let kind = db.conn().execute(
        "UPDATE patient SET recall_kind = 'adult_prophy' WHERE id = ?1",
        [&patient_id],
    );
    assert!(constraint_message(kind).contains(CHECK_MESSAGE));
    let stored = recall_columns(&db, &patient_id);
    assert_eq!(stored.interval_months, None);
    assert_eq!(stored.kind, "prophy");
    assert_eq!(stored.from, None);
}

#[test]
fn registration_view_carries_the_person_fields_and_the_provider_of_record() {
    let db = patient_db();
    let patient_id = patient(&db);
    practice_provider(&db);
    set_details(
        &db,
        "details",
        &PersonDetails {
            patient_id: &patient_id,
            preferred_name: Some("Countess"),
            sex: Some(Sex::Male),
            language: Some("ru"),
            interpreter_needed: true,
        },
    )
    .unwrap();
    set_provider(&db, "provider", &patient_id, Some(PRAKARI_PROVIDER)).unwrap();
    let view = registration::registration_view(&db, &READER, &patient_id)
        .unwrap()
        .unwrap();
    assert_eq!(view.preferred_name.as_deref(), Some("Countess"));
    assert_eq!(view.sex.as_deref(), Some("male"));
    assert_eq!(view.language.as_deref(), Some("ru"));
    assert!(view.interpreter_needed);
    assert_eq!(
        view.provider_of_record,
        Some(ProviderOfRecord {
            id: PRAKARI_PROVIDER.to_string(),
            name: "Dr. Grace".to_string(),
        })
    );
}

#[test]
fn every_patient_record_state_and_merge_context_follows_the_transition_table() {
    use patients::{
        PatientMergeCtx, PatientRecordAction, PatientRecordEvent, PatientRecordRefusal,
        PatientRecordState, allowed_actions, transition,
    };

    type TransitionRow = (
        PatientRecordState,
        PatientRecordEvent,
        bool,
        PatientRecordState,
        Result<PatientRecordState, PatientRecordRefusal>,
    );

    let expected: &[TransitionRow] = &[
        (
            PatientRecordState::Active,
            PatientRecordEvent::Merge,
            false,
            PatientRecordState::Active,
            Ok(PatientRecordState::Merged),
        ),
        (
            PatientRecordState::Active,
            PatientRecordEvent::Merge,
            false,
            PatientRecordState::EnteredInError,
            Err(PatientRecordRefusal::TargetNotActive),
        ),
        (
            PatientRecordState::Active,
            PatientRecordEvent::Merge,
            false,
            PatientRecordState::Merged,
            Err(PatientRecordRefusal::TargetAlreadyMerged),
        ),
        (
            PatientRecordState::Active,
            PatientRecordEvent::Merge,
            true,
            PatientRecordState::Active,
            Err(PatientRecordRefusal::CannotMergeIntoSelf),
        ),
        (
            PatientRecordState::Active,
            PatientRecordEvent::Merge,
            true,
            PatientRecordState::EnteredInError,
            Err(PatientRecordRefusal::CannotMergeIntoSelf),
        ),
        (
            PatientRecordState::Active,
            PatientRecordEvent::Merge,
            true,
            PatientRecordState::Merged,
            Err(PatientRecordRefusal::CannotMergeIntoSelf),
        ),
        (
            PatientRecordState::EnteredInError,
            PatientRecordEvent::Merge,
            false,
            PatientRecordState::Active,
            Err(PatientRecordRefusal::SourceNotActive),
        ),
        (
            PatientRecordState::EnteredInError,
            PatientRecordEvent::Merge,
            false,
            PatientRecordState::EnteredInError,
            Err(PatientRecordRefusal::SourceNotActive),
        ),
        (
            PatientRecordState::EnteredInError,
            PatientRecordEvent::Merge,
            false,
            PatientRecordState::Merged,
            Err(PatientRecordRefusal::SourceNotActive),
        ),
        (
            PatientRecordState::EnteredInError,
            PatientRecordEvent::Merge,
            true,
            PatientRecordState::Active,
            Err(PatientRecordRefusal::SourceNotActive),
        ),
        (
            PatientRecordState::EnteredInError,
            PatientRecordEvent::Merge,
            true,
            PatientRecordState::EnteredInError,
            Err(PatientRecordRefusal::SourceNotActive),
        ),
        (
            PatientRecordState::EnteredInError,
            PatientRecordEvent::Merge,
            true,
            PatientRecordState::Merged,
            Err(PatientRecordRefusal::SourceNotActive),
        ),
        (
            PatientRecordState::Merged,
            PatientRecordEvent::Merge,
            false,
            PatientRecordState::Active,
            Err(PatientRecordRefusal::SourceAlreadyMerged),
        ),
        (
            PatientRecordState::Merged,
            PatientRecordEvent::Merge,
            false,
            PatientRecordState::EnteredInError,
            Err(PatientRecordRefusal::SourceAlreadyMerged),
        ),
        (
            PatientRecordState::Merged,
            PatientRecordEvent::Merge,
            false,
            PatientRecordState::Merged,
            Err(PatientRecordRefusal::SourceAlreadyMerged),
        ),
        (
            PatientRecordState::Merged,
            PatientRecordEvent::Merge,
            true,
            PatientRecordState::Active,
            Err(PatientRecordRefusal::SourceAlreadyMerged),
        ),
        (
            PatientRecordState::Merged,
            PatientRecordEvent::Merge,
            true,
            PatientRecordState::EnteredInError,
            Err(PatientRecordRefusal::SourceAlreadyMerged),
        ),
        (
            PatientRecordState::Merged,
            PatientRecordEvent::Merge,
            true,
            PatientRecordState::Merged,
            Err(PatientRecordRefusal::SourceAlreadyMerged),
        ),
    ];

    assert_eq!(
        expected.len(),
        PatientRecordState::ALL.len()
            * PatientRecordEvent::ALL.len()
            * 2
            * PatientRecordState::ALL.len()
    );

    for (source_state, event, same_patient, target_state, outcome) in expected {
        let ctx = PatientMergeCtx {
            same_patient: *same_patient,
            target_state: *target_state,
        };
        assert_eq!(
            transition(*source_state, *event, &ctx),
            *outcome,
            "source={source_state:?} event={event:?} same={same_patient} target={target_state:?}"
        );
    }

    assert_eq!(
        allowed_actions(PatientRecordState::Active),
        vec![PatientRecordAction::Merge]
    );
    assert_eq!(allowed_actions(PatientRecordState::EnteredInError), vec![]);
    assert_eq!(allowed_actions(PatientRecordState::Merged), vec![]);

    for state in PatientRecordState::ALL {
        assert_eq!(PatientRecordState::parse(state.as_str()), Some(state));
        let valid_ctx = PatientMergeCtx {
            same_patient: false,
            target_state: PatientRecordState::Active,
        };
        let offered = !allowed_actions(state).is_empty();
        assert_eq!(
            offered,
            transition(state, PatientRecordEvent::Merge, &valid_ctx).is_ok()
        );
    }
}

fn index_columns(db: &Db, index_name: &str) -> Vec<String> {
    let mut stmt = db
        .conn()
        .prepare("SELECT name FROM pragma_index_info(?1) ORDER BY seqno")
        .unwrap();
    stmt.query_map([index_name], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn index_table(db: &Db, index_name: &str) -> Option<String> {
    db.conn()
        .query_row(
            "SELECT tbl_name FROM sqlite_master WHERE type = 'index' AND name = ?1",
            [index_name],
            |row| row.get(0),
        )
        .ok()
}

#[test]
fn patient_merge_schema_enforces_constraints_triggers_immutability_and_fk_indexes() {
    let db = patient_db();
    let person_a = patients::create_person(&db, &request("p-a", "h-pa"), &ada()).unwrap();
    let person_b = patients::create_person(
        &db,
        &request("p-b", "h-pb"),
        &NewPerson {
            first_name: "Grace",
            last_name: "Hopper",
            birth_date: NaiveDate::from_ymd_opt(1985, 12, 9),
            mobile_phone: Some("5550101002"),
            email: Some("grace@example.test"),
        },
    )
    .unwrap();
    let person_c = patients::create_person(
        &db,
        &request("p-c", "h-pc"),
        &NewPerson {
            first_name: "Alan",
            last_name: "Turing",
            birth_date: NaiveDate::from_ymd_opt(1980, 6, 23),
            mobile_phone: Some("5550101003"),
            email: Some("alan@example.test"),
        },
    )
    .unwrap();
    let pat_a = patients::create_patient(
        &db,
        &request("pt-a", "h-pta"),
        &NewPatient {
            person_id: &person_a,
            practice_id: PRAKARI_PRACTICE,
            home_office_id: PRAKARI_OFFICE,
        },
    )
    .unwrap();
    let pat_b = patients::create_patient(
        &db,
        &request("pt-b", "h-ptb"),
        &NewPatient {
            person_id: &person_b,
            practice_id: PRAKARI_PRACTICE,
            home_office_id: PRAKARI_OFFICE,
        },
    )
    .unwrap();
    let pat_c = patients::create_patient(
        &db,
        &request("pt-c", "h-ptc"),
        &NewPatient {
            person_id: &person_c,
            practice_id: PRAKARI_PRACTICE,
            home_office_id: PRAKARI_OFFICE,
        },
    )
    .unwrap();

    let cmd_id: String = db
        .conn()
        .query_row("SELECT id FROM command LIMIT 1", [], |row| row.get(0))
        .unwrap();

    assert_eq!(
        index_table(&db, "patient_merged_into").as_deref(),
        Some("patient")
    );
    assert_eq!(
        index_columns(&db, "patient_merged_into"),
        vec!["merged_into_patient_id".to_string()]
    );
    assert_eq!(
        index_table(&db, "patient_merge_target").as_deref(),
        Some("patient_merge")
    );
    assert_eq!(
        index_columns(&db, "patient_merge_target"),
        vec!["target_patient_id".to_string()]
    );
    assert_eq!(
        index_table(&db, "patient_merge_command").as_deref(),
        Some("patient_merge")
    );
    assert_eq!(
        index_columns(&db, "patient_merge_command"),
        vec!["command_id".to_string()]
    );

    let merged_without_target = db.conn().execute(
        "UPDATE patient SET record_state = 'merged' WHERE id = ?1",
        [&pat_a],
    );
    assert!(constraint_message(merged_without_target).contains(CHECK_MESSAGE));

    let active_with_target = db.conn().execute(
        "UPDATE patient SET merged_into_patient_id = ?2 WHERE id = ?1",
        rusqlite::params![&pat_a, &pat_b],
    );
    assert!(constraint_message(active_with_target).contains(CHECK_MESSAGE));

    let self_merge_patient = db.conn().execute(
        "UPDATE patient SET record_state = 'merged', merged_into_patient_id = ?1 WHERE id = ?1",
        [&pat_a],
    );
    assert!(constraint_message(self_merge_patient).contains(CHECK_MESSAGE));

    let self_merge_log = db.conn().execute(
        "INSERT INTO patient_merge (id, position, source_patient_id, target_patient_id, reason, merged_at, command_id) \
         VALUES ('01M10000000000000000000001', 1, ?1, ?1, 'duplicate record', '2026-11-03T12:00:00.000Z', ?2)",
        rusqlite::params![&pat_a, &cmd_id],
    );
    assert!(constraint_message(self_merge_log).contains(CHECK_MESSAGE));

    let blank_reason = db.conn().execute(
        "INSERT INTO patient_merge (id, position, source_patient_id, target_patient_id, reason, merged_at, command_id) \
         VALUES ('01M10000000000000000000002', 1, ?1, ?2, '   ', '2026-11-03T12:00:00.000Z', ?3)",
        rusqlite::params![&pat_a, &pat_b, &cmd_id],
    );
    assert!(constraint_message(blank_reason).contains(CHECK_MESSAGE));

    let untrimmed_reason = db.conn().execute(
        "INSERT INTO patient_merge (id, position, source_patient_id, target_patient_id, reason, merged_at, command_id) \
         VALUES ('01M10000000000000000000003', 1, ?1, ?2, ' dup ', '2026-11-03T12:00:00.000Z', ?3)",
        rusqlite::params![&pat_a, &pat_b, &cmd_id],
    );
    assert!(constraint_message(untrimmed_reason).contains(CHECK_MESSAGE));

    db.conn()
        .execute(
            "INSERT INTO patient_merge (id, position, source_patient_id, target_patient_id, reason, merged_at, command_id) \
             VALUES ('01M10000000000000000000004', 1, ?1, ?2, 'Confirmed duplicate registration', '2026-11-03T12:00:00.000Z', ?3)",
            rusqlite::params![&pat_a, &pat_b, &cmd_id],
        )
        .unwrap();
    db.conn()
        .execute(
            "UPDATE patient SET record_state = 'merged', merged_into_patient_id = ?2 WHERE id = ?1",
            rusqlite::params![&pat_a, &pat_b],
        )
        .unwrap();

    let double_merge = db.conn().execute(
        "INSERT INTO patient_merge (id, position, source_patient_id, target_patient_id, reason, merged_at, command_id) \
         VALUES ('01M10000000000000000000005', 2, ?1, ?2, 'Second merge attempt', '2026-11-03T12:01:00.000Z', ?3)",
        rusqlite::params![&pat_a, &pat_c, &cmd_id],
    );
    assert!(constraint_message(double_merge).contains("UNIQUE"));

    let merge_into_merged_log = db.conn().execute(
        "INSERT INTO patient_merge (id, position, source_patient_id, target_patient_id, reason, merged_at, command_id) \
         VALUES ('01M10000000000000000000006', 2, ?1, ?2, 'Target is merged', '2026-11-03T12:02:00.000Z', ?3)",
        rusqlite::params![&pat_c, &pat_a, &cmd_id],
    );
    assert!(
        constraint_message(merge_into_merged_log).contains("merge target patient must be active")
    );

    let merge_into_merged_patient = db.conn().execute(
        "UPDATE patient SET record_state = 'merged', merged_into_patient_id = ?2 WHERE id = ?1",
        rusqlite::params![&pat_c, &pat_a],
    );
    assert!(
        constraint_message(merge_into_merged_patient)
            .contains("merge target patient must be active")
    );

    let unmerge_patient = db.conn().execute(
        "UPDATE patient SET record_state = 'active', merged_into_patient_id = NULL WHERE id = ?1",
        [&pat_a],
    );
    assert!(
        constraint_message(unmerge_patient).contains("merged patient cannot change record state")
    );

    let update_merge = db.conn().execute(
        "UPDATE patient_merge SET reason = 'rewritten' WHERE id = '01M10000000000000000000004'",
        [],
    );
    assert!(constraint_message(update_merge).contains("patient merge is immutable"));

    let delete_merge = db.conn().execute(
        "DELETE FROM patient_merge WHERE id = '01M10000000000000000000004'",
        [],
    );
    assert!(constraint_message(delete_merge).contains("patient merge is immutable"));

    db.conn()
        .execute(
            "UPDATE chart SET role = 'merged', patient_id = ?2 WHERE patient_id = ?1 AND role = 'office'",
            rusqlite::params![&pat_a, &pat_b],
        )
        .unwrap();
    let merged_chart_count: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM chart WHERE patient_id = ?1 AND role = 'merged'",
            [&pat_b],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(merged_chart_count, 1);

    db.conn()
        .execute(
            "UPDATE patient SET merged_into_patient_id = ?2 WHERE merged_into_patient_id = ?1",
            rusqlite::params![&pat_b, &pat_c],
        )
        .unwrap();
    let flattened: String = db
        .conn()
        .query_row(
            "SELECT merged_into_patient_id FROM patient WHERE id = ?1",
            [&pat_a],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(flattened, pat_c);
}

#[test]
fn merging_two_patients_preserves_clinical_financial_recall_audit_and_balances_to_the_cent() {
    use prakari::charges;
    use prakari::chart_state;
    use prakari::clinical::{self, CompletedProcedure};
    use prakari::communication;
    use prakari::local_time::LocalRange;
    use prakari::notes::{self, NewRevision, RevisionDetails};
    use prakari::outreach::{self, ContactOutcome, ContactPurpose};
    use prakari::perio::{self, NewPerioExam, PerioEntry, PerioSite, ToothRange};
    use prakari::receipts::{self, NewAllocation, NewReceipt};
    use prakari::schedule::{self, NewAppointment, ResourceSegment};

    let books = books();
    let db = &books.db;
    insert_prakari_operatory(db, PRAKARI_OPERATORY, PRAKARI_OFFICE);
    execute(
        db,
        "INSERT INTO provider_office (provider_id, office_id, effective_from) VALUES (?1, ?2, '2026-01-01')",
        rusqlite::params![PRAKARI_PROVIDER, PRAKARI_OFFICE],
    );
    for (provider_id, operatory_id) in [
        (None, None),
        (None, Some(PRAKARI_OPERATORY)),
        (Some(PRAKARI_PROVIDER), None),
    ] {
        insert_prakari_availability_rule(
            db,
            &WeeklyRule {
                office_id: PRAKARI_OFFICE,
                provider_id,
                operatory_id,
                weekday: 2,
                start_time: "08:00",
                end_time: "17:00",
                effective_from: "2026-01-01",
                effective_to: None,
            },
        );
    }
    let code_a = "01JMERGECODE00000000000001";
    let code_b = "01JMERGECODE00000000000002";
    insert_code(db, code_a, "X9101");
    insert_code(db, code_b, "X9202");
    insert_fee(db, PRACTICE_SCHEDULE, code_a, Some(33_333));
    insert_fee(db, PRACTICE_SCHEDULE, code_b, Some(14_550));

    let dentist_user = "01JA0000000000000000000081";
    insert_user_with_template(db, dentist_user, "Dr. Merge", "dds");
    let fd_user = "01JA0000000000000000000082";
    insert_user_with_template(db, fd_user, "Front Desk Merge", "fd");

    let dds_req = |key| CommandRequest {
        user_id: dentist_user,
        idempotency_key: key,
        request_hash: key,
    };
    let fd_req = |key| CommandRequest {
        user_id: fd_user,
        idempotency_key: key,
        request_hash: key,
    };

    let source = registration::register_patient(
        db,
        &fd_req("reg-src"),
        &NewRegistration {
            registrant: Registrant::New(NewPerson {
                first_name: "Elena",
                last_name: "Voss",
                birth_date: NaiveDate::from_ymd_opt(1988, 5, 14),
                mobile_phone: Some("5550199001"),
                email: Some("elena.dup@example.test"),
            }),
            home_office_id: PRAKARI_OFFICE,
            responsible_person_id: None,
            duplicate_override: None,
            referral_source_id: None,
            referral_note: None,
            referring_provider_id: None,
            incoming_referral_reason: None,
        },
    )
    .unwrap();
    let target = registration::register_patient(
        db,
        &fd_req("reg-tgt"),
        &NewRegistration {
            registrant: Registrant::New(NewPerson {
                first_name: "Elena",
                last_name: "Voss",
                birth_date: NaiveDate::from_ymd_opt(1988, 5, 14),
                mobile_phone: Some("5550199002"),
                email: Some("elena@example.test"),
            }),
            home_office_id: PRAKARI_OFFICE,
            responsible_person_id: None,
            duplicate_override: Some("entered before duplicate review"),
            referral_source_id: None,
            referral_note: None,
            referring_provider_id: None,
            incoming_referral_reason: None,
        },
    )
    .unwrap();
    let child = registration::register_patient(
        db,
        &fd_req("reg-child"),
        &NewRegistration {
            registrant: Registrant::New(NewPerson {
                first_name: "Leo",
                last_name: "Voss",
                birth_date: NaiveDate::from_ymd_opt(2016, 4, 10),
                mobile_phone: None,
                email: None,
            }),
            home_office_id: PRAKARI_OFFICE,
            responsible_person_id: Some(&source.person_id),
            duplicate_override: None,
            referral_source_id: None,
            referral_note: None,
            referring_provider_id: None,
            incoming_referral_reason: None,
        },
    )
    .unwrap();

    execute(
        db,
        "INSERT INTO external_identifier (source, entity_type, raw_value, target_id) \
         VALUES ('legacy', 'chart_number', 'CH-DUP-77', ?1)",
        rusqlite::params![&source.patient_id],
    );
    execute(
        db,
        "INSERT INTO external_identifier (source, entity_type, raw_value, target_id) \
         VALUES ('legacy', 'chart_number', 'CH-MAIN-11', ?1)",
        rusqlite::params![&target.patient_id],
    );

    let proc_src = clinical::complete_procedure(
        db,
        &dds_req("comp-src"),
        &CompletedProcedure {
            chart_id: &source.chart_id,
            procedure_code_id: code_a,
            service_date: date(2026, 11, 3),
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
    .unwrap();
    charges::post_charge(db, &fd_req("chg-src"), &proc_src.procedure_id).unwrap();

    let proc_tgt = clinical::complete_procedure(
        db,
        &dds_req("comp-tgt"),
        &CompletedProcedure {
            chart_id: &target.chart_id,
            procedure_code_id: code_b,
            service_date: date(2026, 11, 3),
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
    .unwrap();
    charges::post_charge(db, &fd_req("chg-tgt"), &proc_tgt.procedure_id).unwrap();

    receipts::post_receipt(
        db,
        &fd_req("rcpt-src"),
        &NewReceipt {
            office_id: PRAKARI_OFFICE,
            payer_person_id: &source.person_id,
            method: "card",
            source: None,
            amount_cents: 10_000,
            allocations: &[NewAllocation {
                procedure_id: &proc_src.procedure_id,
                amount_cents: 10_000,
            }],
        },
    )
    .unwrap();

    notes::add_note_revision(
        db,
        &dds_req("note-src"),
        &NewRevision::First {
            chart_id: &source.chart_id,
            body: "Source duplicate clinical note",
        },
        &RevisionDetails::default(),
    )
    .unwrap();

    perio::record_perio_exam(
        db,
        &dds_req("perio-src"),
        &NewPerioExam {
            chart_id: &source.chart_id,
            exam_on: date(2026, 11, 3),
            entries: &[PerioEntry {
                teeth: ToothRange {
                    first: 14,
                    last: 14,
                },
                sites: &[PerioSite::ALL[0]],
                depth_mm: Some(3),
                under_threshold: false,
                bleeding: None,
                suppuration: None,
                recession_mm: None,
                fill_empty_only: false,
                mobility: None,
                furcation: None,
                mgj_mm: None,
                mucogingival_defect: None,
                plaque: None,
                calculus: None,
            }],
        },
    )
    .unwrap();

    outreach::record_recall_contact(
        db,
        &fd_req("rc-src"),
        &source.patient_id,
        ContactPurpose::Recall,
        ContactOutcome::LeftMessage,
    )
    .unwrap();

    communication::set_marketing_opt_out(db, &fd_req("mkt-src"), &source.patient_id, true).unwrap();

    let visit_range = LocalRange {
        starts_local: Some("2026-11-10T10:00:00"),
        ends_local: Some("2026-11-10T10:30:00"),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    let future_appt = schedule::book_appointment(
        db,
        &fd_req("appt-src"),
        &NewAppointment {
            patient_id: &source.patient_id,
            office_id: PRAKARI_OFFICE,
            visit: visit_range,
            operatory: Some(ResourceSegment {
                resource_id: PRAKARI_OPERATORY,
                range: visit_range,
            }),
            dentist: Some(ResourceSegment {
                resource_id: PRAKARI_PROVIDER,
                range: visit_range,
            }),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap();

    let pre_balances_total: i64 = receipts::family_balances(db, &READER, PRAKARI_PRACTICE)
        .unwrap()
        .iter()
        .map(|row| row.balance_cents)
        .sum();
    assert_eq!(pre_balances_total, (33_333 - 10_000) + 14_550);

    let preview =
        patients::preview_patient_merge(db, &READER, &source.patient_id, &target.patient_id)
            .unwrap();
    assert!(preview.can_merge);
    assert!(preview.blocking_conflicts.is_empty());
    assert_eq!(preview.source.balance_cents, 23_333);
    assert_eq!(preview.target.balance_cents, 14_550);
    assert_eq!(preview.source.future_appointments_count, 1);
    assert_eq!(preview.source.charts_count, 1);

    let merged = patients::merge_patients(
        db,
        &request("merge-1", "h-merge-1"),
        &source.patient_id,
        &target.patient_id,
        "Duplicate created during intake",
    )
    .unwrap();
    assert_eq!(merged.source_patient_id, source.patient_id);
    assert_eq!(merged.target_patient_id, target.patient_id);
    assert_eq!(merged.rehomed_appointments, 1);
    assert_eq!(merged.rehomed_responsible_links, 1);
    assert_eq!(merged.linked_charts, 1);
    assert!(merged.rehomed_external_identifiers >= 1);

    let post_balances = receipts::family_balances(db, &READER, PRAKARI_PRACTICE).unwrap();
    let post_balances_total: i64 = post_balances.iter().map(|row| row.balance_cents).sum();
    assert_eq!(post_balances_total, pre_balances_total);
    assert_eq!(post_balances.len(), 1);
    assert_eq!(post_balances[0].responsible_person_id, target.person_id);
    assert_eq!(post_balances[0].balance_cents, 37_883);

    let target_ledger = receipts::patient_ledger(db, &READER, &target.patient_id).unwrap();
    assert_eq!(target_ledger.balance_cents, 37_883);

    let entries = chart_state::chart_entries(db, &READER, &target.chart_id).unwrap();
    assert_eq!(entries.len(), 2);

    let target_notes = notes::chart_notes(db, &READER, &target.chart_id).unwrap();
    assert_eq!(target_notes.len(), 1);
    assert_eq!(target_notes[0].body, "Source duplicate clinical note");
    assert!(target_notes[0].allowed_actions.is_empty());

    let exams = perio::list_perio_exams(db, &READER, &target.chart_id, date(2026, 11, 3)).unwrap();
    assert_eq!(exams.len(), 1);

    let search_hits = patients::search_matching_people(
        db,
        &READER,
        &PeopleTextQuery {
            text: "Elena",
            limit: 10,
        },
    )
    .unwrap();
    assert_eq!(search_hits.len(), 1);
    assert_eq!(search_hits[0].patient_id, target.patient_id);

    let by_legacy_chart = patients::search_matching_people(
        db,
        &READER,
        &PeopleTextQuery {
            text: "CH-DUP-77",
            limit: 10,
        },
    )
    .unwrap();
    assert_eq!(by_legacy_chart.len(), 1);
    assert_eq!(by_legacy_chart[0].patient_id, target.patient_id);

    let source_view = patients::patient_by_id(db, &READER, &source.patient_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        source_view.merged_into_patient_id.as_deref(),
        Some(target.patient_id.as_str())
    );
    assert_eq!(
        source_view.merged_into_display_name.as_deref(),
        Some("Elena Voss")
    );

    let source_reg = registration::registration_view(db, &READER, &source.patient_id)
        .unwrap()
        .unwrap();
    let redirect = source_reg.merged_into.unwrap();
    assert_eq!(redirect.patient_id, target.patient_id);
    assert_eq!(redirect.reason, "Duplicate created during intake");
    assert!(source_reg.allowed_actions.is_empty());

    let target_reg = registration::registration_view(db, &READER, &target.patient_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        target_reg.marketing_consent.map(|m| m.opted_out),
        Some(true)
    );

    let child_reg = registration::registration_view(db, &READER, &child.patient_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        child_reg.responsible_party.unwrap().person_id,
        target.person_id
    );

    let appt_chart: String = db
        .conn()
        .query_row(
            "SELECT chart_id FROM appointment WHERE id = ?1",
            [&future_appt.appointment_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(appt_chart, target.chart_id);

    let merge_audits: Vec<(String, Option<String>)> = db
        .conn()
        .prepare(
            "SELECT action, patient_id FROM audit_event \
             WHERE action IN ('merge_patients', 'patient_merged_into') \
             ORDER BY position",
        )
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        merge_audits,
        vec![
            ("merge_patients".to_string(), Some(source.patient_id)),
            ("patient_merged_into".to_string(), Some(target.patient_id)),
        ]
    );
}

#[test]
fn merge_patients_replays_idempotently_flattens_chains_and_refuses_conflicts() {
    use prakari::local_time::LocalRange;
    use prakari::patients::{PatientMergeError, PatientRecordRefusal};
    use prakari::schedule::{self, NewAppointment, ResourceSegment};

    let db = patient_db();
    practice_provider(&db);
    insert_prakari_operatory(&db, PRAKARI_OPERATORY, PRAKARI_OFFICE);
    let op2 = "01JA0000000000000000000098";
    insert_prakari_operatory(&db, op2, PRAKARI_OFFICE);
    let prov2 = "01JA0000000000000000000099";
    execute(
        &db,
        "INSERT INTO provider (id, practice_id, name, provider_role) VALUES (?1, ?2, 'Dr. Two', 'dentist')",
        rusqlite::params![prov2, PRAKARI_PRACTICE],
    );
    execute(
        &db,
        "INSERT INTO provider_office (provider_id, office_id, effective_from) VALUES (?1, ?2, '2026-01-01')",
        rusqlite::params![PRAKARI_PROVIDER, PRAKARI_OFFICE],
    );
    execute(
        &db,
        "INSERT INTO provider_office (provider_id, office_id, effective_from) VALUES (?1, ?2, '2026-01-01')",
        rusqlite::params![prov2, PRAKARI_OFFICE],
    );
    for (provider_id, operatory_id) in [
        (None, None),
        (None, Some(PRAKARI_OPERATORY)),
        (None, Some(op2)),
        (Some(PRAKARI_PROVIDER), None),
        (Some(prov2), None),
    ] {
        insert_prakari_availability_rule(
            &db,
            &WeeklyRule {
                office_id: PRAKARI_OFFICE,
                provider_id,
                operatory_id,
                weekday: 4,
                start_time: "08:00",
                end_time: "17:00",
                effective_from: "2026-01-01",
                effective_to: None,
            },
        );
    }
    let fd_user = "01JA0000000000000000000083";
    insert_user_with_template(&db, fd_user, "Front Desk Two", "fd");
    let fd_req = |key| CommandRequest {
        user_id: fd_user,
        idempotency_key: key,
        request_hash: key,
    };

    let pat_a = registration::register_patient(
        &db,
        &fd_req("c-a"),
        &NewRegistration {
            registrant: Registrant::New(NewPerson {
                first_name: "Sam",
                last_name: "Reed",
                birth_date: NaiveDate::from_ymd_opt(1991, 1, 1),
                mobile_phone: Some("5550111001"),
                email: None,
            }),
            home_office_id: PRAKARI_OFFICE,
            responsible_person_id: None,
            duplicate_override: None,
            referral_source_id: None,
            referral_note: None,
            referring_provider_id: None,
            incoming_referral_reason: None,
        },
    )
    .unwrap();
    let pat_b = registration::register_patient(
        &db,
        &fd_req("c-b"),
        &NewRegistration {
            registrant: Registrant::New(NewPerson {
                first_name: "Sam",
                last_name: "Reed",
                birth_date: NaiveDate::from_ymd_opt(1991, 1, 1),
                mobile_phone: Some("5550111002"),
                email: None,
            }),
            home_office_id: PRAKARI_OFFICE,
            responsible_person_id: None,
            duplicate_override: Some("dup b"),
            referral_source_id: None,
            referral_note: None,
            referring_provider_id: None,
            incoming_referral_reason: None,
        },
    )
    .unwrap();
    let pat_c = registration::register_patient(
        &db,
        &fd_req("c-c"),
        &NewRegistration {
            registrant: Registrant::New(NewPerson {
                first_name: "Sam",
                last_name: "Reed",
                birth_date: NaiveDate::from_ymd_opt(1991, 1, 1),
                mobile_phone: Some("5550111003"),
                email: None,
            }),
            home_office_id: PRAKARI_OFFICE,
            responsible_person_id: None,
            duplicate_override: Some("dup c"),
            referral_source_id: None,
            referral_note: None,
            referring_provider_id: None,
            incoming_referral_reason: None,
        },
    )
    .unwrap();

    assert!(matches!(
        patients::merge_patients(
            &db,
            &request("blank", "h-blank"),
            &pat_a.patient_id,
            &pat_b.patient_id,
            "   "
        ),
        Err(CommandError::PatientMerge(
            PatientMergeError::ReasonRequired
        ))
    ));
    assert!(matches!(
        patients::merge_patients(
            &db,
            &request("self", "h-self"),
            &pat_a.patient_id,
            &pat_a.patient_id,
            "same"
        ),
        Err(CommandError::PatientMerge(PatientMergeError::Lifecycle(
            PatientRecordRefusal::CannotMergeIntoSelf
        )))
    ));

    let first = patients::merge_patients(
        &db,
        &request("m-ab", "h-ab"),
        &pat_a.patient_id,
        &pat_b.patient_id,
        "Merge A into B",
    )
    .unwrap();
    let replayed = patients::merge_patients(
        &db,
        &request("m-ab", "h-ab"),
        &pat_a.patient_id,
        &pat_b.patient_id,
        "Merge A into B",
    )
    .unwrap();
    assert_eq!(replayed, first);
    assert_eq!(rows(&db, "patient_merge"), 1);

    assert!(matches!(
        patients::merge_patients(
            &db,
            &request("m-ac-again", "h-ac-again"),
            &pat_a.patient_id,
            &pat_c.patient_id,
            "Already merged"
        ),
        Err(CommandError::PatientMerge(PatientMergeError::Lifecycle(
            PatientRecordRefusal::SourceAlreadyMerged
        )))
    ));
    assert!(matches!(
        patients::merge_patients(
            &db,
            &request("m-ca", "h-ca"),
            &pat_c.patient_id,
            &pat_a.patient_id,
            "Into merged"
        ),
        Err(CommandError::PatientMerge(PatientMergeError::Lifecycle(
            PatientRecordRefusal::TargetAlreadyMerged
        )))
    ));

    let overlap_range = LocalRange {
        starts_local: Some("2026-11-12T09:00:00"),
        ends_local: Some("2026-11-12T09:30:00"),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    schedule::book_appointment(
        &db,
        &fd_req("ov-b"),
        &NewAppointment {
            patient_id: &pat_b.patient_id,
            office_id: PRAKARI_OFFICE,
            visit: overlap_range,
            operatory: Some(ResourceSegment {
                resource_id: PRAKARI_OPERATORY,
                range: overlap_range,
            }),
            dentist: Some(ResourceSegment {
                resource_id: PRAKARI_PROVIDER,
                range: overlap_range,
            }),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap();
    let appt_c = schedule::book_appointment(
        &db,
        &fd_req("ov-c"),
        &NewAppointment {
            patient_id: &pat_c.patient_id,
            office_id: PRAKARI_OFFICE,
            visit: overlap_range,
            operatory: Some(ResourceSegment {
                resource_id: op2,
                range: overlap_range,
            }),
            dentist: Some(ResourceSegment {
                resource_id: prov2,
                range: overlap_range,
            }),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap();

    let preview_conflict =
        patients::preview_patient_merge(&db, &READER, &pat_b.patient_id, &pat_c.patient_id)
            .unwrap();
    assert!(!preview_conflict.can_merge);
    assert_eq!(
        preview_conflict.blocking_conflicts[0].code,
        "overlapping_appointments"
    );
    assert!(matches!(
        patients::merge_patients(
            &db,
            &request("m-bc-ov", "h-bc-ov"),
            &pat_b.patient_id,
            &pat_c.patient_id,
            "Overlap blocked"
        ),
        Err(CommandError::PatientMerge(
            PatientMergeError::OverlappingAppointments
        ))
    ));

    schedule::cancel_appointment(&db, &fd_req("cancel-c"), &appt_c.appointment_id).unwrap();
    patients::merge_patients(
        &db,
        &request("m-bc", "h-bc"),
        &pat_b.patient_id,
        &pat_c.patient_id,
        "Merge B into C",
    )
    .unwrap();
    assert_eq!(rows(&db, "patient_merge"), 2);

    let a_redirect = patients::patient_by_id(&db, &READER, &pat_a.patient_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        a_redirect.merged_into_patient_id.as_deref(),
        Some(pat_c.patient_id.as_str())
    );
}
