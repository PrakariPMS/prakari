use std::ffi::OsString;
use std::fmt;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, FixedOffset, NaiveDateTime, TimeDelta};
use rusqlite::{Connection, OpenFlags};

use crate::db::{Clock, Db, require_balanced_journal};

const LOCK_SUFFIX: &str = ".lock";
const PARTIAL_SUFFIX: &str = ".partial";
const FAILED_SUFFIX: &str = ".failed";
const STAGED_SUFFIX: &str = ".restoring";
const REPLACED_SUFFIX: &str = ".replaced-";
const COPY_EXTENSION: &str = ".sqlite";
const FALLBACK_STEM: &str = "prakari";
const STAMP_FORMAT: &str = "%Y%m%dT%H%M%SZ";
const COMPANION_SUFFIXES: [&str; 2] = ["-wal", "-shm"];
const INTEGRITY_OK: &str = "ok";

#[derive(Debug)]
pub enum BackupError {
    ServerRunning(PathBuf),
    Exists(PathBuf),
    CopyFailed {
        kept_as: Option<PathBuf>,
        reason: String,
    },
    CopyRejected {
        copy: PathBuf,
        reason: String,
    },
    Io {
        path: PathBuf,
        failure: io::Error,
    },
    SetAsideFailed {
        path: PathBuf,
        failure: io::Error,
        not_moved_back: Vec<PathBuf>,
    },
}

impl fmt::Display for BackupError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BackupError::ServerRunning(database) => write!(
                formatter,
                "prakari-server or a restore is using {}; stop it first",
                database.display()
            ),
            BackupError::Exists(path) => {
                write!(formatter, "{} already exists", path.display())
            }
            BackupError::CopyFailed {
                kept_as: Some(path),
                reason,
            } => write!(
                formatter,
                "the copy failed its check and is kept as {}: {reason}",
                path.display()
            ),
            BackupError::CopyFailed {
                kept_as: None,
                reason,
            } => write!(formatter, "the copy could not be made: {reason}"),
            BackupError::CopyRejected { copy, reason } => write!(
                formatter,
                "{} failed its check, so nothing was replaced: {reason}",
                copy.display()
            ),
            BackupError::Io { path, failure } => {
                write!(formatter, "{}: {failure}", path.display())
            }
            BackupError::SetAsideFailed {
                path,
                failure,
                not_moved_back,
            } if not_moved_back.is_empty() => write!(
                formatter,
                "cannot set aside {}: {failure}; everything set aside was moved back, so nothing was replaced",
                path.display()
            ),
            BackupError::SetAsideFailed {
                path,
                failure,
                not_moved_back,
            } => write!(
                formatter,
                "cannot set aside {}: {failure}; these could not be moved back: {}",
                path.display(),
                not_moved_back
                    .iter()
                    .map(|stranded| stranded.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }
}

fn io_failure(path: &Path) -> impl FnOnce(io::Error) -> BackupError {
    let path = path.to_path_buf();
    move |failure| BackupError::Io { path, failure }
}

#[derive(Debug)]
pub struct ServerLock {
    _file: File,
}

impl ServerLock {
    pub fn acquire(database: &Path) -> Result<ServerLock, BackupError> {
        let path = with_suffix(database, LOCK_SUFFIX);
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(io_failure(&path))?;
        match file.try_lock() {
            Ok(()) => Ok(ServerLock { _file: file }),
            Err(TryLockError::WouldBlock) => {
                Err(BackupError::ServerRunning(database.to_path_buf()))
            }
            Err(TryLockError::Error(failure)) => Err(BackupError::Io { path, failure }),
        }
    }
}

pub struct SnapshotSchedule {
    pub directory: PathBuf,
    pub interval: Duration,
    pub keep: NonZeroUsize,
}

pub struct Scheduler {
    source: PathBuf,
    schedule: SnapshotSchedule,
    last_attempt: Option<DateTime<FixedOffset>>,
}

impl Scheduler {
    pub fn new(source: PathBuf, schedule: SnapshotSchedule) -> Self {
        Scheduler {
            source,
            schedule,
            last_attempt: None,
        }
    }

    pub fn wait(&self, now: DateTime<FixedOffset>) -> Duration {
        match self.last_attempt {
            None => Duration::ZERO,
            Some(last) => self.due_after(last).map_or(Duration::MAX, |due| {
                (due - now).to_std().unwrap_or(Duration::ZERO)
            }),
        }
    }

    pub fn tick(&mut self, now: DateTime<FixedOffset>) -> Option<SnapshotAttempt> {
        let due = self
            .last_attempt
            .is_none_or(|last| self.due_after(last).is_some_and(|due| now >= due));
        if !due {
            return None;
        }
        self.last_attempt = Some(now);
        Some(self.snapshot(now))
    }

    fn due_after(&self, last: DateTime<FixedOffset>) -> Option<DateTime<FixedOffset>> {
        let interval = TimeDelta::from_std(self.schedule.interval).ok()?;
        last.checked_add_signed(interval)
    }

    fn snapshot(&self, now: DateTime<FixedOffset>) -> SnapshotAttempt {
        let directory = &self.schedule.directory;
        if let Err(failure) = fs::create_dir_all(directory) {
            return SnapshotAttempt {
                copy: Err(io_failure(directory)(failure)),
                retention: Ok(()),
            };
        }
        let stem = copy_stem(&self.source);
        let copy = write_checked_copy(&self.source, &directory.join(copy_name(&stem, now)), now);
        let retention = prune(directory, &stem, self.schedule.keep, written_by(&copy));
        SnapshotAttempt {
            copy: copy.and_then(still_present),
            retention,
        }
    }
}

pub struct SnapshotAttempt {
    pub copy: Result<PathBuf, BackupError>,
    pub retention: Result<(), BackupError>,
}

impl SnapshotAttempt {
    pub fn log_lines(&self) -> Vec<String> {
        let copy = match &self.copy {
            Ok(copy) => format!("snapshot written and checked: {}", copy.display()),
            Err(failure) => format!("snapshot FAILED: {failure}"),
        };
        let retention = self
            .retention
            .as_ref()
            .err()
            .map(|failure| format!("snapshot retention FAILED: {failure}"));
        std::iter::once(copy).chain(retention).collect()
    }
}

fn written_by(copy: &Result<PathBuf, BackupError>) -> Option<&Path> {
    match copy {
        Ok(path)
        | Err(BackupError::CopyFailed {
            kept_as: Some(path),
            ..
        }) => Some(path),
        Err(_) => None,
    }
}

fn still_present(copy: PathBuf) -> Result<PathBuf, BackupError> {
    fs::metadata(&copy).map_err(io_failure(&copy))?;
    Ok(copy)
}

pub fn backup(
    source: &Path,
    to: &Path,
    now: DateTime<FixedOffset>,
) -> Result<PathBuf, BackupError> {
    let target = if to.is_dir() {
        to.join(copy_name(&copy_stem(source), now))
    } else {
        to.to_path_buf()
    };
    write_checked_copy(source, &target, now)
}

pub fn restore(
    database: &Path,
    from: &Path,
    now: DateTime<FixedOffset>,
) -> Result<Option<PathBuf>, BackupError> {
    let _lock = ServerLock::acquire(database)?;
    let staged = with_suffix(database, STAGED_SUFFIX);
    remove_if_present(&staged)?;
    if let Err(reason) = copy_and_check(from, &staged, now) {
        remove_if_present(&staged)?;
        return Err(BackupError::CopyRejected {
            copy: from.to_path_buf(),
            reason,
        });
    }
    let replaced = set_aside(database, now)?;
    fs::rename(&staged, database).map_err(io_failure(database))?;
    Ok(replaced)
}

fn set_aside(database: &Path, now: DateTime<FixedOffset>) -> Result<Option<PathBuf>, BackupError> {
    let replaced = with_suffix(database, &format!("{REPLACED_SUFFIX}{}", stamp(now)));
    let moves: Vec<(PathBuf, PathBuf)> =
        std::iter::once((database.to_path_buf(), replaced.clone()))
            .chain(COMPANION_SUFFIXES.iter().map(|suffix| {
                (
                    with_suffix(database, suffix),
                    with_suffix(&replaced, suffix),
                )
            }))
            .filter(|(from, _)| from.exists())
            .collect();
    if let Some((_, taken)) = moves.iter().find(|(_, to)| to.exists()) {
        return Err(BackupError::Exists(taken.clone()));
    }
    move_all_or_none(&moves)?;
    let database_moved = moves.iter().any(|(from, _)| from == database);
    Ok(database_moved.then_some(replaced))
}

fn move_all_or_none(moves: &[(PathBuf, PathBuf)]) -> Result<(), BackupError> {
    for (done, (from, to)) in moves.iter().enumerate() {
        if let Err(failure) = fs::rename(from, to) {
            return Err(BackupError::SetAsideFailed {
                path: from.clone(),
                failure,
                not_moved_back: move_back(&moves[..done]),
            });
        }
    }
    Ok(())
}

fn move_back(moved: &[(PathBuf, PathBuf)]) -> Vec<PathBuf> {
    let mut not_moved_back = Vec::new();
    for (from, to) in moved.iter().rev() {
        if fs::rename(to, from).is_err() {
            not_moved_back.push(to.clone());
        }
    }
    not_moved_back
}

fn write_checked_copy(
    source: &Path,
    target: &Path,
    now: DateTime<FixedOffset>,
) -> Result<PathBuf, BackupError> {
    if target.exists() {
        return Err(BackupError::Exists(target.to_path_buf()));
    }
    let partial = with_suffix(target, PARTIAL_SUFFIX);
    remove_if_present(&partial)?;
    match copy_and_check(source, &partial, now) {
        Ok(()) => {
            fs::rename(&partial, target).map_err(io_failure(target))?;
            Ok(target.to_path_buf())
        }
        Err(reason) => Err(BackupError::CopyFailed {
            kept_as: mark_failed(&partial, target)?,
            reason,
        }),
    }
}

fn mark_failed(partial: &Path, target: &Path) -> Result<Option<PathBuf>, BackupError> {
    if !partial.exists() {
        return Ok(None);
    }
    let failed = with_suffix(target, FAILED_SUFFIX);
    fs::rename(partial, &failed).map_err(io_failure(&failed))?;
    Ok(Some(failed))
}

fn copy_and_check(
    source: &Path,
    destination: &Path,
    now: DateTime<FixedOffset>,
) -> Result<(), String> {
    let db = Db::open_prakari_read_only(source, Clock::Fixed(now))
        .map_err(|failure| format!("cannot open {}: {failure}", source.display()))?;
    db.snapshot_to(destination)
        .map_err(|failure| format!("cannot copy {}: {failure}", source.display()))?;
    drop(db);
    check_copy(destination)
}

pub fn check_copy(copy: &Path) -> Result<(), String> {
    let conn = Connection::open_with_flags(copy, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|failure| failure.to_string())?;
    let problems = integrity_problems(&conn).map_err(|failure| failure.to_string())?;
    if problems != [INTEGRITY_OK] {
        return Err(format!("integrity check: {}", problems.join("; ")));
    }
    require_balanced_journal(&conn).map_err(|failure| failure.to_string())
}

fn integrity_problems(conn: &Connection) -> rusqlite::Result<Vec<String>> {
    let mut statement = conn.prepare("PRAGMA integrity_check")?;
    statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect()
}

fn prune(
    directory: &Path,
    stem: &str,
    keep: NonZeroUsize,
    written: Option<&Path>,
) -> Result<(), BackupError> {
    let mut good = Vec::new();
    let mut failed = Vec::new();
    for entry in fs::read_dir(directory).map_err(io_failure(directory))? {
        let path = entry.map_err(io_failure(directory))?.path();
        match copy_kind(&path, stem) {
            Some(CopyKind::Good) => good.push(path),
            Some(CopyKind::Failed) => failed.push(path),
            None => {}
        }
    }
    remove_oldest_beyond(good, keep, written)?;
    remove_oldest_beyond(failed, keep, written)
}

enum CopyKind {
    Good,
    Failed,
}

fn copy_kind(path: &Path, stem: &str) -> Option<CopyKind> {
    let name = path.file_name()?.to_str()?;
    let stamped = name.strip_prefix(stem)?.strip_prefix('-')?;
    let (stamp, kind) = match stamped.strip_suffix(FAILED_SUFFIX) {
        Some(good_name) => (good_name.strip_suffix(COPY_EXTENSION)?, CopyKind::Failed),
        None => (stamped.strip_suffix(COPY_EXTENSION)?, CopyKind::Good),
    };
    NaiveDateTime::parse_from_str(stamp, STAMP_FORMAT).ok()?;
    Some(kind)
}

fn remove_oldest_beyond(
    mut copies: Vec<PathBuf>,
    keep: NonZeroUsize,
    written: Option<&Path>,
) -> Result<(), BackupError> {
    let is_written = |copy: &PathBuf| Some(copy.as_path()) == written;
    copies.sort_by(|left, right| {
        is_written(left)
            .cmp(&is_written(right))
            .then_with(|| left.cmp(right))
    });
    let excess = copies.len().saturating_sub(keep.get());
    for copy in &copies[..excess] {
        fs::remove_file(copy).map_err(io_failure(copy))?;
    }
    Ok(())
}

fn copy_stem(source: &Path) -> String {
    source
        .file_stem()
        .map_or(FALLBACK_STEM.to_string(), |stem| {
            stem.to_string_lossy().into_owned()
        })
}

fn copy_name(stem: &str, now: DateTime<FixedOffset>) -> String {
    format!("{stem}-{}{COPY_EXTENSION}", stamp(now))
}

fn stamp(now: DateTime<FixedOffset>) -> String {
    now.naive_utc().format(STAMP_FORMAT).to_string()
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path.as_os_str());
    name.push(suffix);
    PathBuf::from(name)
}

fn remove_if_present(path: &Path) -> Result<(), BackupError> {
    match fs::remove_file(path) {
        Err(failure) if failure.kind() != io::ErrorKind::NotFound => Err(BackupError::Io {
            path: path.to_path_buf(),
            failure,
        }),
        _ => Ok(()),
    }
}
