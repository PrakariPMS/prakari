use chrono::NaiveDate;
use prakari::commands::CommandError;
use prakari::db::Db;
use prakari::patients::NewPerson;
use prakari::referral_sources::{self, PatientReferral, ReferralSourceInput};
use prakari::registration::{self, NewRegistration, Registered, Registrant};

use crate::common::*;

const OTHER_PRACTICE: &str = "01JA0000000000000000000099";

fn desk() -> Db {
    let db = prakari_db();
    prakari_fixture(&db);
    insert_prakari_actor(&db);
    db
}

fn desk_with_a_second_practice() -> Db {
    let db = desk();
    execute(&db, "DROP TRIGGER practice_singleton_insert", []);
    execute(
        &db,
        "INSERT INTO practice (id, name, timezone) VALUES (?1, 'Other Practice', 'America/Denver')",
        [OTHER_PRACTICE],
    );
    db
}

fn source_input<'a>(id: Option<&'a str>, name: &'a str, retired: bool) -> ReferralSourceInput<'a> {
    ReferralSourceInput { id, name, retired }
}

fn add_source(db: &Db, name: &str) -> String {
    referral_sources::set_referral_source(
        db,
        &request(name, name),
        &source_input(None, name, false),
    )
    .unwrap()
}

fn maya() -> NewPerson<'static> {
    NewPerson {
        first_name: "Maya",
        last_name: "Chen",
        birth_date: NaiveDate::from_ymd_opt(1991, 4, 12),
        mobile_phone: None,
        email: None,
    }
}

fn register_referred(
    db: &Db,
    key: &str,
    source: Option<&str>,
    note: Option<&str>,
) -> Result<Registered, CommandError> {
    registration::register_patient(
        db,
        &request(key, key),
        &NewRegistration {
            registrant: Registrant::New(maya()),
            home_office_id: PRAKARI_OFFICE,
            responsible_person_id: None,
            duplicate_override: None,
            referral_source_id: source,
            referral_note: note,
            referring_provider_id: None,
            incoming_referral_reason: None,
        },
    )
}

fn stored_referral(db: &Db, patient_id: &str) -> (Option<String>, Option<String>) {
    db.conn()
        .query_row(
            "SELECT referral_source_id, referral_note FROM patient WHERE id = ?1",
            [patient_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
}

fn card_referral(db: &Db, patient_id: &str) -> Option<PatientReferral> {
    registration::registration_view(db, &READER, patient_id)
        .unwrap()
        .unwrap()
        .referral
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
fn register_patient_stores_one_referral_source_and_a_note() {
    let db = desk();
    add_source(&db, "Google");
    let patel = add_source(&db, "Dr. Patel");
    add_source(&db, "Walk-by");
    let done = register_referred(&db, "maya", Some(&patel), Some("  Google  ")).unwrap();
    assert_eq!(
        stored_referral(&db, &done.patient_id),
        (Some(patel.clone()), Some("Google".to_string()))
    );
    assert_eq!(
        card_referral(&db, &done.patient_id),
        Some(PatientReferral {
            source_id: patel,
            source: "Dr. Patel".to_string(),
            note: Some("Google".to_string()),
        })
    );
}

#[test]
fn the_database_refuses_a_source_name_with_padding_or_nothing() {
    let db = desk();
    for (position, name) in [(1, " Google"), (2, "Google "), (3, "")] {
        let outcome = db.conn().execute(
            "INSERT INTO referral_source (id, practice_id, name, position) VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![
                format!("01JA0000000000000000000{position}00"),
                PRAKARI_PRACTICE,
                name,
                position
            ],
        );
        assert!(outcome.is_err(), "{name:?}");
    }
    assert_eq!(count(&db, "SELECT COUNT(*) FROM referral_source"), 0);
}

#[test]
fn the_database_refuses_a_second_source_with_the_same_name_in_other_case_in_one_practice() {
    let db = desk_with_a_second_practice();
    add_source(&db, "Google");
    let same_practice = db.conn().execute(
        "INSERT INTO referral_source (id, practice_id, name, position) VALUES ('01JA0000000000000000000500', ?1, 'GOOGLE', 2)",
        [PRAKARI_PRACTICE],
    );
    assert!(same_practice.is_err());
    let other_practice = db.conn().execute(
        "INSERT INTO referral_source (id, practice_id, name, position) VALUES ('01JA0000000000000000000501', ?1, 'GOOGLE', 1)",
        [OTHER_PRACTICE],
    );
    assert!(other_practice.is_ok());
}

#[test]
fn the_database_refuses_a_second_source_at_one_position_and_a_position_below_one() {
    let db = desk_with_a_second_practice();
    add_source(&db, "Google");
    let same_position = db.conn().execute(
        "INSERT INTO referral_source (id, practice_id, name, position) VALUES ('01JA0000000000000000000500', ?1, 'Yelp', 1)",
        [PRAKARI_PRACTICE],
    );
    assert!(same_position.is_err());
    let zero = db.conn().execute(
        "INSERT INTO referral_source (id, practice_id, name, position) VALUES ('01JA0000000000000000000501', ?1, 'Yelp', 0)",
        [PRAKARI_PRACTICE],
    );
    assert!(zero.is_err());
    let other_practice = db.conn().execute(
        "INSERT INTO referral_source (id, practice_id, name, position) VALUES ('01JA0000000000000000000502', ?1, 'Yelp', 1)",
        [OTHER_PRACTICE],
    );
    assert!(other_practice.is_ok());
}

#[test]
fn the_database_refuses_a_retired_flag_other_than_zero_or_one() {
    let db = desk();
    let outcome = db.conn().execute(
        "INSERT INTO referral_source (id, practice_id, name, position, retired) VALUES ('01JA0000000000000000000500', ?1, 'Yelp', 1, 2)",
        [PRAKARI_PRACTICE],
    );
    assert!(outcome.is_err());
}

#[test]
fn the_database_refuses_a_note_without_a_source_a_blank_note_and_an_unknown_source() {
    let db = desk();
    let google = add_source(&db, "Google");
    let done = register_referred(&db, "maya", Some(&google), None).unwrap();
    let update = |sql: &str| db.conn().execute(sql, [&done.patient_id]);
    assert!(
        update(
            "UPDATE patient SET referral_source_id = NULL, referral_note = 'Google' WHERE id = ?1"
        )
        .is_err()
    );
    assert!(update("UPDATE patient SET referral_note = '  ' WHERE id = ?1").is_err());
    assert!(
        update(
            "UPDATE patient SET referral_source_id = '01JA00000000000000000000XX' WHERE id = ?1"
        )
        .is_err()
    );
    assert_eq!(stored_referral(&db, &done.patient_id), (Some(google), None));
}

#[test]
fn the_schema_indexes_both_referral_foreign_keys() {
    let db = desk();
    assert!(
        index_columns(&db, "patient").contains(&vec!["referral_source_id".to_string()]),
        "patient indexes: {:?}",
        index_columns(&db, "patient")
    );
    assert!(
        index_columns(&db, "referral_source")
            .iter()
            .any(|columns| columns.first().map(String::as_str) == Some("practice_id")),
        "referral_source indexes: {:?}",
        index_columns(&db, "referral_source")
    );
}
