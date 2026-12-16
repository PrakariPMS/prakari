use std::path::PathBuf;

use chrono::Weekday;

use api::cli::{CliError, Config, ManagedBackupSettings, SnapshotSettings, Source, parse};
use prakari::second_factor::office_network::{self, Cidr};

fn arguments(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| word.to_string()).collect()
}

#[test]
fn demo_flag_alone_binds_to_loopback_port_8080() {
    assert_eq!(
        parse(arguments(&["--demo"])),
        Ok(Config {
            source: Source::Demo,
            bind: "127.0.0.1:8080".parse().unwrap(),
            snapshots: SnapshotSettings::default(),
            share: None,
            test_clock: false,
            office_networks: office_network::defaults(),
            no_remote_second_factor: false,
            tls_bind: None,
            tls_dir: None,
            managed_backup: None,
        })
    );
}

#[test]
fn db_flag_takes_a_path_and_bind_overrides_the_address() {
    assert_eq!(
        parse(arguments(&[
            "--db",
            "office.sqlite",
            "--bind",
            "0.0.0.0:9000"
        ])),
        Ok(Config {
            source: Source::Database(PathBuf::from("office.sqlite")),
            bind: "0.0.0.0:9000".parse().unwrap(),
            snapshots: SnapshotSettings::default(),
            share: None,
            test_clock: false,
            office_networks: office_network::defaults(),
            no_remote_second_factor: false,
            tls_bind: None,
            tls_dir: None,
            managed_backup: None,
        })
    );
}

#[test]
fn test_clock_flag_enables_test_clock() {
    let config = parse(arguments(&["--demo-every-day", "--test-clock"])).unwrap();
    assert!(config.test_clock);
}

#[test]
fn a_source_is_required() {
    assert_eq!(parse(arguments(&[])), Err(CliError::MissingSource));
}

#[test]
fn demo_and_db_together_are_refused() {
    assert_eq!(
        parse(arguments(&["--demo", "--db", "office.sqlite"])),
        Err(CliError::ConflictingSources)
    );
}

#[test]
fn flags_missing_their_value_are_refused() {
    assert_eq!(
        parse(arguments(&["--db"])),
        Err(CliError::MissingValue("--db"))
    );
    assert_eq!(
        parse(arguments(&["--demo", "--bind"])),
        Err(CliError::MissingValue("--bind"))
    );
}

#[test]
fn an_unparseable_bind_address_is_refused() {
    assert_eq!(
        parse(arguments(&["--demo", "--bind", "somewhere"])),
        Err(CliError::InvalidBind("somewhere".to_string()))
    );
}

#[test]
fn unknown_arguments_are_refused() {
    assert_eq!(
        parse(arguments(&["--demo", "--verbose"])),
        Err(CliError::UnknownArgument("--verbose".to_string()))
    );
}

#[test]
fn snapshots_default_to_hourly_keeping_twelve_recent_seven_daily_and_four_weekly_in_the_default_folder()
 {
    assert_eq!(
        SnapshotSettings::default(),
        SnapshotSettings {
            directory: None,
            interval_minutes: 60.try_into().unwrap(),
            keep: 12.try_into().unwrap(),
            keep_daily: 7,
            keep_weekly: 4,
        }
    );
}

#[test]
fn snapshot_flags_set_the_folder_interval_and_counts() {
    let config = parse(arguments(&[
        "--db",
        "office.sqlite",
        "--snapshot-dir",
        "/mnt/backups",
        "--snapshot-minutes",
        "15",
        "--snapshot-keep",
        "10",
        "--snapshot-keep-daily",
        "14",
        "--snapshot-keep-weekly",
        "0",
    ]))
    .unwrap();
    assert_eq!(
        config.snapshots,
        SnapshotSettings {
            directory: Some(PathBuf::from("/mnt/backups")),
            interval_minutes: 15.try_into().unwrap(),
            keep: 10.try_into().unwrap(),
            keep_daily: 14,
            keep_weekly: 0,
        }
    );
}

#[test]
fn snapshot_interval_and_count_must_be_positive_whole_numbers() {
    assert_eq!(
        parse(arguments(&[
            "--db",
            "office.sqlite",
            "--snapshot-minutes",
            "0"
        ])),
        Err(CliError::InvalidCount(
            "--snapshot-minutes",
            "0".to_string()
        ))
    );
    assert_eq!(
        parse(arguments(&[
            "--db",
            "office.sqlite",
            "--snapshot-keep",
            "0"
        ])),
        Err(CliError::InvalidCount("--snapshot-keep", "0".to_string()))
    );
    assert_eq!(
        parse(arguments(&[
            "--db",
            "office.sqlite",
            "--snapshot-keep",
            "many"
        ])),
        Err(CliError::InvalidCount(
            "--snapshot-keep",
            "many".to_string()
        ))
    );
    assert_eq!(
        parse(arguments(&[
            "--db",
            "office.sqlite",
            "--snapshot-keep-daily",
            "-1"
        ])),
        Err(CliError::InvalidNonNegativeCount(
            "--snapshot-keep-daily",
            "-1".to_string()
        ))
    );
    assert_eq!(
        parse(arguments(&[
            "--db",
            "office.sqlite",
            "--snapshot-keep-weekly",
            "many"
        ])),
        Err(CliError::InvalidNonNegativeCount(
            "--snapshot-keep-weekly",
            "many".to_string()
        ))
    );
}

#[test]
fn snapshot_flags_are_refused_in_demo_mode() {
    assert_eq!(
        parse(arguments(&["--demo", "--snapshot-dir", "copies"])),
        Err(CliError::SnapshotsNeedDatabase)
    );
    assert_eq!(
        parse(arguments(&["--demo", "--snapshot-keep-daily", "3"])),
        Err(CliError::SnapshotsNeedDatabase)
    );
    assert_eq!(
        parse(arguments(&["--demo", "--snapshot-keep-weekly", "2"])),
        Err(CliError::SnapshotsNeedDatabase)
    );
}

#[test]
fn share_flag_names_the_directory_the_server_reads_documents_from() {
    let config = parse(arguments(&[
        "--db",
        "office.sqlite",
        "--share",
        "/mnt/share",
    ]))
    .unwrap();
    assert_eq!(config.share, Some(PathBuf::from("/mnt/share")));
    let without = parse(arguments(&["--db", "office.sqlite"])).unwrap();
    assert_eq!(without.share, None);
}

#[test]
fn share_flag_needs_a_value_and_applies_to_demo_and_database_alike() {
    assert_eq!(
        parse(arguments(&["--db", "office.sqlite", "--share"])),
        Err(CliError::MissingValue("--share"))
    );
    let demo = parse(arguments(&["--demo", "--share", "/mnt/share"])).unwrap();
    assert_eq!(demo.share, Some(PathBuf::from("/mnt/share")));
}

#[test]
fn demo_flag_opens_the_office_monday_to_friday() {
    let config = parse(arguments(&["--demo"])).unwrap();
    assert_eq!(
        config.source.demo_open_weekdays(),
        Some(
            &[
                Weekday::Mon,
                Weekday::Tue,
                Weekday::Wed,
                Weekday::Thu,
                Weekday::Fri
            ][..]
        )
    );
}

#[test]
fn demo_every_day_flag_opens_the_office_all_seven_days() {
    let config = parse(arguments(&["--demo-every-day"])).unwrap();
    assert_eq!(config.source, Source::DemoEveryDay);
    assert_eq!(
        config.source.demo_open_weekdays(),
        Some(
            &[
                Weekday::Mon,
                Weekday::Tue,
                Weekday::Wed,
                Weekday::Thu,
                Weekday::Fri,
                Weekday::Sat,
                Weekday::Sun
            ][..]
        )
    );
}

#[test]
fn a_database_source_seeds_no_weekdays() {
    let config = parse(arguments(&["--db", "office.sqlite"])).unwrap();
    assert_eq!(config.source.demo_open_weekdays(), None);
}

#[test]
fn demo_every_day_and_demo_together_are_refused() {
    assert_eq!(
        parse(arguments(&["--demo", "--demo-every-day"])),
        Err(CliError::ConflictingSources)
    );
}

#[test]
fn demo_every_day_refuses_snapshot_settings() {
    assert_eq!(
        parse(arguments(&["--demo-every-day", "--snapshot-keep", "3"])),
        Err(CliError::SnapshotsNeedDatabase)
    );
}

#[test]
fn office_network_flag_replaces_defaults_is_repeatable_and_refuses_bad_cidrs() {
    let config = parse(arguments(&[
        "--db",
        "office.sqlite",
        "--office-network",
        "127.0.0.0/8",
        "--office-network",
        "192.168.5.0/24",
    ]))
    .unwrap();
    assert_eq!(
        config.office_networks,
        vec![
            Cidr::parse("127.0.0.0/8").unwrap(),
            Cidr::parse("192.168.5.0/24").unwrap(),
        ]
    );
    assert_eq!(
        parse(arguments(&["--db", "office.sqlite", "--office-network"])),
        Err(CliError::MissingValue("--office-network"))
    );
    assert_eq!(
        parse(arguments(&[
            "--db",
            "office.sqlite",
            "--office-network",
            "192.168.1.1/33"
        ])),
        Err(CliError::InvalidOfficeNetwork("192.168.1.1/33".to_string()))
    );
}

#[test]
fn tls_bind_and_tls_dir_flags_are_parsed_and_validated() {
    let config = parse(arguments(&[
        "--db",
        "office.sqlite",
        "--tls-bind",
        "0.0.0.0:8443",
        "--tls-dir",
        "/var/lib/prakari/office.sqlite.tls",
    ]))
    .unwrap();
    assert_eq!(config.tls_bind, Some("0.0.0.0:8443".parse().unwrap()));
    assert_eq!(
        config.tls_dir,
        Some(PathBuf::from("/var/lib/prakari/office.sqlite.tls"))
    );
    assert_eq!(
        parse(arguments(&["--db", "office.sqlite", "--tls-bind"])),
        Err(CliError::MissingValue("--tls-bind"))
    );
    assert_eq!(
        parse(arguments(&["--db", "office.sqlite", "--tls-dir"])),
        Err(CliError::MissingValue("--tls-dir"))
    );
    assert_eq!(
        parse(arguments(&[
            "--db",
            "office.sqlite",
            "--tls-bind",
            "not-an-addr"
        ])),
        Err(CliError::InvalidBind("not-an-addr".to_string()))
    );
}

#[test]
fn managed_backup_flags_require_both_paths_and_a_database_source() {
    let config = parse(arguments(&[
        "--db",
        "office.sqlite",
        "--managed-backup-keys",
        "/etc/prakari/keys.json",
        "--managed-backup-bucket-dir",
        "/mnt/offsite-bucket",
    ]))
    .unwrap();
    assert_eq!(
        config.managed_backup,
        Some(ManagedBackupSettings {
            keys_file: PathBuf::from("/etc/prakari/keys.json"),
            bucket_dir: PathBuf::from("/mnt/offsite-bucket"),
        })
    );
    assert_eq!(
        parse(arguments(&[
            "--db",
            "office.sqlite",
            "--managed-backup-keys",
            "/etc/prakari/keys.json",
        ])),
        Err(CliError::ManagedBackupIncomplete)
    );
    assert_eq!(
        parse(arguments(&[
            "--demo",
            "--managed-backup-keys",
            "/etc/prakari/keys.json",
            "--managed-backup-bucket-dir",
            "/mnt/offsite-bucket",
        ])),
        Err(CliError::ManagedBackupNeedsDatabase)
    );
}

#[test]
fn no_remote_second_factor_flag_disables_remote_second_factor() {
    let config = parse(arguments(&[
        "--db",
        "office.sqlite",
        "--no-remote-second-factor",
    ]))
    .unwrap();
    assert!(config.no_remote_second_factor);
}
