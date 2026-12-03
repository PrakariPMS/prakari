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
