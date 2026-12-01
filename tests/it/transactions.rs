use std::panic::{self, AssertUnwindSafe};

use chrono::{FixedOffset, TimeZone};
use prakari::db::{Clock, Db};
use rusqlite::{ErrorCode, params};

const SYNCHRONOUS_FULL: i64 = 2;
const BUSY_TIMEOUT_MILLISECONDS: i64 = 5000;

fn clock() -> Clock {
    let now = FixedOffset::west_opt(6 * 3600)
        .unwrap()
        .with_ymd_and_hms(2026, 11, 3, 20, 0, 0)
        .unwrap();
    Clock::Fixed(now)
}

fn ledger() -> Db {
    let db = Db::create_prakari_in_memory(clock()).unwrap();
    db.conn()
        .execute_batch(
            "CREATE TABLE ledger_line (memo TEXT NOT NULL, amount REAL NOT NULL CHECK (amount <> 0))",
        )
        .unwrap();
    db
}

fn post(db: &Db, memo: &str, amount: f64) -> rusqlite::Result<()> {
    db.conn()
        .execute(
            "INSERT INTO ledger_line (memo, amount) VALUES (?1, ?2)",
            params![memo, amount],
        )
        .map(drop)
}

fn posted(db: &Db) -> Vec<String> {
    let mut statement = db
        .conn()
        .prepare("SELECT memo FROM ledger_line ORDER BY rowid")
        .unwrap();
    statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn assert_no_transaction_left_open(db: &Db) {
    assert!(
        db.conn().is_autocommit(),
        "a transaction was left open, so later writes would never be committed"
    );
}

fn is_constraint_violation(error: &rusqlite::Error) -> bool {
    error.sqlite_error_code() == Some(ErrorCode::ConstraintViolation)
}

fn pragma_text(db: &Db, name: &str) -> String {
    db.conn()
        .query_row(&format!("PRAGMA {name}"), [], |row| row.get(0))
        .unwrap()
}

fn pragma_number(db: &Db, name: &str) -> i64 {
    db.conn()
        .query_row(&format!("PRAGMA {name}"), [], |row| row.get(0))
        .unwrap()
}

fn fresh_prakari_file(name: &str) -> crate::common::TempPath {
    let path = crate::common::unique_temp_dir(name).file(&format!("{name}.sqlite"));
    drop(Db::create_prakari_file(&path, clock()).unwrap());
    path
}

#[test]
fn a_failing_second_write_rolls_back_the_first_and_returns_the_failure() {
    let db = ledger();

    let result = db.in_transaction(|db| {
        post(db, "debit", 10.0)?;
        post(db, "zero credit", 0.0)
    });

    assert!(is_constraint_violation(&result.unwrap_err()));
    assert_eq!(posted(&db), Vec::<String>::new());
    assert_no_transaction_left_open(&db);
}

#[test]
fn both_writes_are_committed_and_the_value_returned_when_the_closure_succeeds() {
    let db = ledger();

    let value = db
        .in_transaction(|db| {
            post(db, "debit", 10.0)?;
            post(db, "credit", -10.0)?;
            Ok::<_, rusqlite::Error>("balanced")
        })
        .unwrap();

    assert_eq!(value, "balanced");
    assert_eq!(posted(&db), ["debit", "credit"]);
    assert_no_transaction_left_open(&db);
}

#[test]
fn an_inner_failure_handled_by_the_outer_closure_rolls_back_only_the_inner_work() {
    let db = ledger();

    db.in_transaction(|db| {
        post(db, "outer before", 1.0)?;
        let inner = db.in_transaction(|db| {
            post(db, "inner", 2.0)?;
            post(db, "inner zero", 0.0)
        });
        assert!(is_constraint_violation(&inner.unwrap_err()));
        post(db, "outer after", 3.0)
    })
    .unwrap();

    assert_eq!(posted(&db), ["outer before", "outer after"]);
    assert_no_transaction_left_open(&db);
}

#[test]
fn an_inner_success_is_undone_when_the_outer_closure_fails() {
    let db = ledger();

    let result = db.in_transaction(|db| {
        db.in_transaction(|db| post(db, "inner", 2.0))?;
        post(db, "outer zero", 0.0)
    });

    assert!(is_constraint_violation(&result.unwrap_err()));
    assert_eq!(posted(&db), Vec::<String>::new());
    assert_no_transaction_left_open(&db);
}

#[test]
fn a_panic_inside_the_closure_rolls_back_and_keeps_propagating() {
    let db = ledger();

    let outcome = panic::catch_unwind(AssertUnwindSafe(|| {
        db.in_transaction(|db| -> rusqlite::Result<()> {
            post(db, "debit", 10.0)?;
            panic!("crashed before the credit");
        })
    }));

    let payload = outcome.expect_err("the panic must reach the caller");
    assert_eq!(
        payload.downcast_ref::<&str>(),
        Some(&"crashed before the credit")
    );
    assert_eq!(posted(&db), Vec::<String>::new());
    assert_no_transaction_left_open(&db);
}

#[test]
fn nested_recovery_is_refused_when_sqlite_already_rolled_back_the_whole_transaction() {
    let db = ledger();
    db.conn()
        .execute_batch(
            "CREATE TRIGGER abort_everything BEFORE INSERT ON ledger_line WHEN NEW.memo = 'fatal' \
             BEGIN SELECT RAISE(ROLLBACK, 'fatal'); END",
        )
        .unwrap();

    let outcome = panic::catch_unwind(AssertUnwindSafe(|| {
        db.in_transaction(|db| {
            post(db, "outer before", 1.0)?;
            if db.in_transaction(|db| post(db, "fatal", 2.0)).is_err() {
                post(db, "outer fallback", 3.0)?;
            }
            Ok::<_, rusqlite::Error>(())
        })
    }));

    assert!(outcome.is_err());
    assert_eq!(posted(&db), Vec::<String>::new());
    assert_no_transaction_left_open(&db);
}

#[test]
fn opening_a_database_file_uses_write_ahead_logging_full_sync_and_a_busy_timeout() {
    let path = fresh_prakari_file("opened_with_wal");

    let db = Db::open(&path, clock()).unwrap();

    assert_eq!(pragma_text(&db, "journal_mode"), "wal");
    assert_eq!(pragma_number(&db, "synchronous"), SYNCHRONOUS_FULL);
    assert_eq!(
        pragma_number(&db, "busy_timeout"),
        BUSY_TIMEOUT_MILLISECONDS
    );
}

#[test]
fn opening_a_database_file_that_cannot_use_write_ahead_logging_fails() {
    let path = fresh_prakari_file("cannot_use_wal");
    let without_shared_memory_locks = format!("file:{}?nolock=1", path.display());

    let opened = Db::open(without_shared_memory_locks, clock());

    assert!(opened.is_err());
}

#[test]
fn in_memory_copies_use_full_sync_and_a_busy_timeout() {
    let db = Db::create_prakari_in_memory(clock()).unwrap();

    assert_eq!(pragma_number(&db, "synchronous"), SYNCHRONOUS_FULL);
    assert_eq!(
        pragma_number(&db, "busy_timeout"),
        BUSY_TIMEOUT_MILLISECONDS
    );
}
