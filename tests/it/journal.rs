use crate::common::*;
use chrono::NaiveDate;
use prakari::commands::CommandError;
use prakari::db::{Clock, Db};
use prakari::journal::{
    self, EntryCtx, EntryEvent, EntryRefusal, EntryState, JournalError, NewEntry, NewLine,
};

const OTHER_PRACTICE: &str = "01JA0000000000000000000101";
const OTHER_PRACTICE_OFFICE: &str = "01JA0000000000000000000103";
const RECEIVABLE: &str = "01JA0000000000000000000111";
const UNDEPOSITED: &str = "01JA0000000000000000000112";
const PRODUCTION: &str = "01JA0000000000000000000113";
const OTHER_PRACTICE_RECEIVABLE: &str = "01JA0000000000000000000114";
const COMMAND: &str = "01JA0000000000000000000120";
const PAYER: &str = "01JA0000000000000000000130";
const OTHER_PRACTICE_PATIENT: &str = "01JA0000000000000000000131";
const OTHER_PRACTICE_CHART: &str = "01JA0000000000000000000132";
const OCCURRED_ON: (i32, u32, u32) = (2026, 11, 3);

fn occurred_on() -> NaiveDate {
    NaiveDate::from_ymd_opt(OCCURRED_ON.0, OCCURRED_ON.1, OCCURRED_ON.2).unwrap()
}

fn books() -> Db {
    let db = prakari_db();
    prakari_fixture(&db);
    insert_prakari_actor(&db);
    insert_prakari_chicago_office(&db);
    insert_account(&db, RECEIVABLE, PRAKARI_PRACTICE, "accounts_receivable");
    insert_account(&db, UNDEPOSITED, PRAKARI_PRACTICE, "undeposited_funds");
    insert_account(&db, PRODUCTION, PRAKARI_PRACTICE, "production");
    db.conn()
        .execute(
            "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
             VALUES (?1, ?2, 'post', 'key', 'hash', '', '2026-11-03T20:00:00.000Z')",
            [COMMAND, PRAKARI_ACTOR],
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO person (id, first_name, last_name) VALUES (?1, 'Grace', 'Hopper')",
            [PAYER],
        )
        .unwrap();
    db
}

fn insert_account(db: &Db, id: &str, practice_id: &str, role: &str) {
    db.conn()
        .execute(
            "INSERT INTO account (id, practice_id, role, name) VALUES (?1, ?2, ?3, ?3)",
            [id, practice_id, role],
        )
        .unwrap();
}

fn other_practice() -> Db {
    let db = prakari_db();
    prakari_fixture_for_practice(&db, OTHER_PRACTICE);
    insert_prakari_office(&db, OTHER_PRACTICE_OFFICE, OTHER_PRACTICE, PRAKARI_BUILDING);
    insert_account(
        &db,
        OTHER_PRACTICE_RECEIVABLE,
        OTHER_PRACTICE,
        "accounts_receivable",
    );
    db
}

fn other_practice_chart(db: &Db) {
    db.conn()
        .execute(
            "INSERT INTO person (id, first_name, last_name) VALUES (?1, 'Grace', 'Hopper')",
            [PAYER],
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO patient (id, person_id, practice_id, home_office_id) VALUES (?1, ?2, ?3, ?4)",
            [
                OTHER_PRACTICE_PATIENT,
                PAYER,
                OTHER_PRACTICE,
                OTHER_PRACTICE_OFFICE,
            ],
        )
        .unwrap();
    db.conn()
        .execute(
            "INSERT INTO chart (id, patient_id, role, document_folder) VALUES (?1, ?2, 'office', 'f')",
            [OTHER_PRACTICE_CHART, OTHER_PRACTICE_PATIENT],
        )
        .unwrap();
}

fn post_two_lines(db: &Db, lines: &[NewLine]) -> Result<String, JournalError> {
    journal::post_entry(
        db,
        &NewEntry {
            practice_id: PRAKARI_PRACTICE,
            occurred_on: occurred_on(),
            command_id: COMMAND,
            lines,
        },
    )
}

fn receipt_lines() -> [NewLine<'static>; 2] {
    [
        NewLine::debit(UNDEPOSITED, PRAKARI_CHICAGO_OFFICE, 20_000),
        NewLine {
            responsible_person_id: Some(PAYER),
            ..NewLine::credit(RECEIVABLE, PRAKARI_OFFICE, 20_000)
        },
    ]
}

fn posted_entry(db: &Db) -> String {
    post_two_lines(db, &receipt_lines()).unwrap()
}

fn count(db: &Db, table: &str) -> i64 {
    db.conn()
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .unwrap()
}

fn first_line_id(db: &Db) -> i64 {
    db.conn()
        .query_row("SELECT MIN(id) FROM journal_line", [], |row| row.get(0))
        .unwrap()
}

fn abort_message(db: &Db, sql: &str, parameter: &dyn rusqlite::ToSql) -> String {
    db.conn().execute(sql, [parameter]).unwrap_err().to_string()
}

fn unbalanced_ids(db: &Db) -> Vec<String> {
    let mut statement = db
        .conn()
        .prepare("SELECT entry_id FROM unbalanced_entries ORDER BY entry_id")
        .unwrap();
    statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn insert_raw_entry(db: &Db, id: &str, line_count: i64) {
    db.conn()
        .execute(
            "INSERT INTO journal_entry \
             (id, practice_id, occurred_on, entered_at, entered_by, line_count, command_id) \
             VALUES (?1, ?2, '2026-11-03', '2026-11-03T20:00:00.000Z', ?3, ?4, ?5)",
            rusqlite::params![id, PRAKARI_PRACTICE, PRAKARI_ACTOR, line_count, COMMAND],
        )
        .unwrap();
}

fn insert_raw_line(db: &Db, entry_id: &str, account_id: &str, debit: i64, credit: i64) {
    db.conn()
        .execute(
            "INSERT INTO journal_line (entry_id, account_id, office_id, debit_cents, credit_cents) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![entry_id, account_id, PRAKARI_OFFICE, debit, credit],
        )
        .unwrap();
}

#[test]
fn updating_a_journal_entry_aborts_and_leaves_it_unchanged() {
    let db = books();
    let entry_id = posted_entry(&db);
    let message = abort_message(
        &db,
        "UPDATE journal_entry SET source = 'edited' WHERE id = ?1",
        &entry_id,
    );
    assert!(message.contains("immutable"), "{message}");
    let source: Option<String> = db
        .conn()
        .query_row("SELECT source FROM journal_entry", [], |row| row.get(0))
        .unwrap();
    assert_eq!(source, None);
}

#[test]
fn deleting_a_journal_entry_aborts_and_keeps_it() {
    let db = books();
    let entry_id = posted_entry(&db);
    let message = abort_message(&db, "DELETE FROM journal_entry WHERE id = ?1", &entry_id);
    assert!(message.contains("immutable"), "{message}");
    assert_eq!(count(&db, "journal_entry"), 1);
}

#[test]
fn updating_a_journal_line_aborts_and_leaves_it_unchanged() {
    let db = books();
    posted_entry(&db);
    let line_id = first_line_id(&db);
    let message = abort_message(
        &db,
        "UPDATE journal_line SET debit_cents = 1 WHERE id = ?1",
        &line_id,
    );
    assert!(message.contains("immutable"), "{message}");
    let debit: i64 = db
        .conn()
        .query_row(
            "SELECT debit_cents FROM journal_line WHERE id = ?1",
            [line_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(debit, 20_000);
}

#[test]
fn deleting_a_journal_line_aborts_and_keeps_it() {
    let db = books();
    posted_entry(&db);
    let line_id = first_line_id(&db);
    let message = abort_message(&db, "DELETE FROM journal_line WHERE id = ?1", &line_id);
    assert!(message.contains("immutable"), "{message}");
    assert_eq!(count(&db, "journal_line"), 2);
}

#[test]
fn insert_or_replace_of_a_journal_entry_aborts_and_keeps_the_original() {
    let db = books();
    let entry_id = posted_entry(&db);
    let message = db
        .conn()
        .execute(
            "INSERT OR REPLACE INTO journal_entry \
             (id, practice_id, occurred_on, entered_at, entered_by, source, line_count, command_id) \
             VALUES (?1, ?2, '2026-11-03', '2026-11-03T20:00:00.000Z', ?3, 'replaced', 2, ?4)",
            rusqlite::params![entry_id, PRAKARI_PRACTICE, PRAKARI_ACTOR, COMMAND],
        )
        .unwrap_err()
        .to_string();
    assert!(message.contains("immutable"), "{message}");
    let source: Option<String> = db
        .conn()
        .query_row("SELECT source FROM journal_entry", [], |row| row.get(0))
        .unwrap();
    assert_eq!(source, None);
    assert_eq!(count(&db, "journal_line"), 2);
}

#[test]
fn insert_or_replace_of_a_journal_line_aborts_and_keeps_the_original() {
    let db = books();
    let entry_id = "01JA0000000000000000000204";
    insert_raw_entry(&db, entry_id, 3);
    insert_raw_line(&db, entry_id, UNDEPOSITED, 20_000, 0);
    insert_raw_line(&db, entry_id, RECEIVABLE, 0, 20_000);
    let line_id = first_line_id(&db);
    let message = db
        .conn()
        .execute(
            "INSERT OR REPLACE INTO journal_line \
             (id, entry_id, account_id, office_id, debit_cents, credit_cents) \
             VALUES (?1, ?2, ?3, ?4, 7, 0)",
            rusqlite::params![line_id, entry_id, UNDEPOSITED, PRAKARI_OFFICE],
        )
        .unwrap_err()
        .to_string();
    assert!(message.contains("immutable"), "{message}");
    let debit: i64 = db
        .conn()
        .query_row(
            "SELECT debit_cents FROM journal_line WHERE id = ?1",
            [line_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(debit, 20_000);
}

#[test]
fn a_line_beyond_the_entry_line_count_aborts() {
    let db = books();
    let entry_id = posted_entry(&db);
    let message = db
        .conn()
        .execute(
            "INSERT INTO journal_line (entry_id, account_id, office_id, debit_cents, credit_cents) \
             VALUES (?1, ?2, ?3, 5, 0)",
            rusqlite::params![entry_id, UNDEPOSITED, PRAKARI_OFFICE],
        )
        .unwrap_err()
        .to_string();
    assert!(message.contains("all its lines"), "{message}");
    assert_eq!(count(&db, "journal_line"), 2);
}

#[test]
fn an_entry_whose_lines_do_not_sum_to_zero_appears_in_unbalanced_entries() {
    let db = books();
    insert_raw_entry(&db, "01JA0000000000000000000201", 2);
    insert_raw_line(&db, "01JA0000000000000000000201", UNDEPOSITED, 100, 0);
    insert_raw_line(&db, "01JA0000000000000000000201", RECEIVABLE, 0, 90);
    assert_eq!(unbalanced_ids(&db), ["01JA0000000000000000000201"]);
    let (debit, credit): (i64, i64) = db
        .conn()
        .query_row(
            "SELECT debit_cents, credit_cents FROM unbalanced_entries",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!((debit, credit), (100, 90));
}

#[test]
fn an_entry_with_fewer_lines_than_its_line_count_appears_in_unbalanced_entries() {
    let db = books();
    insert_raw_entry(&db, "01JA0000000000000000000202", 3);
    insert_raw_line(&db, "01JA0000000000000000000202", UNDEPOSITED, 100, 0);
    insert_raw_line(&db, "01JA0000000000000000000202", RECEIVABLE, 0, 100);
    assert_eq!(unbalanced_ids(&db), ["01JA0000000000000000000202"]);
}

#[test]
fn an_entry_with_no_lines_appears_in_unbalanced_entries() {
    let db = books();
    insert_raw_entry(&db, "01JA0000000000000000000203", 2);
    assert_eq!(unbalanced_ids(&db), ["01JA0000000000000000000203"]);
}

#[test]
fn a_posted_balanced_entry_is_not_in_unbalanced_entries() {
    let db = books();
    posted_entry(&db);
    assert!(unbalanced_ids(&db).is_empty());
}

fn temp_database(name: &str) -> std::path::PathBuf {
    let path = std::env::temp_dir().join(format!("prakari_{name}_{}.sqlite", std::process::id()));
    remove_database(&path);
    path
}

fn remove_database(path: &std::path::Path) {
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
    }
}

fn file_with_schema(path: &std::path::Path) -> rusqlite::Connection {
    let schema = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/schema/prakari/schema.sql"
    ))
    .unwrap();
    let conn = rusqlite::Connection::open(path).unwrap();
    conn.execute_batch(&schema).unwrap();
    conn.pragma_update(None, "foreign_keys", "OFF").unwrap();
    conn
}

#[test]
fn opening_a_prakari_file_with_an_unbalanced_entry_fails_naming_the_entry() {
    let path = temp_database("unbalanced_startup");
    let conn = file_with_schema(&path);
    conn.execute_batch(
        "INSERT INTO practice (id, name, timezone) VALUES ('P', 'Practice', 'America/Denver');
         INSERT INTO user (id, name) VALUES ('U', 'User');
         INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at)
           VALUES ('C', 'U', 'post', 'k', 'h', '', '2026-11-03T20:00:00.000Z');
         INSERT INTO journal_entry (id, practice_id, occurred_on, entered_at, entered_by, line_count, command_id)
           VALUES ('E-UNBALANCED', 'P', '2026-11-03', '2026-11-03T20:00:00.000Z', 'U', 2, 'C');",
    )
    .unwrap();
    drop(conn);
    let outcome = Db::open_prakari(&path, Clock::System);
    remove_database(&path);
    let message = outcome.err().expect("startup must fail").to_string();
    assert!(message.contains("E-UNBALANCED"), "{message}");
}

#[test]
fn opening_a_fresh_prakari_file_succeeds() {
    let path = temp_database("fresh_startup");
    drop(file_with_schema(&path));
    let outcome = Db::open_prakari(&path, Clock::System);
    remove_database(&path);
    assert!(outcome.is_ok());
}

#[test]
fn opening_a_prakari_file_holding_a_balanced_entry_succeeds() {
    let path = temp_database("balanced_startup");
    let conn = file_with_schema(&path);
    conn.execute_batch(
        "INSERT INTO journal_entry (id, practice_id, occurred_on, entered_at, entered_by, line_count, command_id)
           VALUES ('E', 'P', '2026-11-03', '2026-11-03T20:00:00.000Z', 'U', 2, 'C');
         INSERT INTO journal_line (entry_id, account_id, office_id, debit_cents, credit_cents)
           VALUES ('E', 'A', 'O', 100, 0), ('E', 'B', 'O', 0, 100);",
    )
    .unwrap();
    drop(conn);
    let outcome = Db::open_prakari(&path, Clock::System);
    remove_database(&path);
    assert!(outcome.is_ok());
}

#[test]
fn posting_an_entry_writes_the_header_and_every_line_with_the_office_on_each_line() {
    let db = books();
    let entry_id = posted_entry(&db);
    let (line_count, entered_by, practice_id): (i64, String, String) = db
        .conn()
        .query_row(
            "SELECT line_count, entered_by, practice_id FROM journal_entry WHERE id = ?1",
            [&entry_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        (line_count, entered_by.as_str(), practice_id.as_str()),
        (2, PRAKARI_ACTOR, PRAKARI_PRACTICE)
    );
    let mut statement = db
        .conn()
        .prepare(
            "SELECT office_id, debit_cents, credit_cents FROM journal_line \
             WHERE entry_id = ?1 ORDER BY id",
        )
        .unwrap();
    let lines: Vec<(String, i64, i64)> = statement
        .query_map([&entry_id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        lines,
        [
            (PRAKARI_CHICAGO_OFFICE.to_string(), 20_000, 0),
            (PRAKARI_OFFICE.to_string(), 0, 20_000),
        ]
    );
    assert!(unbalanced_ids(&db).is_empty());
}

#[test]
fn posting_an_entry_whose_debits_and_credits_differ_is_refused_and_writes_nothing() {
    let db = books();
    let outcome = post_two_lines(
        &db,
        &[
            NewLine::debit(UNDEPOSITED, PRAKARI_OFFICE, 20_000),
            NewLine {
                responsible_person_id: Some(PAYER),
                ..NewLine::credit(RECEIVABLE, PRAKARI_OFFICE, 19_999)
            },
        ],
    );
    assert!(matches!(
        outcome,
        Err(JournalError::Unbalanced {
            debit_cents: 20_000,
            credit_cents: 19_999
        })
    ));
    assert_eq!(count(&db, "journal_entry"), 0);
    assert_eq!(count(&db, "journal_line"), 0);
}

#[test]
fn a_line_that_fails_its_check_rolls_back_the_header() {
    let db = books();
    let outcome = post_two_lines(
        &db,
        &[
            NewLine::debit(UNDEPOSITED, PRAKARI_OFFICE, 0),
            NewLine {
                responsible_person_id: Some(PAYER),
                ..NewLine::credit(RECEIVABLE, PRAKARI_OFFICE, 0)
            },
        ],
    );
    assert!(matches!(outcome, Err(JournalError::Database(_))));
    assert_eq!(count(&db, "journal_entry"), 0);
}

#[test]
fn posting_with_an_unknown_account_is_refused() {
    let db = books();
    let _other_db = other_practice();
    let outcome = post_two_lines(
        &db,
        &[
            NewLine::debit(UNDEPOSITED, PRAKARI_OFFICE, 500),
            NewLine {
                responsible_person_id: Some(PAYER),
                ..NewLine::credit(OTHER_PRACTICE_RECEIVABLE, PRAKARI_OFFICE, 500)
            },
        ],
    );
    assert!(matches!(outcome, Err(JournalError::UnknownAccount)));
    assert_eq!(count(&db, "journal_entry"), 0);
}

#[test]
fn posting_with_an_unknown_office_is_refused() {
    let db = books();
    let _other_db = other_practice();
    let outcome = post_two_lines(
        &db,
        &[
            NewLine::debit(UNDEPOSITED, OTHER_PRACTICE_OFFICE, 500),
            NewLine {
                responsible_person_id: Some(PAYER),
                ..NewLine::credit(RECEIVABLE, PRAKARI_OFFICE, 500)
            },
        ],
    );
    assert!(matches!(outcome, Err(JournalError::UnknownOffice)));
    assert_eq!(count(&db, "journal_entry"), 0);
}

#[test]
fn posting_with_an_unknown_chart_is_refused() {
    let db = books();
    let other_db = other_practice();
    other_practice_chart(&other_db);
    let outcome = post_two_lines(
        &db,
        &[
            NewLine::debit(UNDEPOSITED, PRAKARI_OFFICE, 500),
            NewLine {
                responsible_person_id: Some(PAYER),
                chart_id: Some(OTHER_PRACTICE_CHART),
                ..NewLine::credit(RECEIVABLE, PRAKARI_OFFICE, 500)
            },
        ],
    );
    assert!(matches!(outcome, Err(JournalError::UnknownChart)));
    assert_eq!(count(&db, "journal_entry"), 0);
}

#[test]
fn posting_on_or_before_the_closed_through_date_is_refused_and_the_next_day_is_allowed() {
    let db = books();
    db.conn()
        .execute(
            "UPDATE practice SET closed_through = '2026-11-03' WHERE id = ?1",
            [PRAKARI_PRACTICE],
        )
        .unwrap();
    assert!(matches!(
        post_two_lines(&db, &receipt_lines()),
        Err(JournalError::PeriodClosed { .. })
    ));
    let next_day = journal::post_entry(
        &db,
        &NewEntry {
            practice_id: PRAKARI_PRACTICE,
            occurred_on: NaiveDate::from_ymd_opt(2026, 11, 4).unwrap(),
            command_id: COMMAND,
            lines: &receipt_lines(),
        },
    );
    assert!(next_day.is_ok());
    assert_eq!(count(&db, "journal_entry"), 1);
}

#[test]
fn an_accounts_receivable_line_without_a_responsible_person_is_refused() {
    let db = books();
    let outcome = post_two_lines(
        &db,
        &[
            NewLine::debit(UNDEPOSITED, PRAKARI_OFFICE, 500),
            NewLine::credit(RECEIVABLE, PRAKARI_OFFICE, 500),
        ],
    );
    assert!(matches!(
        outcome,
        Err(JournalError::ResponsiblePersonRequired)
    ));
    assert_eq!(count(&db, "journal_entry"), 0);
}

#[test]
fn a_patient_credit_line_without_a_responsible_person_is_refused() {
    let db = books();
    let credit_account = "01JA0000000000000000000115";
    insert_account(&db, credit_account, PRAKARI_PRACTICE, "patient_credit");
    let outcome = post_two_lines(
        &db,
        &[
            NewLine::debit(UNDEPOSITED, PRAKARI_OFFICE, 500),
            NewLine::credit(credit_account, PRAKARI_OFFICE, 500),
        ],
    );
    assert!(matches!(
        outcome,
        Err(JournalError::ResponsiblePersonRequired)
    ));
}

#[test]
fn an_account_role_outside_the_practice_chart_is_rejected_by_the_schema() {
    let db = books();
    let outcome = db.conn().execute(
        "INSERT INTO account (id, practice_id, role, name) VALUES ('X', ?1, 'petty_cash', 'x')",
        [PRAKARI_PRACTICE],
    );
    assert!(outcome.is_err());
}

struct LifecycleRow {
    state: Option<EntryState>,
    event: EntryEvent,
    reverses: bool,
    result: Result<EntryState, EntryRefusal>,
}

fn lifecycle_table() -> Vec<LifecycleRow> {
    let already_posted = Err(EntryRefusal::AlreadyPosted);
    let not_posted = Err(EntryRefusal::NotPosted);
    let already_reversed = Err(EntryRefusal::AlreadyReversed);
    let terminal = Err(EntryRefusal::ReversalIsTerminal);
    let standing = Ok(EntryState::Standing);
    let reversed = Ok(EntryState::Reversed);
    let reversal = Ok(EntryState::Reversal);
    vec![
        LifecycleRow {
            state: None,
            event: EntryEvent::Post,
            reverses: false,
            result: standing,
        },
        LifecycleRow {
            state: None,
            event: EntryEvent::Post,
            reverses: true,
            result: reversal,
        },
        LifecycleRow {
            state: None,
            event: EntryEvent::Reverse,
            reverses: false,
            result: not_posted,
        },
        LifecycleRow {
            state: None,
            event: EntryEvent::Reverse,
            reverses: true,
            result: not_posted,
        },
        LifecycleRow {
            state: Some(EntryState::Standing),
            event: EntryEvent::Post,
            reverses: false,
            result: already_posted,
        },
        LifecycleRow {
            state: Some(EntryState::Standing),
            event: EntryEvent::Post,
            reverses: true,
            result: already_posted,
        },
        LifecycleRow {
            state: Some(EntryState::Standing),
            event: EntryEvent::Reverse,
            reverses: false,
            result: reversed,
        },
        LifecycleRow {
            state: Some(EntryState::Standing),
            event: EntryEvent::Reverse,
            reverses: true,
            result: reversed,
        },
        LifecycleRow {
            state: Some(EntryState::Reversed),
            event: EntryEvent::Post,
            reverses: false,
            result: already_posted,
        },
        LifecycleRow {
            state: Some(EntryState::Reversed),
            event: EntryEvent::Post,
            reverses: true,
            result: already_posted,
        },
        LifecycleRow {
            state: Some(EntryState::Reversed),
            event: EntryEvent::Reverse,
            reverses: false,
            result: already_reversed,
        },
        LifecycleRow {
            state: Some(EntryState::Reversed),
            event: EntryEvent::Reverse,
            reverses: true,
            result: already_reversed,
        },
        LifecycleRow {
            state: Some(EntryState::Reversal),
            event: EntryEvent::Post,
            reverses: false,
            result: already_posted,
        },
        LifecycleRow {
            state: Some(EntryState::Reversal),
            event: EntryEvent::Post,
            reverses: true,
            result: already_posted,
        },
        LifecycleRow {
            state: Some(EntryState::Reversal),
            event: EntryEvent::Reverse,
            reverses: false,
            result: terminal,
        },
        LifecycleRow {
            state: Some(EntryState::Reversal),
            event: EntryEvent::Reverse,
            reverses: true,
            result: terminal,
        },
    ]
}

#[test]
fn every_journal_state_and_event_pair_follows_the_lifecycle() {
    let rows = lifecycle_table();
    let mut covered = 0;
    for state in [None].into_iter().chain(EntryState::ALL.map(Some)) {
        for event in EntryEvent::ALL {
            for reverses in [false, true] {
                let expected = rows
                    .iter()
                    .find(|row| {
                        row.state == state && row.event == event && row.reverses == reverses
                    })
                    .unwrap();
                assert_eq!(
                    journal::transition(state, event, EntryCtx { reverses }),
                    expected.result,
                    "{state:?} {event:?} reverses={reverses}"
                );
                covered += 1;
            }
        }
    }
    assert_eq!(covered, rows.len());
    assert_eq!(
        covered,
        (1 + EntryState::ALL.len()) * EntryEvent::ALL.len() * 2
    );
}

#[test]
fn allowed_actions_lists_a_journal_event_only_when_transition_succeeds() {
    for state in [None].into_iter().chain(EntryState::ALL.map(Some)) {
        for reverses in [false, true] {
            let ctx = EntryCtx { reverses };
            let allowed = journal::allowed_actions(state, ctx);
            for event in EntryEvent::ALL {
                assert_eq!(
                    allowed.contains(&event),
                    journal::transition(state, event, ctx).is_ok(),
                    "{state:?} {event:?} reverses={reverses}"
                );
            }
        }
    }
}

#[test]
fn a_posted_entry_is_standing_and_replay_reads_that_same_state() {
    let db = books();
    let entry_id = posted_entry(&db);
    assert_eq!(
        journal::entry_state(&db, &entry_id).unwrap(),
        EntryState::Standing
    );
    assert_eq!(
        journal::replayed_state(&db, &entry_id).unwrap(),
        EntryState::Standing
    );
}

#[test]
fn reversing_a_standing_entry_stores_reversed_and_a_terminal_reversal() {
    let db = books();
    let original = posted_entry(&db);
    let reversal =
        journal::reverse_entry(&db, &request("reverse", "hash"), &original, occurred_on()).unwrap();
    assert_eq!(
        journal::entry_state(&db, &original).unwrap(),
        EntryState::Reversed
    );
    assert_eq!(
        journal::replayed_state(&db, &original).unwrap(),
        EntryState::Reversed
    );
    assert_eq!(
        journal::entry_state(&db, &reversal).unwrap(),
        EntryState::Reversal
    );
    assert_eq!(
        journal::replayed_state(&db, &reversal).unwrap(),
        EntryState::Reversal
    );
}

#[test]
fn reversing_a_reversal_is_refused_and_writes_nothing() {
    let db = books();
    let original = posted_entry(&db);
    let reversal =
        journal::reverse_entry(&db, &request("reverse", "hash"), &original, occurred_on()).unwrap();
    let entries_before = count(&db, "journal_entry");
    let outcome = journal::reverse_entry(
        &db,
        &request("reverse-the-reversal", "hash"),
        &reversal,
        occurred_on(),
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Journal(JournalError::ReversalIsTerminal))
    ));
    assert_eq!(count(&db, "journal_entry"), entries_before);
    assert_eq!(
        journal::entry_state(&db, &original).unwrap(),
        EntryState::Reversed
    );
    assert_eq!(
        journal::entry_state(&db, &reversal).unwrap(),
        EntryState::Reversal
    );
}

#[test]
fn the_lifecycle_state_is_the_only_column_a_posted_journal_entry_may_change() {
    let db = books();
    let entry_id = posted_entry(&db);
    db.conn()
        .execute(
            "UPDATE journal_entry SET state = ?1 WHERE id = ?2",
            [EntryState::Reversed.as_str(), &entry_id],
        )
        .unwrap();
    let state: String = db
        .conn()
        .query_row(
            "SELECT state FROM journal_entry WHERE id = ?1",
            [&entry_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(state, EntryState::Reversed.as_str());
    let message = abort_message(
        &db,
        "UPDATE journal_entry SET state = 'standing', source = 'edited' WHERE id = ?1",
        &entry_id,
    );
    assert!(message.contains("immutable"), "{message}");
    let source: Option<String> = db
        .conn()
        .query_row(
            "SELECT source FROM journal_entry WHERE id = ?1",
            [&entry_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(source, None);
}

#[test]
fn each_journal_entry_state_is_allowed_and_any_other_name_is_rejected() {
    let db = books();
    for (index, state) in EntryState::ALL.into_iter().enumerate() {
        let id = format!("01JA00000000000000000003{index:02}");
        db.conn()
            .execute(
                "INSERT INTO journal_entry \
                 (id, practice_id, occurred_on, entered_at, entered_by, line_count, command_id, state) \
                 VALUES (?1, ?2, '2026-11-03', '2026-11-03T20:00:00.000Z', ?3, 2, ?4, ?5)",
                rusqlite::params![id, PRAKARI_PRACTICE, PRAKARI_ACTOR, COMMAND, state.as_str()],
            )
            .unwrap();
    }
    let rejected = db
        .conn()
        .execute(
            "INSERT INTO journal_entry \
             (id, practice_id, occurred_on, entered_at, entered_by, line_count, command_id, state) \
             VALUES ('01JA0000000000000000000399', ?1, '2026-11-03', '2026-11-03T20:00:00.000Z', ?2, 2, ?3, 'draft')",
            [PRAKARI_PRACTICE, PRAKARI_ACTOR, COMMAND],
        )
        .unwrap_err()
        .to_string();
    assert!(rejected.to_lowercase().contains("check"), "{rejected}");
}

#[test]
fn a_practice_has_one_account_per_role() {
    let db = books();
    let outcome = db.conn().execute(
        "INSERT INTO account (id, practice_id, role, name) VALUES ('X', ?1, 'bank', 'x')",
        [PRAKARI_PRACTICE],
    );
    assert!(outcome.is_ok());
    let duplicate = db.conn().execute(
        "INSERT INTO account (id, practice_id, role, name) VALUES ('Y', ?1, 'bank', 'y')",
        [PRAKARI_PRACTICE],
    );
    assert!(duplicate.is_err());
}
