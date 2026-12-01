use crate::common::*;
use prakari::db::Db;
use rusqlite::ErrorCode;

const SHIFT_ID: &str = "01JA0000000000000000000S01";
const OTHER_SHIFT_ID: &str = "01JA0000000000000000000S02";

fn clinic() -> Db {
    let db = prakari_db();
    prakari_fixture(&db);
    insert_prakari_actor(&db);
    insert_prakari_provider(&db, PRAKARI_PROVIDER);
    execute(
        &db,
        "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, 'fixture', ?1, 'hash', '', '2026-11-03T00:00:00.000Z')",
        [FIXTURE_COMMAND, PRAKARI_ACTOR],
    );
    db
}

fn insert_shift(db: &Db, id: &str, on_date: &str, minutes: i64) -> rusqlite::Result<usize> {
    db.conn().execute(
        "INSERT INTO schedule_shift \
         (id, office_id, provider_id, on_date, from_local, until_local, minutes, command_id) \
         VALUES (?1, ?2, ?3, ?4, '2026-11-03T10:30:00', NULL, ?5, ?6)",
        rusqlite::params![
            id,
            PRAKARI_OFFICE,
            PRAKARI_PROVIDER,
            on_date,
            minutes,
            FIXTURE_COMMAND
        ],
    )
}

fn refused(outcome: rusqlite::Result<usize>) -> bool {
    matches!(
        outcome.unwrap_err().sqlite_error_code(),
        Some(ErrorCode::ConstraintViolation)
    )
}

#[test]
fn a_shift_moves_visits_by_five_to_one_hundred_twenty_minutes_in_steps_of_five() {
    let db = clinic();
    for (index, minutes) in [0, 7, 4, 125, 130, -5, 121].into_iter().enumerate() {
        assert!(
            refused(insert_shift(
                &db,
                &format!("rejected-{index}"),
                "2026-11-03",
                minutes
            )),
            "{minutes}"
        );
    }
    assert_eq!(count(&db, "SELECT COUNT(*) FROM schedule_shift"), 0);
    insert_shift(&db, SHIFT_ID, "2026-11-03", 5).unwrap();
    insert_shift(&db, OTHER_SHIFT_ID, "2026-11-03", 120).unwrap();
    insert_shift(&db, "accepted-25", "2026-11-03", 25).unwrap();
    assert_eq!(count(&db, "SELECT COUNT(*) FROM schedule_shift"), 3);
}

#[test]
fn a_shift_day_is_four_two_two_digits() {
    let db = clinic();
    for bad in [
        "2026-11-3",
        "11/03/2026",
        "20261103",
        "2026-11-03T10:30",
        "abcd-ef-gh",
    ] {
        assert!(refused(insert_shift(&db, SHIFT_ID, bad, 25)), "{bad}");
    }
    insert_shift(&db, SHIFT_ID, "2026-11-03", 25).unwrap();
}

fn indexed_columns(db: &Db, index: &str) -> Vec<String> {
    db.conn()
        .prepare("SELECT name FROM pragma_index_info(?1) ORDER BY seqno")
        .unwrap()
        .query_map([index], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn a_shift_is_indexed_by_its_office_its_provider_and_its_command() {
    let db = clinic();
    assert_eq!(indexed_columns(&db, "schedule_shift_office"), ["office_id"]);
    assert_eq!(
        indexed_columns(&db, "schedule_shift_provider"),
        ["provider_id"]
    );
    assert_eq!(
        indexed_columns(&db, "schedule_shift_command"),
        ["command_id"]
    );
}
