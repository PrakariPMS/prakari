use std::cell::{Cell, RefCell};
use std::fs::OpenOptions;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, FixedOffset, Local, NaiveDateTime, TimeDelta};
use rusqlite::backup::Backup;
use rusqlite::{Connection, OpenFlags, Params, Row, ffi};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::migrations::{self, MigrationError, Step};
use crate::permissions;

const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
const SERVER_CACHE_SIZE_KIB: i32 = -16_384;
const AUTH_CACHE_SIZE_KIB: i32 = -2_048;
const SERVER_MMAP_BYTES: i64 = 67_108_864;
const DEFAULT_STMT_CACHE_CAPACITY: usize = 64;
const SERVER_STMT_CACHE_CAPACITY: usize = 128;
const AUTH_STMT_CACHE_CAPACITY: usize = 32;
const PRAKARI_SCHEMA: &str = include_str!("../schema/prakari/schema.sql");

pub use rusqlite::Error as DbError;

pub const SYSTEM_USER_ID: &str = "00000000000000000000000000";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clock {
    System,
    Fixed(DateTime<FixedOffset>),
    Offset(TimeDelta),
}

impl Clock {
    pub fn now(&self) -> DateTime<FixedOffset> {
        match self {
            Clock::System => Local::now().fixed_offset(),
            Clock::Fixed(instant) => *instant,
            Clock::Offset(delta) => Local::now().fixed_offset() + *delta,
        }
    }
}

#[derive(Debug, Clone)]
pub enum IdSource {
    Random,
    Descending { issued: Cell<u128> },
}

impl IdSource {
    pub fn descending() -> Self {
        IdSource::Descending {
            issued: Cell::new(0),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfflineMode {
    pub office_pc_id: String,
    pub skew_ms: i64,
    pub limit_ms: i64,
}

pub struct Db {
    conn: Connection,
    clock: Cell<Clock>,
    id_source: IdSource,
    share_root: Option<PathBuf>,
    offline_mode: RefCell<Option<Box<OfflineMode>>>,
    command_written: Cell<bool>,
    committed_commands: Cell<u64>,
    scorecard_cache: RefCell<Vec<(crate::analytics::ScorecardCacheKey, crate::analytics::PracticeScorecard)>>,
    scorecard_trends_cache: RefCell<Vec<(crate::analytics::ScorecardCacheKey, crate::analytics::PracticeScorecardTrends)>>,
    optimize_on_close: bool,
}

impl Db {
    pub fn open(path: impl AsRef<Path>, clock: Clock) -> rusqlite::Result<Self> {
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let db = Self::configured(Connection::open_with_flags(path, flags)?, clock)?;
        db.use_write_ahead_log()?;
        Ok(db)
    }

    pub fn open_ephemeral_demo(
        path: impl AsRef<Path>,
        clock: Clock,
    ) -> Result<Self, MigrationError> {
        let mut db = Self::open_prakari_connection(path.as_ref(), clock)?;
        migrations::require_current(&db.conn, migrations::STEPS)?;
        db.conn.pragma_update(None, "synchronous", "OFF")?;
        db.use_write_ahead_log()?;
        require_balanced_journal(&db.conn)?;
        db.optimize_on_open()?;
        Ok(db)
    }

    pub fn open_prakari(path: impl AsRef<Path>, clock: Clock) -> Result<Self, MigrationError> {
        let mut db = Self::open_prakari_connection(path.as_ref(), clock)?;
        migrations::require_current(&db.conn, migrations::STEPS)?;
        db.use_write_ahead_log()?;
        require_balanced_journal(&db.conn)?;
        db.optimize_on_open()?;
        Ok(db)
    }

    pub fn open_prakari_migrating(
        path: impl AsRef<Path>,
        clock: Clock,
        steps: &[Step],
    ) -> Result<Self, MigrationError> {
        let path = path.as_ref();
        let mut db = Self::open_prakari_connection(path, clock)?;
        let pending = migrations::pending(&db.conn, steps)?;
        if let Some(first) = pending.first() {
            let destination = pre_migration_copy(path, first.version);
            db.snapshot_to(&destination)
                .map_err(|failure| MigrationError::CopyFailed {
                    destination,
                    failure,
                })?;
        }
        db.use_write_ahead_log()?;
        migrations::run(&db, pending)?;
        require_balanced_journal(&db.conn)?;
        db.optimize_on_open()?;
        Ok(db)
    }

    pub fn snapshot_to(&self, destination: impl AsRef<Path>) -> rusqlite::Result<()> {
        let mut copy = Connection::open(destination)?;
        Backup::new(&self.conn, &mut copy)?.run_to_completion(i32::MAX, Duration::ZERO, None)?;
        copy.pragma_update_and_check(None, "journal_mode", "DELETE", |row| {
            row.get::<_, String>(0)
        })?;
        Ok(())
    }

    pub(crate) fn open_prakari_connection(path: &Path, clock: Clock) -> rusqlite::Result<Self> {
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        Self::configured_prakari(Connection::open_with_flags(path, flags)?, clock)
    }

    pub fn open_prakari_for_reading(
        path: impl AsRef<Path>,
        clock: Clock,
    ) -> Result<Self, MigrationError> {
        let db = Self::open_prakari_read_only(path.as_ref(), clock)?;
        migrations::require_current(&db.conn, migrations::STEPS)?;
        require_balanced_journal(&db.conn)?;
        Ok(db)
    }

    pub(crate) fn open_prakari_read_only(path: &Path, clock: Clock) -> rusqlite::Result<Self> {
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        Self::configured_prakari(Connection::open_with_flags(path, flags)?, clock)
    }

    pub fn report_reader(&self, path: &Path) -> rusqlite::Result<Self> {
        self.use_write_ahead_log()?;
        let mut reader = Self::open_prakari_read_only(path, self.clock.get())?;
        reader.share_root.clone_from(&self.share_root);
        Ok(reader)
    }

    pub fn auth_reader(&self, path: &Path) -> rusqlite::Result<Self> {
        self.use_write_ahead_log()?;
        let mut reader = Self::open_prakari_read_only(path, self.clock.get())?;
        reader.share_root.clone_from(&self.share_root);
        reader.tune_for_auth_reader()?;
        Ok(reader)
    }

    pub fn tune_for_server(&self) -> rusqlite::Result<()> {
        self.conn.pragma_update(None, "temp_store", "MEMORY")?;
        self.conn
            .pragma_update(None, "cache_size", SERVER_CACHE_SIZE_KIB)?;
        self.conn
            .pragma_update(None, "mmap_size", SERVER_MMAP_BYTES)?;
        self.conn
            .set_prepared_statement_cache_capacity(SERVER_STMT_CACHE_CAPACITY);
        Ok(())
    }

    fn tune_for_auth_reader(&self) -> rusqlite::Result<()> {
        self.conn.pragma_update(None, "temp_store", "MEMORY")?;
        self.conn
            .pragma_update(None, "cache_size", AUTH_CACHE_SIZE_KIB)?;
        self.conn
            .set_prepared_statement_cache_capacity(AUTH_STMT_CACHE_CAPACITY);
        Ok(())
    }

    pub fn memory_report_snapshot(&self) -> rusqlite::Result<Self> {
        let mut copy = Connection::open_in_memory()?;
        Backup::new(&self.conn, &mut copy)?.run_to_completion(i32::MAX, Duration::ZERO, None)?;
        let mut reader = Self::configured_prakari(copy, self.clock.get())?;
        reader.conn.pragma_update(None, "query_only", true)?;
        reader.share_root.clone_from(&self.share_root);
        Ok(reader)
    }

    pub fn snapshot_to_file(&self, destination: impl AsRef<Path>) -> rusqlite::Result<()> {
        let mut dest = Connection::open(destination)?;
        Backup::new(&self.conn, &mut dest)?.run_to_completion(i32::MAX, Duration::ZERO, None)?;
        Ok(())
    }

    pub fn restore_from_file(&mut self, source: impl AsRef<Path>) -> rusqlite::Result<()> {
        let src = Connection::open_with_flags(source, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        Backup::new(&src, &mut self.conn)?.run_to_completion(i32::MAX, Duration::ZERO, None)?;
        if self.optimize_on_close {
            run_optimize(&self.conn, 0x10003)?;
        }
        Ok(())
    }

    pub fn create_prakari_in_memory(clock: Clock) -> rusqlite::Result<Self> {
        let mut conn = Connection::open_in_memory()?;
        copy_schema_template_into(&mut conn)?;
        Self::configured_prakari(conn, clock)
    }

    pub fn create_prakari_file(path: impl AsRef<Path>, clock: Clock) -> rusqlite::Result<Self> {
        let path = path.as_ref();
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|failure| {
                rusqlite::Error::SqliteFailure(
                    ffi::Error::new(ffi::SQLITE_CANTOPEN),
                    Some(format!("cannot create {}: {failure}", path.display())),
                )
            })?;
        Self::open_new_prakari_file(path, clock).inspect_err(|_| {
            let _ = std::fs::remove_file(path);
        })
    }

    fn open_new_prakari_file(path: &Path, clock: Clock) -> rusqlite::Result<Self> {
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let db = Self::configured_prakari(Connection::open_with_flags(path, flags)?, clock)?;
        db.install_prakari_schema()?;
        Ok(db)
    }

    fn install_prakari_schema(&self) -> rusqlite::Result<()> {
        self.in_transaction(|db| {
            db.conn.execute_batch(PRAKARI_SCHEMA)?;
            migrations::stamp_latest(&db.conn)?;
            permissions::seed_role_templates(db)?;
            require_balanced_journal(&db.conn)
        })
    }

    fn configured_prakari(conn: Connection, clock: Clock) -> rusqlite::Result<Self> {
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "recursive_triggers", "ON")?;
        Self::configured(conn, clock)
    }

    fn configured(conn: Connection, clock: Clock) -> rusqlite::Result<Self> {
        conn.busy_timeout(BUSY_TIMEOUT)?;
        conn.pragma_update(None, "synchronous", "FULL")?;
        conn.set_prepared_statement_cache_capacity(DEFAULT_STMT_CACHE_CAPACITY);
        Ok(Self {
            conn,
            clock: Cell::new(clock),
            id_source: IdSource::Random,
            share_root: None,
            offline_mode: RefCell::new(None),
            command_written: Cell::new(false),
            committed_commands: Cell::new(0),
            scorecard_cache: RefCell::new(Vec::new()),
            scorecard_trends_cache: RefCell::new(Vec::new()),
            optimize_on_close: false,
        })
    }

    fn optimize_on_open(&mut self) -> rusqlite::Result<()> {
        run_optimize(&self.conn, 0x10003)?;
        self.optimize_on_close = true;
        Ok(())
    }

    pub(crate) fn begin_bulk_import_staging(&self) -> rusqlite::Result<()> {
        self.conn
            .set_prepared_statement_cache_capacity(SERVER_STMT_CACHE_CAPACITY);
        self.conn.execute_batch(
            "PRAGMA journal_mode = MEMORY;
             PRAGMA synchronous = OFF;
             PRAGMA temp_store = MEMORY;
             PRAGMA cache_size = -131072;",
        )
    }

    pub(crate) fn finish_bulk_import_staging(&self) -> rusqlite::Result<()> {
        require_balanced_journal(&self.conn)?;
        run_optimize(&self.conn, 0x10003)?;
        self.conn.execute_batch(
            "PRAGMA synchronous = FULL;
             PRAGMA journal_mode = DELETE;",
        )
    }

    fn use_write_ahead_log(&self) -> rusqlite::Result<()> {
        let mode: String =
            self.conn
                .pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0))?;
        if mode == "wal" {
            return Ok(());
        }
        Err(rusqlite::Error::SqliteFailure(
            ffi::Error::new(ffi::SQLITE_CANTOPEN),
            Some(format!(
                "journal_mode stayed {mode} instead of switching to wal"
            )),
        ))
    }

    pub(crate) fn query_cached_all<T, P, F>(
        &self,
        sql: &str,
        params: P,
        f: F,
    ) -> rusqlite::Result<Vec<T>>
    where
        P: Params,
        F: FnMut(&Row<'_>) -> rusqlite::Result<T>,
    {
        let mut statement = self.conn.prepare_cached(sql)?;
        let rows = statement.query_map(params, f)?;
        rows.collect()
    }

    pub fn in_transaction<T, E>(&self, operation: impl FnOnce(&Db) -> Result<T, E>) -> Result<T, E>
    where
        E: From<rusqlite::Error>,
    {
        let nested = !self.conn.is_autocommit();
        let prior_written = self.command_written.get();
        self.conn.execute_batch("SAVEPOINT in_transaction")?;
        match panic::catch_unwind(AssertUnwindSafe(|| operation(self))) {
            Ok(Ok(value)) => match self.conn.execute_batch("RELEASE in_transaction") {
                Ok(()) => {
                    if !nested && self.command_written.replace(false) {
                        self.committed_commands
                            .set(self.committed_commands.get() + 1);
                    }
                    Ok(value)
                }
                Err(release_failure) => {
                    self.command_written.set(prior_written);
                    self.roll_back(nested)?;
                    Err(release_failure.into())
                }
            },
            Ok(Err(failure)) => {
                self.command_written.set(prior_written);
                self.roll_back(nested)?;
                Err(failure)
            }
            Err(panic_payload) => {
                self.command_written.set(prior_written);
                self.roll_back(nested)
                    .expect("rolling back after a panic must succeed");
                panic::resume_unwind(panic_payload)
            }
        }
    }

    pub(crate) fn mark_command_written(&self) {
        self.command_written.set(true);
    }

    pub fn committed_commands(&self) -> u64 {
        self.committed_commands.get()
    }

    pub(crate) fn scorecard_cache_get(
        &self,
        key: &crate::analytics::ScorecardCacheKey,
    ) -> Option<crate::analytics::PracticeScorecard> {
        let cache = self.scorecard_cache.borrow();
        cache
            .iter()
            .find(|(existing, _)| existing == key)
            .map(|(_, value)| value.clone())
    }

    pub(crate) fn scorecard_cache_put(
        &self,
        key: crate::analytics::ScorecardCacheKey,
        value: crate::analytics::PracticeScorecard,
    ) {
        const MAX_SCORECARD_CACHE_ENTRIES: usize = 16;
        let mut cache = self.scorecard_cache.borrow_mut();
        if let Some(pos) = cache.iter().position(|(existing, _)| existing == &key) {
            cache[pos].1 = value;
            return;
        }
        if cache.len() >= MAX_SCORECARD_CACHE_ENTRIES {
            cache.remove(0);
        }
        cache.push((key, value));
    }

    pub(crate) fn scorecard_trends_cache_get(
        &self,
        key: &crate::analytics::ScorecardCacheKey,
    ) -> Option<crate::analytics::PracticeScorecardTrends> {
        let cache = self.scorecard_trends_cache.borrow();
        cache
            .iter()
            .find(|(existing, _)| existing == key)
            .map(|(_, value)| value.clone())
    }

    pub(crate) fn scorecard_trends_cache_put(
        &self,
        key: crate::analytics::ScorecardCacheKey,
        value: crate::analytics::PracticeScorecardTrends,
    ) {
        const MAX_SCORECARD_CACHE_ENTRIES: usize = 16;
        let mut cache = self.scorecard_trends_cache.borrow_mut();
        if let Some(pos) = cache.iter().position(|(existing, _)| existing == &key) {
            cache[pos].1 = value;
            return;
        }
        if cache.len() >= MAX_SCORECARD_CACHE_ENTRIES {
            cache.remove(0);
        }
        cache.push((key, value));
    }

    pub fn latest_domain_event_cursor(&self) -> rusqlite::Result<i64> {
        self.conn.query_row(
            "SELECT COALESCE(MAX(cursor), 0) FROM domain_event",
            [],
            |row| row.get(0),
        )
    }

    fn roll_back(&self, nested: bool) -> rusqlite::Result<()> {
        if self.conn.is_autocommit() {
            assert!(
                !nested,
                "SQLite rolled back the enclosing transaction, so continuing it would commit partial work"
            );
            return Ok(());
        }
        self.conn
            .execute_batch("ROLLBACK TO in_transaction; RELEASE in_transaction")
    }

    pub fn conn(&self) -> &Connection {
        &self.conn
    }

    pub fn clock(&self) -> Clock {
        self.clock.get()
    }

    pub fn set_clock(&mut self, clock: Clock) {
        self.clock.set(clock);
    }

    pub fn replace_clock(&self, clock: Clock) {
        self.clock.set(clock);
    }

    pub fn at_instant<T>(&self, instant: DateTime<FixedOffset>, run: impl FnOnce(&Db) -> T) -> T {
        let before = self.clock.replace(Clock::Fixed(instant));
        let result = run(self);
        self.clock.set(before);
        result
    }

    pub fn set_id_source(&mut self, id_source: IdSource) {
        self.id_source = id_source;
    }

    pub fn id_source(&self) -> &IdSource {
        &self.id_source
    }

    pub fn set_share_root(&mut self, root: PathBuf) {
        self.share_root = Some(root);
    }

    pub fn share_root(&self) -> Option<&Path> {
        self.share_root.as_deref()
    }

    pub fn now_utc(&self) -> NaiveDateTime {
        self.clock.get().now().naive_utc()
    }

    pub fn set_offline_mode(&self, mode: Option<OfflineMode>) {
        *self.offline_mode.borrow_mut() = mode.map(Box::new);
    }

    pub fn offline_mode(&self) -> Option<OfflineMode> {
        self.offline_mode.borrow().as_deref().cloned()
    }
}

impl Drop for Db {
    fn drop(&mut self) {
        if self.optimize_on_close && !std::thread::panicking() && self.conn.is_autocommit() {
            let _ = run_optimize(&self.conn, 0x0003);
        }
    }
}

/// Runs `PRAGMA optimize` in dry-run mode (bit `0x0001` set) and executes each
/// returned `ANALYZE` statement directly without SQLite's automatic 400-row
/// `analysis_limit`, preventing skewed leading index keys from poisoning
/// `sqlite_stat1` after bulk imports or seeds.
fn run_optimize(conn: &Connection, dry_run_mask: u32) -> rusqlite::Result<()> {
    let mut statement = conn.prepare(&format!("PRAGMA optimize(0x{dry_run_mask:x})"))?;
    let actions: Vec<String> = statement
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    drop(statement);
    for sql in actions {
        conn.execute_batch(&sql)?;
    }
    Ok(())
}

fn copy_schema_template_into(dest: &mut Connection) -> rusqlite::Result<()> {
    thread_local! {
        static SCHEMA_TEMPLATE: RefCell<Option<Db>> = const { RefCell::new(None) };
    }
    SCHEMA_TEMPLATE.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            let db = Db::configured_prakari(Connection::open_in_memory()?, Clock::System)?;
            db.install_prakari_schema()?;
            *slot = Some(db);
        }
        let template = slot.as_ref().expect("schema template initialized");
        Backup::new(template.conn(), dest)?.run_to_completion(i32::MAX, Duration::ZERO, None)?;
        Ok(())
    })
}

fn pre_migration_copy(path: &Path, first_pending_version: i64) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(format!(".pre-v{first_pending_version}"));
    PathBuf::from(name)
}

pub(crate) fn to_json<T: Serialize + ?Sized>(value: &T) -> rusqlite::Result<String> {
    serde_json::to_string(value)
        .map_err(|failure| rusqlite::Error::ToSqlConversionFailure(Box::new(failure)))
}

pub(crate) fn from_json<T: DeserializeOwned>(json: &str) -> rusqlite::Result<T> {
    serde_json::from_str(json).map_err(|failure| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(failure))
    })
}

pub(crate) fn require_balanced_journal(conn: &Connection) -> rusqlite::Result<()> {
    let mut statement =
        conn.prepare("SELECT entry_id FROM unbalanced_entries ORDER BY entry_id")?;
    let entry_ids = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if entry_ids.is_empty() {
        return Ok(());
    }
    Err(rusqlite::Error::SqliteFailure(
        ffi::Error::new(ffi::SQLITE_CORRUPT),
        Some(format!(
            "unbalanced journal entries: {}",
            entry_ids.join(", ")
        )),
    ))
}
