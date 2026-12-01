use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::common::{TempDir, TempPath, unique_temp_dir};

use prakari::db::{Clock, Db};
use prakari::migrations::{self, Change, MigrationError, STEPS, Step};
use rusqlite::{Connection, OpenFlags};

const SCHEMA: &str = include_str!("../../schema/prakari/schema.sql");
const TIMEZONE_CHECK: &str = " CHECK (timezone <> '')";
const FIRST_RELEASE_SCHEMA: &str = "schema/prakari/released/v1.sql";
const FIRST_RELEASE_FIXTURE: &str = "schema/prakari/released/v1.sqlite";

const fn sql(version: i64, text: &'static str) -> Step {
    Step {
        version,
        change: Change::Sql(text),
        rebuilds_tables: false,
    }
}

const fn rebuild(version: i64, text: &'static str) -> Step {
    Step {
        version,
        change: Change::Sql(text),
        rebuilds_tables: true,
    }
}

const LOG_ONE: Step = sql(
    1,
    "CREATE TABLE migration_probe_log (version INTEGER NOT NULL) STRICT;
     INSERT INTO migration_probe_log VALUES (1);",
);
const LOG_TWO: Step = sql(2, "INSERT INTO migration_probe_log VALUES (2);");
const LOG_THREE: Step = sql(3, "INSERT INTO migration_probe_log VALUES (3);");
const LOG_FOUR: Step = sql(4, "INSERT INTO migration_probe_log VALUES (4);");
const HALF_DONE_THEN_FAILS: Step = sql(
    3,
    "CREATE TABLE migration_probe_partial (id INTEGER PRIMARY KEY) STRICT;
     INSERT INTO migration_probe_missing VALUES (3);",
);

const PARENT_AND_CHILD: Step = sql(
    1,
    "CREATE TABLE probe_parent (id TEXT PRIMARY KEY) STRICT, WITHOUT ROWID;
     CREATE TABLE probe_child (
       id TEXT PRIMARY KEY,
       parent_id TEXT NOT NULL REFERENCES probe_parent (id)
     ) STRICT, WITHOUT ROWID;
     CREATE INDEX probe_child_parent ON probe_child (parent_id);
     INSERT INTO probe_parent VALUES ('kept'), ('referenced');
     INSERT INTO probe_child VALUES ('child', 'referenced');",
);
const REBUILD_KEEPING_EVERY_PARENT: Step = rebuild(
    2,
    "CREATE TABLE probe_parent_next (
       id TEXT PRIMARY KEY,
       label TEXT NOT NULL DEFAULT ''
     ) STRICT, WITHOUT ROWID;
     INSERT INTO probe_parent_next (id) SELECT id FROM probe_parent;
     DROP TABLE probe_parent;
     ALTER TABLE probe_parent_next RENAME TO probe_parent;",
);
const REBUILD_LOSING_A_REFERENCED_PARENT: Step = rebuild(
    2,
    "CREATE TABLE probe_parent_next (
       id TEXT PRIMARY KEY,
       label TEXT NOT NULL DEFAULT ''
     ) STRICT, WITHOUT ROWID;
     INSERT INTO probe_parent_next (id) SELECT id FROM probe_parent WHERE id = 'kept';
     DROP TABLE probe_parent;
     ALTER TABLE probe_parent_next RENAME TO probe_parent;",
);
const ORPHAN_CHILD_WITHOUT_REBUILD: Step = sql(
    2,
    "INSERT INTO probe_child VALUES ('orphan', 'no such parent');",
);

const COPY_SEEN_BY_THE_FIRST_STEP: Step = Step {
    version: 1,
    change: Change::Function(record_the_copy_seen_by_the_first_step),
    rebuilds_tables: false,
};
const RENAME_THE_PRACTICE: Step = sql(2, "UPDATE practice SET name = 'After';");

const RESTORE_THE_TIMEZONE_CHECK: Step = rebuild(
    1,
    "CREATE TABLE building_next (
       id TEXT PRIMARY KEY,
       street TEXT NOT NULL,
       city TEXT NOT NULL,
       region TEXT NOT NULL,
       postal_code TEXT NOT NULL,
       timezone TEXT NOT NULL CHECK (timezone <> '')
     ) STRICT, WITHOUT ROWID;
     INSERT INTO building_next SELECT id, street, city, region, postal_code, timezone FROM building;
     DROP TABLE building;
     ALTER TABLE building_next RENAME TO building;",
);
const CHECK_THE_WRONG_COLUMN: Step = rebuild(
    1,
    "CREATE TABLE building_next (
       id TEXT PRIMARY KEY,
       street TEXT NOT NULL,
       city TEXT NOT NULL CHECK (city <> ''),
       region TEXT NOT NULL,
       postal_code TEXT NOT NULL,
       timezone TEXT NOT NULL
     ) STRICT, WITHOUT ROWID;
     INSERT INTO building_next SELECT id, street, city, region, postal_code, timezone FROM building;
     DROP TABLE building;
     ALTER TABLE building_next RENAME TO building;",
);

fn record_the_copy_seen_by_the_first_step(db: &Db) -> rusqlite::Result<()> {
    let main = db.conn().path().unwrap_or_default().to_string();
    let copy =
        Connection::open_with_flags(format!("{main}.pre-v1"), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let copy_version: i64 = copy.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    let copy_practice: String =
        copy.query_row("SELECT name FROM practice", [], |row| row.get(0))?;
    db.conn().execute_batch(
        "CREATE TABLE migration_probe_copy (version INTEGER NOT NULL, practice TEXT NOT NULL) STRICT",
    )?;
    db.conn().execute(
        "INSERT INTO migration_probe_copy VALUES (?1, ?2)",
        rusqlite::params![copy_version, copy_practice],
    )?;
    Ok(())
}

fn directory(name: &str) -> TempDir {
    unique_temp_dir(&format!("migrations_{name}"))
}

fn fresh_file(name: &str) -> TempPath {
    let path = directory(name).file("office.sqlite");
    drop(Db::create_prakari_file(&path, Clock::System).unwrap());
    path
}

fn open(path: &Path) -> Connection {
    Connection::open(path).unwrap()
}

fn version(path: &Path) -> i64 {
    open(path)
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap()
}

fn set_version(path: &Path, version: i64) {
    open(path)
        .pragma_update(None, "user_version", version)
        .unwrap();
}

fn texts(path: &Path, query: &str) -> Vec<String> {
    let conn = open(path);
    let mut statement = conn.prepare(query).unwrap();
    statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<String>>>()
        .unwrap()
}

fn numbers(path: &Path, query: &str) -> Vec<i64> {
    let conn = open(path);
    let mut statement = conn.prepare(query).unwrap();
    statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<i64>>>()
        .unwrap()
}

fn has_table(path: &Path, table: &str) -> bool {
    !texts(
        path,
        &format!("SELECT name FROM sqlite_master WHERE type = 'table' AND name = '{table}'"),
    )
    .is_empty()
}

fn table_sql(path: &Path, table: &str) -> String {
    texts(
        path,
        &format!("SELECT sql FROM sqlite_master WHERE type = 'table' AND name = '{table}'"),
    )
    .concat()
}

fn copy_path(path: &Path, version: i64) -> PathBuf {
    beside(path, &format!(".pre-v{version}"))
}

fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

fn copies_beside(path: &Path) -> Vec<String> {
    let directory = path.parent().unwrap();
    let mut names: Vec<String> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(".pre-v"))
        .collect();
    names.sort();
    names
}

fn migrate(path: &Path, steps: &[Step]) -> Result<Db, MigrationError> {
    Db::open_prakari_migrating(path, Clock::System, steps)
}

fn refusal(outcome: Result<Db, MigrationError>) -> MigrationError {
    outcome.err().expect("the migration must be refused")
}

fn logged(path: &Path) -> Vec<i64> {
    numbers(
        path,
        "SELECT version FROM migration_probe_log ORDER BY rowid",
    )
}

fn normalized(sql: &str) -> String {
    let mut tokens = Vec::new();
    let mut characters = sql.chars().peekable();
    while let Some(character) = characters.next() {
        if character.is_whitespace() {
            continue;
        }
        if character == '\'' {
            let mut literal = String::from('\'');
            while let Some(next) = characters.next() {
                literal.push(next);
                if next == '\'' && characters.peek() != Some(&'\'') {
                    break;
                }
                if next == '\'' {
                    literal.extend(characters.next());
                }
            }
            tokens.push(literal);
        } else if character == '"' {
            let quoted: String = characters
                .by_ref()
                .take_while(|next| *next != '"')
                .collect();
            tokens.push(quoted.to_lowercase());
        } else if character.is_alphanumeric() || character == '_' {
            let mut word = character.to_lowercase().collect::<String>();
            while let Some(next) = characters.next_if(|next| next.is_alphanumeric() || *next == '_')
            {
                word.extend(next.to_lowercase());
            }
            tokens.push(word);
        } else {
            tokens.push(character.to_string());
        }
    }
    tokens.join(" ")
}

type SchemaObjects = BTreeMap<(String, String), (String, String)>;

fn schema_objects(conn: &Connection) -> SchemaObjects {
    let mut statement = conn
        .prepare(
            "SELECT type, name, tbl_name, sql FROM sqlite_master \
             WHERE substr(name, 1, 7) <> 'sqlite_'",
        )
        .unwrap();
    statement
        .query_map([], |row| {
            let sql: Option<String> = row.get(3)?;
            Ok((
                (row.get(0)?, row.get(1)?),
                (row.get(2)?, normalized(&sql.unwrap_or_default())),
            ))
        })
        .unwrap()
        .collect::<rusqlite::Result<SchemaObjects>>()
        .unwrap()
}

fn drift_from_schema_sql(migrated: &Connection) -> Vec<String> {
    let current = Db::create_prakari_in_memory(Clock::System).unwrap();
    let expected = schema_objects(current.conn());
    let actual = schema_objects(migrated);
    expected
        .keys()
        .chain(actual.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|key| expected.get(*key) != actual.get(*key))
        .map(|(kind, name)| format!("{kind} {name}"))
        .collect()
}

fn first_released_schema() -> String {
    assert!(
        SCHEMA.contains(TIMEZONE_CHECK),
        "the stand-in for the first released schema removes the building timezone check"
    );
    SCHEMA.replacen(TIMEZONE_CHECK, "", 1)
}

fn schema_file(name: &str, schema: &str) -> TempPath {
    let path = directory(name).file("released.sqlite");
    open(&path).execute_batch(schema).unwrap();
    path
}

fn released_schema_file(name: &str) -> TempPath {
    schema_file(name, &first_released_schema())
}

fn workspace_path(relative: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(relative)
}

fn stored_database_from_the_released_version(name: &str) -> TempPath {
    let path = released_schema_file(name);
    open(&path)
        .execute_batch(
            "INSERT INTO practice (id, name, timezone) VALUES ('P', 'Synthetic Dental', 'America/Denver');
             INSERT INTO building (id, street, city, region, postal_code, timezone)
               VALUES ('B', '1 Main Street', 'Denver', 'CO', '80202', 'America/Denver');
             INSERT INTO office (id, practice_id, building_id, name)
               VALUES ('O', 'P', 'B', 'Office');",
        )
        .unwrap();
    path
}

fn released_schema_drift(name: &str, steps: &[Step]) -> Vec<String> {
    released_schema_drift_of(name, &first_released_schema(), steps)
}

fn released_schema_drift_of(name: &str, schema: &str, steps: &[Step]) -> Vec<String> {
    let path = schema_file(name, schema);
    let db = migrate(&path, steps).unwrap();
    drift_from_schema_sql(db.conn())
}

fn stored_database_drift(name: &str, steps: &[Step]) -> Vec<String> {
    let path = stored_database_from_the_released_version(name);
    let drift = migrated_database_drift(&path, steps);
    assert_eq!(
        texts(
            &path,
            "SELECT building.timezone FROM office JOIN building ON building.id = office.building_id"
        ),
        ["America/Denver"]
    );
    drift
}

fn migrated_database_drift(path: &Path, steps: &[Step]) -> Vec<String> {
    let db = migrate(path, steps).unwrap();
    let drift = drift_from_schema_sql(db.conn());
    drop(db);
    assert_eq!(version(path), migrations::latest_version(steps));
    assert!(texts(path, "SELECT \"table\" FROM pragma_foreign_key_check").is_empty());
    drift
}

fn require_committed_first_release() -> (String, PathBuf) {
    let missing = [FIRST_RELEASE_SCHEMA, FIRST_RELEASE_FIXTURE]
        .into_iter()
        .filter(|relative| !workspace_path(relative).is_file())
        .collect::<Vec<_>>();
    assert!(
        missing.is_empty(),
        "migrations::STEPS is not empty, so commit the first released schema and a fixture database from that version: {FIRST_RELEASE_SCHEMA} and {FIRST_RELEASE_FIXTURE} (missing: {})",
        missing.join(", ")
    );
    (
        fs::read_to_string(workspace_path(FIRST_RELEASE_SCHEMA)).unwrap(),
        workspace_path(FIRST_RELEASE_FIXTURE),
    )
}

#[test]
fn pending_steps_run_in_order_starting_after_the_stored_version() {
    let path = fresh_file("in_order");
    drop(migrate(&path, &[LOG_ONE, LOG_TWO]).unwrap());
    assert_eq!(version(&path), 2);
    drop(migrate(&path, &[LOG_ONE, LOG_TWO, LOG_THREE, LOG_FOUR]).unwrap());
    assert_eq!(logged(&path), [1, 2, 3, 4]);
    assert_eq!(version(&path), 4);
}

#[test]
fn a_failing_step_rolls_back_only_itself_leaves_the_previous_version_and_stops() {
    let path = fresh_file("failing_step");
    let failure = refusal(migrate(
        &path,
        &[LOG_ONE, LOG_TWO, HALF_DONE_THEN_FAILS, LOG_FOUR],
    ));
    assert!(
        matches!(failure, MigrationError::StepFailed { version: 3, .. }),
        "{failure:?}"
    );
    assert_eq!(version(&path), 2);
    assert_eq!(logged(&path), [1, 2]);
    assert!(!has_table(&path, "migration_probe_partial"));
}

#[test]
fn the_pre_migration_copy_exists_before_the_first_step_and_holds_the_old_version() {
    let path = fresh_file("copy_before_first_step");
    open(&path)
        .execute(
            "INSERT INTO practice (id, name, timezone) VALUES ('P', 'Before', 'America/Denver')",
            [],
        )
        .unwrap();
    drop(migrate(&path, &[COPY_SEEN_BY_THE_FIRST_STEP, RENAME_THE_PRACTICE]).unwrap());
    assert_eq!(
        texts(
            &path,
            "SELECT version || ' ' || practice FROM migration_probe_copy"
        ),
        ["0 Before"]
    );
    assert_eq!(texts(&path, "SELECT name FROM practice"), ["After"]);
    assert_eq!(version(&path), 2);
    let copy = copy_path(&path, 1);
    assert_eq!(copies_beside(&path), ["office.sqlite.pre-v1"]);
    let reopened = Connection::open_with_flags(&copy, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let integrity: String = reopened
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .unwrap();
    assert_eq!(integrity, "ok");
    drop(reopened);
    assert_eq!(version(&copy), 0);
    assert_eq!(texts(&copy, "SELECT name FROM practice"), ["Before"]);
    assert!(!has_table(&copy, "migration_probe_copy"));
}

#[test]
fn a_database_already_at_the_latest_step_opens_without_a_copy() {
    let path = fresh_file("current_without_copy");
    drop(migrate(&path, &[LOG_ONE]).unwrap());
    fs::remove_file(copy_path(&path, 1)).unwrap();
    drop(migrate(&path, &[LOG_ONE]).unwrap());
    assert!(copies_beside(&path).is_empty());
    assert_eq!(logged(&path), [1]);
}

#[test]
fn a_pre_migration_copy_that_cannot_be_written_stops_before_any_step_runs() {
    let path = fresh_file("copy_fails");
    fs::create_dir(copy_path(&path, 1)).unwrap();
    let before = fs::read(&path).unwrap();
    let failure = refusal(migrate(&path, &[LOG_ONE]));
    assert!(
        matches!(failure, MigrationError::CopyFailed { .. }),
        "{failure:?}"
    );
    let after = fs::read(&path).unwrap();
    assert_eq!(
        &after[18..20],
        &before[18..20],
        "journal mode changed before the pre-migration copy was written"
    );
    assert!(
        !beside(&path, "-wal").exists(),
        "a write-ahead log was created before the pre-migration copy was written"
    );
    assert!(
        !beside(&path, "-shm").exists(),
        "a shared-memory file was created before the pre-migration copy was written"
    );
    assert!(
        after == before,
        "the database changed before the pre-migration copy was written"
    );
    assert_eq!(version(&path), 0);
    assert!(!has_table(&path, "migration_probe_log"));
}

#[test]
fn a_database_newer_than_the_steps_is_refused_and_left_byte_for_byte_unchanged() {
    let path = fresh_file("newer");
    set_version(&path, 3);
    let before = fs::read(&path).unwrap();
    let failure = refusal(migrate(&path, &[LOG_ONE, LOG_TWO]));
    assert!(
        matches!(
            failure,
            MigrationError::NewerThanBinary {
                found: 3,
                latest: 2
            }
        ),
        "{failure:?}"
    );
    assert_eq!(fs::read(&path).unwrap(), before);
    assert!(copies_beside(&path).is_empty());
}

#[test]
fn steps_not_numbered_upward_are_refused_before_any_runs() {
    let path = fresh_file("out_of_order");
    let failure = refusal(migrate(&path, &[LOG_ONE, LOG_THREE, LOG_TWO]));
    assert!(
        matches!(failure, MigrationError::StepsOutOfOrder { version: 2 }),
        "{failure:?}"
    );
    assert_eq!(version(&path), 0);
    assert!(!has_table(&path, "migration_probe_log"));
}

#[test]
fn a_rebuild_step_runs_with_foreign_keys_off_and_turns_them_back_on() {
    let path = fresh_file("rebuild_keeps_parents");
    let db = migrate(&path, &[PARENT_AND_CHILD, REBUILD_KEEPING_EVERY_PARENT]).unwrap();
    let enforced: i64 = db
        .conn()
        .query_row("PRAGMA foreign_keys", [], |row| row.get(0))
        .unwrap();
    assert_eq!(enforced, 1);
    drop(db);
    assert_eq!(version(&path), 2);
    assert_eq!(
        texts(&path, "SELECT id FROM probe_parent ORDER BY id"),
        ["kept", "referenced"]
    );
    assert!(table_sql(&path, "probe_parent").contains("label"));
}

#[test]
fn a_rebuild_step_that_leaves_a_dangling_foreign_key_is_refused_and_rolled_back() {
    let path = fresh_file("rebuild_dangles");
    drop(migrate(&path, &[PARENT_AND_CHILD]).unwrap());
    let parent_before = table_sql(&path, "probe_parent");
    let failure = refusal(migrate(
        &path,
        &[PARENT_AND_CHILD, REBUILD_LOSING_A_REFERENCED_PARENT],
    ));
    assert!(
        matches!(
            &failure,
            MigrationError::DanglingForeignKeys { version: 2, tables } if tables == &["probe_child"]
        ),
        "{failure:?}"
    );
    assert_eq!(version(&path), 1);
    assert_eq!(table_sql(&path, "probe_parent"), parent_before);
    assert_eq!(
        texts(&path, "SELECT id FROM probe_parent ORDER BY id"),
        ["kept", "referenced"]
    );
    assert!(!has_table(&path, "probe_parent_next"));
}

#[test]
fn a_step_that_is_not_a_rebuild_runs_with_foreign_keys_enforced() {
    let path = fresh_file("plain_step_enforces_keys");
    let failure = refusal(migrate(
        &path,
        &[PARENT_AND_CHILD, ORPHAN_CHILD_WITHOUT_REBUILD],
    ));
    assert!(
        matches!(failure, MigrationError::StepFailed { version: 2, .. }),
        "{failure:?}"
    );
    assert_eq!(version(&path), 1);
}

#[test]
fn the_balanced_journal_check_runs_after_the_steps() {
    let path = fresh_file("journal_after_steps");
    let unbalanced = sql(
        1,
        "INSERT INTO practice (id, name, timezone) VALUES ('P', 'Practice', 'America/Denver');
         INSERT INTO user (id, name) VALUES ('U', 'User');
         INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at)
           VALUES ('C', 'U', 'post', 'k', 'h', '', '2026-11-03T20:00:00.000Z');
         INSERT INTO journal_entry (id, practice_id, occurred_on, entered_at, entered_by, line_count, command_id)
           VALUES ('E-AFTER-STEP', 'P', '2026-11-03', '2026-11-03T20:00:00.000Z', 'U', 2, 'C');",
    );
    let failure = refusal(migrate(&path, &[unbalanced]));
    assert!(failure.to_string().contains("E-AFTER-STEP"), "{failure}");
}

#[test]
fn the_current_check_refuses_a_database_behind_or_ahead_of_the_steps() {
    let db = Db::create_prakari_in_memory(Clock::System).unwrap();
    let steps = [LOG_ONE, LOG_TWO];
    db.conn().pragma_update(None, "user_version", 1).unwrap();
    assert!(matches!(
        migrations::require_current(db.conn(), &steps),
        Err(MigrationError::Behind {
            found: 1,
            latest: 2
        })
    ));
    db.conn().pragma_update(None, "user_version", 3).unwrap();
    assert!(matches!(
        migrations::require_current(db.conn(), &steps),
        Err(MigrationError::NewerThanBinary {
            found: 3,
            latest: 2
        })
    ));
    db.conn().pragma_update(None, "user_version", 2).unwrap();
    assert!(migrations::require_current(db.conn(), &steps).is_ok());
}

#[test]
fn opening_a_database_at_another_version_without_migrating_is_refused_and_writes_nothing() {
    let path = fresh_file("open_refuses_mismatch");
    set_version(&path, migrations::latest_version(STEPS) + 1);
    let before = fs::read(&path).unwrap();
    let failure = Db::open_prakari(&path, Clock::System)
        .err()
        .expect("a mismatched version must be refused");
    assert!(
        matches!(failure, MigrationError::NewerThanBinary { .. }),
        "{failure:?}"
    );
    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn a_new_database_starts_at_the_latest_compiled_step() {
    let path = fresh_file("new_at_latest");
    assert_eq!(version(&path), migrations::latest_version(STEPS));
    let db = Db::create_prakari_in_memory(Clock::System).unwrap();
    assert!(migrations::require_current(db.conn(), STEPS).is_ok());
}

#[test]
fn a_snapshot_includes_writes_still_in_the_write_ahead_log() {
    let path = fresh_file("snapshot_sees_wal");
    let db = Db::open_prakari(&path, Clock::System).unwrap();
    db.conn()
        .execute(
            "INSERT INTO practice (id, name, timezone) VALUES ('P', 'Uncheckpointed', 'America/Denver')",
            [],
        )
        .unwrap();
    let file_copy = path.with_extension("file_copy");
    fs::copy(&path, &file_copy).unwrap();
    let snapshot = path.with_extension("snapshot");
    db.snapshot_to(&snapshot).unwrap();
    drop(db);
    assert!(texts(&file_copy, "SELECT name FROM practice").is_empty());
    assert_eq!(
        texts(&snapshot, "SELECT name FROM practice"),
        ["Uncheckpointed"]
    );
}

#[test]
fn every_step_applied_to_the_first_released_schema_reproduces_schema_sql() {
    assert!(released_schema_drift("released_schema", &[RESTORE_THE_TIMEZONE_CHECK]).is_empty());
}

#[test]
fn a_step_that_drifts_from_schema_sql_fails_the_released_schema_comparison() {
    assert_eq!(
        released_schema_drift("released_schema_drift", &[CHECK_THE_WRONG_COLUMN]),
        ["table building"]
    );
}

#[test]
fn the_released_schema_without_its_steps_differs_from_schema_sql() {
    assert_eq!(
        released_schema_drift("released_schema_unmigrated", &[]),
        ["table building"]
    );
}

#[test]
fn a_stored_database_from_the_released_version_migrates_to_schema_sql() {
    assert!(stored_database_drift("stored_database", &[RESTORE_THE_TIMEZONE_CHECK]).is_empty());
}

#[test]
fn a_stored_database_migrated_by_a_drifting_step_does_not_match_schema_sql() {
    assert_eq!(
        stored_database_drift("stored_database_drift", &[CHECK_THE_WRONG_COLUMN]),
        ["table building"]
    );
}

#[test]
fn a_non_empty_step_list_is_checked_against_the_committed_first_release() {
    if std::hint::black_box(STEPS).is_empty() {
        return;
    }
    let (schema, fixture) = require_committed_first_release();
    let schema_drift = released_schema_drift_of("committed_first_release", &schema, STEPS);
    let stored = directory("committed_first_release_fixture").file("office.sqlite");
    fs::copy(&fixture, &stored).unwrap();
    let fixture_drift = migrated_database_drift(&stored, STEPS);
    assert!(
        schema_drift.is_empty() && fixture_drift.is_empty(),
        "applying migrations::STEPS to {FIRST_RELEASE_SCHEMA} drifted: {schema_drift:?}; migrating {FIRST_RELEASE_FIXTURE} drifted: {fixture_drift:?}"
    );
}
