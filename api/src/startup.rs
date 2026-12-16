use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use chrono::{NaiveDate, Weekday};

use prakari::backup::{ServerLock, SnapshotSchedule};
use prakari::db::{Clock, Db};
use prakari::demo;
use prakari::migrations::Step;

use crate::cli::SnapshotSettings;
use crate::store::Store;

const DEFAULT_SNAPSHOT_FOLDER: &str = "snapshots";
const SECONDS_PER_MINUTE: u64 = 60;

type DemoCacheKey = (NaiveDate, Vec<Weekday>);
type DemoCache = Mutex<HashMap<DemoCacheKey, Arc<Vec<u8>>>>;

fn demo_snapshot_cache() -> &'static DemoCache {
    static CACHE: OnceLock<DemoCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn demo_snapshot_bytes(today: NaiveDate, open: &[Weekday]) -> Result<Arc<Vec<u8>>, StartupError> {
    let key = (today, open.to_vec());
    if let Some(cached) = demo_snapshot_cache()
        .lock()
        .expect("demo snapshot cache lock")
        .get(&key)
        .cloned()
    {
        return Ok(cached);
    }
    let db = Db::create_prakari_in_memory(Clock::System).map_err(StartupError::new)?;
    demo::seed_demo(&db, today, open).map_err(StartupError::new)?;
    let seed_dir = tempfile::Builder::new()
        .prefix("prakari-demo-seed-")
        .tempdir()
        .map_err(StartupError::new)?;
    let seed_path = seed_dir.path().join("seed.sqlite");
    db.snapshot_to(&seed_path).map_err(StartupError::new)?;
    let bytes = Arc::new(std::fs::read(&seed_path).map_err(StartupError::new)?);
    let mut cache = demo_snapshot_cache()
        .lock()
        .expect("demo snapshot cache lock");
    Ok(Arc::clone(
        cache.entry(key).or_insert_with(|| Arc::clone(&bytes)),
    ))
}

#[derive(Debug)]
pub struct StartupError(String);

impl fmt::Display for StartupError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl StartupError {
    fn new(failure: impl fmt::Debug) -> Self {
        StartupError(format!("{failure:?}"))
    }
}

pub fn every_day_demo_store() -> Result<Store, StartupError> {
    demo_store_sharing(None, &demo::EVERY_WEEKDAY)
}

pub fn demo_store_sharing(share: Option<&Path>, open: &[Weekday]) -> Result<Store, StartupError> {
    demo_store_inner(share, open, false).map(|(store, _)| store)
}

pub fn demo_store_with_template(
    share: Option<&Path>,
    open: &[Weekday],
) -> Result<(Store, PathBuf), StartupError> {
    demo_store_inner(share, open, true).map(|(store, template)| {
        (
            store,
            template.expect("template path created when requested"),
        )
    })
}

fn demo_store_inner(
    share: Option<&Path>,
    open: &[Weekday],
    write_template: bool,
) -> Result<(Store, Option<PathBuf>), StartupError> {
    check_share(share)?;
    let mut builder = tempfile::Builder::new();
    builder.prefix("prakari-demo-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let directory = builder.tempdir().map_err(StartupError::new)?;
    let path = directory.path().join("demo.sqlite");
    let clock_db = Db::create_prakari_in_memory(Clock::System).map_err(StartupError::new)?;
    let today =
        prakari::local_time::today_in_zone(&clock_db, demo::TIMEZONE).map_err(StartupError::new)?;
    drop(clock_db);
    let bytes = demo_snapshot_bytes(today, open)?;
    std::fs::write(&path, bytes.as_ref()).map_err(StartupError::new)?;
    let template = if write_template {
        let template_path = directory.path().join("template.sqlite");
        std::fs::write(&template_path, bytes.as_ref()).map_err(StartupError::new)?;
        Some(template_path)
    } else {
        None
    };
    let mut db = Db::open_ephemeral_demo(&path, Clock::System).map_err(StartupError::new)?;
    if let Some(share) = share {
        db.set_share_root(share.to_path_buf());
    }
    let store = Store::spawn_demo(db, directory, &path).map_err(StartupError::new)?;
    Ok((store, template))
}

fn check_share(share: Option<&Path>) -> Result<(), StartupError> {
    match share {
        Some(share) if !share.is_dir() => Err(StartupError(format!(
            "--share {} is not a directory",
            share.display()
        ))),
        _ => Ok(()),
    }
}

pub fn database_store(
    path: &Path,
    clock: Clock,
    steps: &[Step],
    share: Option<&Path>,
) -> Result<Store, StartupError> {
    check_share(share)?;
    let lock = ServerLock::acquire(path).map_err(|failure| StartupError(failure.to_string()))?;
    let mut db = Db::open_prakari_migrating(path, clock, steps)
        .map_err(|failure| StartupError(failure.to_string()))?;
    if let Some(share) = share {
        db.set_share_root(share.to_path_buf());
    }
    prakari::server_clock::check(&db).map_err(|failure| StartupError(failure.to_string()))?;
    prakari::sessions::close_orphaned_sessions(&db)
        .map_err(|failure| StartupError(failure.to_string()))?;
    Store::spawn_holding(db, lock, path).map_err(StartupError::new)
}

pub fn snapshot_schedule(database: &Path, settings: &SnapshotSettings) -> SnapshotSchedule {
    let directory = settings.directory.clone().unwrap_or_else(|| {
        database
            .parent()
            .unwrap_or(Path::new(""))
            .join(DEFAULT_SNAPSHOT_FOLDER)
    });
    SnapshotSchedule {
        directory,
        interval: Duration::from_secs(
            u64::from(settings.interval_minutes.get()) * SECONDS_PER_MINUTE,
        ),
        keep: settings.keep,
        keep_daily: settings.keep_daily,
        keep_weekly: settings.keep_weekly,
    }
}
