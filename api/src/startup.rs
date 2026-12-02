use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::Weekday;

use prakari::backup::{ServerLock, SnapshotSchedule};
use prakari::db::{Clock, Db};
use prakari::demo;
use prakari::migrations::Step;

use crate::cli::SnapshotSettings;
use crate::store::Store;

const DEFAULT_SNAPSHOT_FOLDER: &str = "snapshots";
const SECONDS_PER_MINUTE: u64 = 60;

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
    let mut db = Db::create_prakari_file(&path, Clock::System).map_err(StartupError::new)?;
    demo::seed_demo_today(&db, open).map_err(StartupError::new)?;
    let template = if write_template {
        let template_path = directory.path().join("template.sqlite");
        db.snapshot_to_file(&template_path)
            .map_err(StartupError::new)?;
        Some(template_path)
    } else {
        None
    };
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
    }
}
