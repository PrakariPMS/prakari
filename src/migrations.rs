use std::cmp::Ordering;
use std::fmt;
use std::path::PathBuf;

use rusqlite::Connection;

use crate::db::Db;

pub const STEPS: &[Step] = &[];

const BASELINE_VERSION: i64 = 0;

pub enum Change {
    Sql(&'static str),
    Function(fn(&Db) -> rusqlite::Result<()>),
}

pub struct Step {
    pub version: i64,
    pub change: Change,
    pub rebuilds_tables: bool,
}

#[derive(Debug)]
pub enum MigrationError {
    NewerThanBinary {
        found: i64,
        latest: i64,
    },
    Behind {
        found: i64,
        latest: i64,
    },
    StepsOutOfOrder {
        version: i64,
    },
    CopyFailed {
        destination: PathBuf,
        failure: rusqlite::Error,
    },
    StepFailed {
        version: i64,
        failure: rusqlite::Error,
    },
    DanglingForeignKeys {
        version: i64,
        tables: Vec<String>,
    },
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for MigrationError {
    fn from(failure: rusqlite::Error) -> Self {
        MigrationError::Database(failure)
    }
}

impl fmt::Display for MigrationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MigrationError::NewerThanBinary { found, latest } => write!(
                formatter,
                "the database is at schema version {found}, newer than this binary's version {latest}; run the release that wrote it"
            ),
            MigrationError::Behind { found, latest } => write!(
                formatter,
                "the database is at schema version {found}, older than this binary's version {latest}; start prakari-server once to migrate it"
            ),
            MigrationError::StepsOutOfOrder { version } => write!(
                formatter,
                "migration step {version} is not numbered above the step before it"
            ),
            MigrationError::CopyFailed {
                destination,
                failure,
            } => write!(
                formatter,
                "cannot copy the database to {} before migrating: {failure}",
                destination.display()
            ),
            MigrationError::StepFailed { version, failure } => write!(
                formatter,
                "migration step {version} failed and was rolled back: {failure}"
            ),
            MigrationError::DanglingForeignKeys { version, tables } => write!(
                formatter,
                "migration step {version} left dangling foreign keys in {} and was rolled back",
                tables.join(", ")
            ),
            MigrationError::Database(failure) => write!(formatter, "{failure}"),
        }
    }
}

pub fn latest_version(steps: &[Step]) -> i64 {
    steps.last().map_or(BASELINE_VERSION, |step| step.version)
}

pub fn require_current(conn: &Connection, steps: &[Step]) -> Result<(), MigrationError> {
    require_numbered_upward(steps)?;
    let found = schema_version(conn)?;
    let latest = latest_version(steps);
    match found.cmp(&latest) {
        Ordering::Equal => Ok(()),
        Ordering::Greater => Err(MigrationError::NewerThanBinary { found, latest }),
        Ordering::Less => Err(MigrationError::Behind { found, latest }),
    }
}

pub(crate) fn pending<'a>(
    conn: &Connection,
    steps: &'a [Step],
) -> Result<&'a [Step], MigrationError> {
    require_numbered_upward(steps)?;
    let found = schema_version(conn)?;
    let latest = latest_version(steps);
    if found > latest {
        return Err(MigrationError::NewerThanBinary { found, latest });
    }
    Ok(&steps[steps.partition_point(|step| step.version <= found)..])
}

pub(crate) fn run(db: &Db, pending: &[Step]) -> Result<(), MigrationError> {
    pending.iter().try_for_each(|step| run_step(db, step))
}

pub(crate) fn stamp_latest(conn: &Connection) -> rusqlite::Result<()> {
    conn.pragma_update(None, "user_version", latest_version(STEPS))
}

fn require_numbered_upward(steps: &[Step]) -> Result<(), MigrationError> {
    let mut previous = BASELINE_VERSION;
    for step in steps {
        if step.version <= previous {
            return Err(MigrationError::StepsOutOfOrder {
                version: step.version,
            });
        }
        previous = step.version;
    }
    Ok(())
}

fn schema_version(conn: &Connection) -> rusqlite::Result<i64> {
    conn.query_row("PRAGMA user_version", [], |row| row.get(0))
}

fn run_step(db: &Db, step: &Step) -> Result<(), MigrationError> {
    if !step.rebuilds_tables {
        return apply_and_record(db, step);
    }
    db.conn().pragma_update(None, "foreign_keys", "OFF")?;
    let outcome = apply_and_record(db, step);
    let restored = db.conn().pragma_update(None, "foreign_keys", "ON");
    outcome?;
    Ok(restored?)
}

fn apply_and_record(db: &Db, step: &Step) -> Result<(), MigrationError> {
    db.in_transaction(|db| {
        apply(db, &step.change).map_err(|failure| MigrationError::StepFailed {
            version: step.version,
            failure,
        })?;
        db.conn()
            .pragma_update(None, "user_version", step.version)?;
        if step.rebuilds_tables {
            require_no_dangling_foreign_keys(db.conn(), step.version)?;
        }
        Ok(())
    })
}

fn apply(db: &Db, change: &Change) -> rusqlite::Result<()> {
    match change {
        Change::Sql(text) => db.conn().execute_batch(text),
        Change::Function(rewrite) => rewrite(db),
    }
}

fn require_no_dangling_foreign_keys(conn: &Connection, version: i64) -> Result<(), MigrationError> {
    let mut statement =
        conn.prepare("SELECT DISTINCT \"table\" FROM pragma_foreign_key_check ORDER BY 1")?;
    let tables = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if tables.is_empty() {
        return Ok(());
    }
    Err(MigrationError::DanglingForeignKeys { version, tables })
}
