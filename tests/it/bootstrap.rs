use crate::common::*;
use prakari::db::{Clock, Db, IdSource, SYSTEM_USER_ID};
use prakari::ids::new_ulid;
use prakari::users::{self, SignInError};

fn pragma(db: &Db, name: &str) -> i64 {
    db.conn()
        .query_row(&format!("PRAGMA {name}"), [], |row| row.get(0))
        .unwrap()
}

#[test]
fn fresh_prakari_db_enforces_foreign_keys_and_recursive_triggers() {
    let db = prakari_db();
    assert_eq!(pragma(&db, "foreign_keys"), 1);
    assert_eq!(pragma(&db, "recursive_triggers"), 1);
}

#[test]
fn reopened_prakari_file_enforces_foreign_keys_and_recursive_triggers() {
    let path = std::env::temp_dir().join(format!("prakari_reopen_{}.sqlite", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let schema = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/schema/prakari/schema.sql"
    ))
    .unwrap();
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(&schema)
        .unwrap();
    let db = Db::open_prakari(&path, Clock::System).unwrap();
    let foreign_keys = pragma(&db, "foreign_keys");
    let recursive_triggers = pragma(&db, "recursive_triggers");
    drop(db);
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
    }
    assert_eq!(foreign_keys, 1);
    assert_eq!(recursive_triggers, 1);
}

#[test]
fn fresh_prakari_db_has_the_system_user() {
    let db = prakari_db();
    let count: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM user WHERE id = '00000000000000000000000000'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(count, 1);
}

#[test]
fn sign_in_is_refused_for_the_system_user() {
    let db = prakari_db();
    let outcome = users::sign_in(&db, SYSTEM_USER_ID);
    assert!(matches!(outcome, Err(SignInError::SystemUser)));
}

#[test]
fn sign_in_succeeds_for_an_ordinary_user() {
    let db = prakari_db();
    db.conn()
        .execute(
            "INSERT INTO user (id, name) VALUES ('01JA0000000000000000000009', 'Dana')",
            [],
        )
        .unwrap();
    let user = users::sign_in(&db, "01JA0000000000000000000009").unwrap();
    assert_eq!(user.name, "Dana");
}

#[test]
fn sign_in_is_refused_for_an_unknown_user() {
    let db = prakari_db();
    let outcome = users::sign_in(&db, "01JA0000000000000000000008");
    assert!(matches!(outcome, Err(SignInError::UnknownUser)));
}

#[test]
fn two_offices_can_belong_to_one_practice() {
    let db = prakari_db();
    prakari_fixture(&db);
    insert_prakari_office(
        &db,
        "01JA0000000000000000000004",
        PRAKARI_PRACTICE,
        PRAKARI_BUILDING,
    );
    let offices: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM office WHERE practice_id = ?1",
            [PRAKARI_PRACTICE],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(offices, 2);
}

#[test]
fn office_with_an_unknown_practice_is_rejected() {
    let db = prakari_db();
    prakari_fixture(&db);
    let outcome = db.conn().execute(
        "INSERT INTO office (id, practice_id, building_id, name) \
         VALUES ('01JA0000000000000000000005', '01JA0000000000000000000099', ?1, 'Orphan')",
        [PRAKARI_BUILDING],
    );
    assert!(outcome.is_err());
}

#[test]
fn descending_ids_each_sort_before_the_previous_and_stay_valid_ulids() {
    let db = prakari_db();
    let ids: Vec<String> = (0..5).map(|_| new_ulid(&db).unwrap()).collect();
    assert!(ids.windows(2).all(|pair| pair[1] < pair[0]), "{ids:?}");
    assert!(ids.iter().all(|id| {
        id.len() == 26
            && id
                .bytes()
                .all(|byte| b"0123456789ABCDEFGHJKMNPQRSTVWXYZ".contains(&byte))
    }));
}

#[test]
fn random_ids_are_the_default_and_differ_between_calls() {
    let db = Db::create_prakari_in_memory(Clock::System).unwrap();
    assert!(matches!(db.id_source(), IdSource::Random));
    assert_ne!(new_ulid(&db).unwrap(), new_ulid(&db).unwrap());
}
