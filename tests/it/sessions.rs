use crate::common::*;
use prakari::db::SYSTEM_USER_ID;

const SESSION_ID: &str = "01JS0000000000000000000101";
const OTHER_SESSION_ID: &str = "01JS0000000000000000000102";
const OTHER_USER: &str = "01JS0000000000000000000110";
const STARTED: &str = "2026-11-04 15:00:00";
const ENDED: &str = "2026-11-04 16:00:00";
const ENDED_LATER: &str = "2026-11-04 17:00:00";

fn insert_open_session(books: &Books, id: &str, position: i64, user_id: &str) {
    books
        .db
        .conn()
        .execute(
            "INSERT INTO user_session \
             (id, position, user_id, started_at, address, device, outside_office, second_factor) \
             VALUES (?1, ?2, ?3, ?4, '127.0.0.1', 'Chrome', 0, 0)",
            (id, position, user_id, STARTED),
        )
        .unwrap();
}

#[test]
fn user_session_indexes_cover_both_foreign_keys() {
    let books = books();
    for (index_name, expected_columns) in [
        ("user_session_user", vec!["user_id".to_string()]),
        ("user_session_ended_by", vec!["ended_by".to_string()]),
    ] {
        let table: String = books
            .db
            .conn()
            .query_row(
                "SELECT tbl_name FROM sqlite_master WHERE type = 'index' AND name = ?1",
                [index_name],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(table, "user_session", "{index_name}");
        let columns: Vec<String> = books
            .db
            .conn()
            .prepare(&format!(
                "SELECT name FROM pragma_index_info('{index_name}') ORDER BY seqno"
            ))
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(columns, expected_columns, "{index_name}");
    }
    let ended_by_sql: String = books
        .db
        .conn()
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'index' AND name = 'user_session_ended_by'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(ended_by_sql.contains("WHERE ended_by IS NOT NULL"));
}

#[test]
fn user_session_ends_once_and_refuses_mutating_immutable_columns_or_deleting() {
    let books = books();
    insert_user(&books.db, OTHER_USER, "Other User");
    insert_open_session(&books, SESSION_ID, 1, PRAKARI_ACTOR);

    let mutating_immutable = [
        (
            "id",
            format!(
                "UPDATE user_session SET id = '{OTHER_SESSION_ID}', ended_at = '{ENDED}', end_reason = 'signed_out' WHERE id = '{SESSION_ID}'"
            ),
        ),
        (
            "position",
            format!(
                "UPDATE user_session SET position = 99, ended_at = '{ENDED}', end_reason = 'signed_out' WHERE id = '{SESSION_ID}'"
            ),
        ),
        (
            "user_id",
            format!(
                "UPDATE user_session SET user_id = '{OTHER_USER}', ended_at = '{ENDED}', end_reason = 'signed_out' WHERE id = '{SESSION_ID}'"
            ),
        ),
        (
            "started_at",
            format!(
                "UPDATE user_session SET started_at = '{ENDED}', ended_at = '{ENDED}', end_reason = 'signed_out' WHERE id = '{SESSION_ID}'"
            ),
        ),
        (
            "address",
            format!(
                "UPDATE user_session SET address = '10.0.0.9', ended_at = '{ENDED}', end_reason = 'signed_out' WHERE id = '{SESSION_ID}'"
            ),
        ),
        (
            "device",
            format!(
                "UPDATE user_session SET device = 'Firefox', ended_at = '{ENDED}', end_reason = 'signed_out' WHERE id = '{SESSION_ID}'"
            ),
        ),
        (
            "outside_office",
            format!(
                "UPDATE user_session SET outside_office = 1, second_factor = 1, ended_at = '{ENDED}', end_reason = 'signed_out' WHERE id = '{SESSION_ID}'"
            ),
        ),
        (
            "second_factor",
            format!(
                "UPDATE user_session SET second_factor = 1, ended_at = '{ENDED}', end_reason = 'signed_out' WHERE id = '{SESSION_ID}'"
            ),
        ),
        (
            "leaving ended_at null",
            format!("UPDATE user_session SET ended_at = NULL WHERE id = '{SESSION_ID}'"),
        ),
    ];
    for (column, sql) in mutating_immutable {
        let error = books.db.conn().execute(&sql, []).unwrap_err();
        assert!(
            error.to_string().contains("session end is written once"),
            "{column}: {error}"
        );
    }

    books
        .db
        .conn()
        .execute(
            "UPDATE user_session SET ended_at = ?1, ended_by = ?2, end_reason = 'revoked' WHERE id = ?3",
            (ENDED, OTHER_USER, SESSION_ID),
        )
        .unwrap();

    let second_end = books
        .db
        .conn()
        .execute(
            "UPDATE user_session SET ended_at = ?1, end_reason = 'idle', ended_by = NULL WHERE id = ?2",
            (ENDED_LATER, SESSION_ID),
        )
        .unwrap_err();
    assert!(
        second_end
            .to_string()
            .contains("session end is written once")
    );

    let deleted = books
        .db
        .conn()
        .execute("DELETE FROM user_session WHERE id = ?1", [SESSION_ID])
        .unwrap_err();
    assert!(deleted.to_string().contains("user session is immutable"));
}

#[test]
fn user_session_checks_enforce_outside_office_second_factor_end_pairing_and_revoker() {
    let books = books();
    insert_user(&books.db, OTHER_USER, "Other User");

    let outside_without_2fa = books
        .db
        .conn()
        .execute(
            "INSERT INTO user_session \
             (id, position, user_id, started_at, address, device, outside_office, second_factor) \
             VALUES ('01JS0000000000000000000201', 1, ?1, ?2, '203.0.113.9', 'Chrome', 1, 0)",
            (PRAKARI_ACTOR, STARTED),
        )
        .unwrap_err();
    assert!(
        outside_without_2fa
            .to_string()
            .contains("CHECK constraint failed")
    );

    books
        .db
        .conn()
        .execute(
            "INSERT INTO user_session \
             (id, position, user_id, started_at, address, device, outside_office, second_factor) \
             VALUES ('01JS0000000000000000000202', 2, ?1, ?2, '203.0.113.9', 'Chrome', 1, 1)",
            (PRAKARI_ACTOR, STARTED),
        )
        .unwrap();

    let ended_without_reason = books
        .db
        .conn()
        .execute(
            "INSERT INTO user_session \
             (id, position, user_id, started_at, address, device, outside_office, second_factor, ended_at) \
             VALUES ('01JS0000000000000000000203', 3, ?1, ?2, '127.0.0.1', 'Chrome', 0, 0, ?3)",
            (PRAKARI_ACTOR, STARTED, ENDED),
        )
        .unwrap_err();
    assert!(
        ended_without_reason
            .to_string()
            .contains("CHECK constraint failed")
    );

    let reason_without_ended = books
        .db
        .conn()
        .execute(
            "INSERT INTO user_session \
             (id, position, user_id, started_at, address, device, outside_office, second_factor, end_reason) \
             VALUES ('01JS0000000000000000000204', 4, ?1, ?2, '127.0.0.1', 'Chrome', 0, 0, 'idle')",
            (PRAKARI_ACTOR, STARTED),
        )
        .unwrap_err();
    assert!(
        reason_without_ended
            .to_string()
            .contains("CHECK constraint failed")
    );

    let ended_by_non_revoked = books
        .db
        .conn()
        .execute(
            "INSERT INTO user_session \
             (id, position, user_id, started_at, address, device, outside_office, second_factor, \
              ended_at, ended_by, end_reason) \
             VALUES ('01JS0000000000000000000205', 5, ?1, ?2, '127.0.0.1', 'Chrome', 0, 0, ?3, ?4, 'signed_out')",
            (PRAKARI_ACTOR, STARTED, ENDED, OTHER_USER),
        )
        .unwrap_err();
    assert!(
        ended_by_non_revoked
            .to_string()
            .contains("CHECK constraint failed")
    );

    let unknown_reason = books
        .db
        .conn()
        .execute(
            "INSERT INTO user_session \
             (id, position, user_id, started_at, address, device, outside_office, second_factor, \
              ended_at, end_reason) \
             VALUES ('01JS0000000000000000000206', 6, ?1, ?2, '127.0.0.1', 'Chrome', 0, 0, ?3, 'timeout')",
            (PRAKARI_ACTOR, STARTED, ENDED),
        )
        .unwrap_err();
    assert!(
        unknown_reason
            .to_string()
            .contains("CHECK constraint failed")
    );

    let empty_address = books
        .db
        .conn()
        .execute(
            "INSERT INTO user_session \
             (id, position, user_id, started_at, address, device, outside_office, second_factor) \
             VALUES ('01JS0000000000000000000207', 7, ?1, ?2, '', 'Chrome', 0, 0)",
            (PRAKARI_ACTOR, STARTED),
        )
        .unwrap_err();
    assert!(
        empty_address
            .to_string()
            .contains("CHECK constraint failed")
    );

    let system_user = books
        .db
        .conn()
        .execute(
            "INSERT INTO user_session \
             (id, position, user_id, started_at, address, device, outside_office, second_factor) \
             VALUES ('01JS0000000000000000000208', 8, ?1, ?2, '127.0.0.1', 'Chrome', 0, 0)",
            (SYSTEM_USER_ID, STARTED),
        )
        .unwrap_err();
    assert!(system_user.to_string().contains("CHECK constraint failed"));
}
