use std::fmt;
use std::net::SocketAddr;
use std::num::{NonZeroU32, NonZeroUsize};
use std::path::PathBuf;
use std::str::FromStr;

use chrono::Weekday;
use prakari::demo;
use prakari::second_factor::office_network::{self, Cidr};

pub const DEFAULT_BIND: &str = "127.0.0.1:8080";
pub const DEFAULT_SNAPSHOT_MINUTES: NonZeroU32 = NonZeroU32::new(60).unwrap();
pub const DEFAULT_SNAPSHOT_KEEP: NonZeroUsize = NonZeroUsize::new(12).unwrap();
pub const DEFAULT_SNAPSHOT_KEEP_DAILY: usize = 7;
pub const DEFAULT_SNAPSHOT_KEEP_WEEKLY: usize = 4;

const DEMO_FLAG: &str = "--demo";
const DEMO_EVERY_DAY_FLAG: &str = "--demo-every-day";
const DATABASE_FLAG: &str = "--db";
const BIND_FLAG: &str = "--bind";
const SHARE_FLAG: &str = "--share";
const SNAPSHOT_DIRECTORY_FLAG: &str = "--snapshot-dir";
const SNAPSHOT_MINUTES_FLAG: &str = "--snapshot-minutes";
const SNAPSHOT_KEEP_FLAG: &str = "--snapshot-keep";
const SNAPSHOT_KEEP_DAILY_FLAG: &str = "--snapshot-keep-daily";
const SNAPSHOT_KEEP_WEEKLY_FLAG: &str = "--snapshot-keep-weekly";
const TEST_CLOCK_FLAG: &str = "--test-clock";
const OFFICE_NETWORK_FLAG: &str = "--office-network";
const NO_REMOTE_SECOND_FACTOR_FLAG: &str = "--no-remote-second-factor";
const TLS_BIND_FLAG: &str = "--tls-bind";
const TLS_DIR_FLAG: &str = "--tls-dir";
const MANAGED_BACKUP_KEYS_FLAG: &str = "--managed-backup-keys";
const MANAGED_BACKUP_BUCKET_DIR_FLAG: &str = "--managed-backup-bucket-dir";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Demo,
    DemoEveryDay,
    Database(PathBuf),
}

impl Source {
    pub fn demo_open_weekdays(&self) -> Option<&'static [Weekday]> {
        match self {
            Source::Demo => Some(&demo::SAMPLE_OPEN_WEEKDAYS),
            Source::DemoEveryDay => Some(&demo::EVERY_WEEKDAY),
            Source::Database(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotSettings {
    pub directory: Option<PathBuf>,
    pub interval_minutes: NonZeroU32,
    pub keep: NonZeroUsize,
    pub keep_daily: usize,
    pub keep_weekly: usize,
}

impl Default for SnapshotSettings {
    fn default() -> Self {
        SnapshotSettings {
            directory: None,
            interval_minutes: DEFAULT_SNAPSHOT_MINUTES,
            keep: DEFAULT_SNAPSHOT_KEEP,
            keep_daily: DEFAULT_SNAPSHOT_KEEP_DAILY,
            keep_weekly: DEFAULT_SNAPSHOT_KEEP_WEEKLY,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagedBackupSettings {
    pub keys_file: PathBuf,
    pub bucket_dir: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub source: Source,
    pub bind: SocketAddr,
    pub snapshots: SnapshotSettings,
    pub share: Option<PathBuf>,
    pub test_clock: bool,
    pub office_networks: Vec<Cidr>,
    pub no_remote_second_factor: bool,
    pub tls_bind: Option<SocketAddr>,
    pub tls_dir: Option<PathBuf>,
    pub managed_backup: Option<ManagedBackupSettings>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliError {
    MissingSource,
    ConflictingSources,
    MissingValue(&'static str),
    InvalidBind(String),
    InvalidCount(&'static str, String),
    InvalidNonNegativeCount(&'static str, String),
    InvalidOfficeNetwork(String),
    SnapshotsNeedDatabase,
    ManagedBackupNeedsDatabase,
    ManagedBackupIncomplete,
    UnknownArgument(String),
}

impl fmt::Display for CliError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CliError::MissingSource => {
                write!(
                    formatter,
                    "pass {DEMO_FLAG}, {DEMO_EVERY_DAY_FLAG} or {DATABASE_FLAG} <path>"
                )
            }
            CliError::ConflictingSources => {
                write!(
                    formatter,
                    "pass only one of {DEMO_FLAG}, {DEMO_EVERY_DAY_FLAG} and {DATABASE_FLAG}"
                )
            }
            CliError::MissingValue(flag) => write!(formatter, "{flag} needs a value"),
            CliError::InvalidBind(text) => {
                write!(formatter, "{text} is not an address like {DEFAULT_BIND}")
            }
            CliError::InvalidCount(flag, text) => {
                write!(
                    formatter,
                    "{flag} needs a whole number above zero, not {text}"
                )
            }
            CliError::InvalidNonNegativeCount(flag, text) => {
                write!(
                    formatter,
                    "{flag} needs a whole number (0 or above), not {text}"
                )
            }
            CliError::InvalidOfficeNetwork(text) => {
                write!(formatter, "{text} is not a network like 192.168.1.0/24")
            }
            CliError::SnapshotsNeedDatabase => {
                write!(formatter, "snapshot settings need {DATABASE_FLAG} <path>")
            }
            CliError::ManagedBackupNeedsDatabase => {
                write!(
                    formatter,
                    "managed backup settings need {DATABASE_FLAG} <path>"
                )
            }
            CliError::ManagedBackupIncomplete => {
                write!(
                    formatter,
                    "pass both {MANAGED_BACKUP_KEYS_FLAG} and {MANAGED_BACKUP_BUCKET_DIR_FLAG}"
                )
            }
            CliError::UnknownArgument(text) => write!(formatter, "unknown argument {text}"),
        }
    }
}

pub fn parse(arguments: impl IntoIterator<Item = String>) -> Result<Config, CliError> {
    let mut arguments = arguments.into_iter();
    let mut source: Option<Source> = None;
    let mut bind = DEFAULT_BIND.to_string();
    let mut snapshots = SnapshotSettings::default();
    let mut snapshots_configured = false;
    let mut share: Option<PathBuf> = None;
    let mut test_clock = false;
    let mut office_networks: Vec<Cidr> = Vec::new();
    let mut no_remote_second_factor = false;
    let mut tls_bind: Option<String> = None;
    let mut tls_dir: Option<PathBuf> = None;
    let mut managed_backup_keys: Option<PathBuf> = None;
    let mut managed_backup_bucket_dir: Option<PathBuf> = None;
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            DEMO_FLAG => choose(&mut source, Source::Demo)?,
            DEMO_EVERY_DAY_FLAG => choose(&mut source, Source::DemoEveryDay)?,
            DATABASE_FLAG => {
                let path = arguments
                    .next()
                    .ok_or(CliError::MissingValue(DATABASE_FLAG))?;
                choose(&mut source, Source::Database(PathBuf::from(path)))?;
            }
            BIND_FLAG => bind = arguments.next().ok_or(CliError::MissingValue(BIND_FLAG))?,
            SHARE_FLAG => {
                let path = arguments.next().ok_or(CliError::MissingValue(SHARE_FLAG))?;
                share = Some(PathBuf::from(path));
            }
            SNAPSHOT_DIRECTORY_FLAG => {
                let path = arguments
                    .next()
                    .ok_or(CliError::MissingValue(SNAPSHOT_DIRECTORY_FLAG))?;
                snapshots.directory = Some(PathBuf::from(path));
                snapshots_configured = true;
            }
            SNAPSHOT_MINUTES_FLAG => {
                snapshots.interval_minutes = count(SNAPSHOT_MINUTES_FLAG, arguments.next())?;
                snapshots_configured = true;
            }
            SNAPSHOT_KEEP_FLAG => {
                snapshots.keep = count(SNAPSHOT_KEEP_FLAG, arguments.next())?;
                snapshots_configured = true;
            }
            SNAPSHOT_KEEP_DAILY_FLAG => {
                snapshots.keep_daily =
                    non_negative_count(SNAPSHOT_KEEP_DAILY_FLAG, arguments.next())?;
                snapshots_configured = true;
            }
            SNAPSHOT_KEEP_WEEKLY_FLAG => {
                snapshots.keep_weekly =
                    non_negative_count(SNAPSHOT_KEEP_WEEKLY_FLAG, arguments.next())?;
                snapshots_configured = true;
            }
            TEST_CLOCK_FLAG => test_clock = true,
            OFFICE_NETWORK_FLAG => {
                let text = arguments
                    .next()
                    .ok_or(CliError::MissingValue(OFFICE_NETWORK_FLAG))?;
                let cidr = Cidr::parse(&text).map_err(|_| CliError::InvalidOfficeNetwork(text))?;
                office_networks.push(cidr);
            }
            NO_REMOTE_SECOND_FACTOR_FLAG => no_remote_second_factor = true,
            TLS_BIND_FLAG => {
                tls_bind = Some(
                    arguments
                        .next()
                        .ok_or(CliError::MissingValue(TLS_BIND_FLAG))?,
                );
            }
            TLS_DIR_FLAG => {
                let path = arguments
                    .next()
                    .ok_or(CliError::MissingValue(TLS_DIR_FLAG))?;
                tls_dir = Some(PathBuf::from(path));
            }
            MANAGED_BACKUP_KEYS_FLAG => {
                let path = arguments
                    .next()
                    .ok_or(CliError::MissingValue(MANAGED_BACKUP_KEYS_FLAG))?;
                managed_backup_keys = Some(PathBuf::from(path));
            }
            MANAGED_BACKUP_BUCKET_DIR_FLAG => {
                let path = arguments
                    .next()
                    .ok_or(CliError::MissingValue(MANAGED_BACKUP_BUCKET_DIR_FLAG))?;
                managed_backup_bucket_dir = Some(PathBuf::from(path));
            }
            _ => return Err(CliError::UnknownArgument(argument)),
        }
    }
    let source = source.ok_or(CliError::MissingSource)?;
    if snapshots_configured && matches!(source, Source::Demo | Source::DemoEveryDay) {
        return Err(CliError::SnapshotsNeedDatabase);
    }
    let managed_backup = match (managed_backup_keys, managed_backup_bucket_dir) {
        (None, None) => None,
        (Some(keys_file), Some(bucket_dir)) => {
            if matches!(source, Source::Demo | Source::DemoEveryDay) {
                return Err(CliError::ManagedBackupNeedsDatabase);
            }
            Some(ManagedBackupSettings {
                keys_file,
                bucket_dir,
            })
        }
        _ => return Err(CliError::ManagedBackupIncomplete),
    };
    if office_networks.is_empty() {
        office_networks = office_network::defaults();
    }
    let parsed_tls_bind = match tls_bind {
        Some(text) => Some(text.parse().map_err(|_| CliError::InvalidBind(text))?),
        None => None,
    };
    Ok(Config {
        source,
        bind: bind.parse().map_err(|_| CliError::InvalidBind(bind))?,
        snapshots,
        share,
        test_clock,
        office_networks,
        no_remote_second_factor,
        tls_bind: parsed_tls_bind,
        tls_dir,
        managed_backup,
    })
}

fn count<T: FromStr>(flag: &'static str, value: Option<String>) -> Result<T, CliError> {
    let text = value.ok_or(CliError::MissingValue(flag))?;
    text.parse().map_err(|_| CliError::InvalidCount(flag, text))
}

fn non_negative_count(flag: &'static str, value: Option<String>) -> Result<usize, CliError> {
    let text = value.ok_or(CliError::MissingValue(flag))?;
    text.parse()
        .map_err(|_| CliError::InvalidNonNegativeCount(flag, text))
}

fn choose(slot: &mut Option<Source>, source: Source) -> Result<(), CliError> {
    if slot.is_some() {
        return Err(CliError::ConflictingSources);
    }
    *slot = Some(source);
    Ok(())
}
