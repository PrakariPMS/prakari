use std::fs;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::common::TempDir;

use chrono::{DateTime, FixedOffset, TimeDelta};
use prakari::backup::{
    self, BackupError, Scheduler, ServerLock, SnapshotAttempt, SnapshotSchedule,
};
use prakari::db::{Clock, Db};
use rusqlite::{Connection, OpenFlags};

const START: &str = "2026-11-06T08:00:00-07:00";
const HOUR: TimeDelta = TimeDelta::hours(1);
const HOURLY: Duration = Duration::from_secs(60 * 60);
const UNBALANCED_ENTRY: &str = "E-UNBALANCED";
const STEPPED_BACK: &str = "After the clock stepped back";
const ONLY_IN_THE_WAL: &str = "Only in the WAL";
const REPLACED_AT_ONE_HOUR: &str = ".replaced-20261106T160000Z";
const NAME_MAX: usize = 255;

fn at(text: &str) -> DateTime<FixedOffset> {
    DateTime::parse_from_rfc3339(text).unwrap()
}

fn start() -> DateTime<FixedOffset> {
    at(START)
}

fn directory(name: &str) -> TempDir {
    crate::common::unique_temp_dir(&format!("backup_{name}"))
}

fn office_file(directory: &Path) -> PathBuf {
    let path = directory.join("office.sqlite");
    let db = Db::create_prakari_file(&path, Clock::System).unwrap();
    db.conn()
        .execute(
            "INSERT INTO practice (id, name, timezone) VALUES ('P', 'Before', 'America/Denver')",
            [],
        )
        .unwrap();
    path
}

fn rename_practice(path: &Path, name: &str) {
    Connection::open(path)
        .unwrap()
        .execute("UPDATE practice SET name = ?1", [name])
        .unwrap();
}

fn practice_name(path: &Path) -> String {
    Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap()
        .query_row("SELECT name FROM practice", [], |row| row.get(0))
        .unwrap()
}

fn unbalance(path: &Path) {
    Connection::open(path)
        .unwrap()
        .execute_batch(&format!(
            "PRAGMA foreign_keys = OFF;
             INSERT INTO journal_entry (id, practice_id, occurred_on, entered_at, entered_by, line_count, command_id)
               VALUES ('{UNBALANCED_ENTRY}', 'P', '2026-11-03', '2026-11-03T20:00:00.000Z', 'U', 2, 'C');"
        ))
        .unwrap();
}

fn corrupt_an_index(path: &Path) {
    Connection::open(path)
        .unwrap()
        .execute_batch(
            "CREATE TABLE corruption_probe (a INTEGER, b INTEGER);
             CREATE INDEX corruption_probe_a ON corruption_probe (a);
             INSERT INTO corruption_probe VALUES (1, 20), (2, 10);
             PRAGMA writable_schema = ON;
             UPDATE sqlite_schema SET sql = 'CREATE INDEX corruption_probe_a ON corruption_probe (b)'
               WHERE name = 'corruption_probe_a';
             PRAGMA writable_schema = OFF;",
        )
        .unwrap();
}

fn schedule(directory: &Path, keep: usize) -> SnapshotSchedule {
    SnapshotSchedule {
        directory: directory.join("snapshots"),
        interval: HOURLY,
        keep: NonZeroUsize::new(keep).unwrap(),
    }
}

fn names_in(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn good_copy(outcome: Option<SnapshotAttempt>) -> PathBuf {
    let attempt = outcome.expect("the tick must be due");
    attempt.retention.expect("retention must succeed");
    attempt.copy.expect("the copy must pass its check")
}

fn failure(outcome: Option<SnapshotAttempt>) -> BackupError {
    let attempt = outcome.expect("the tick must be due");
    attempt.retention.expect("retention must succeed");
    attempt.copy.expect_err("the copy must fail its check")
}

#[test]
fn a_snapshot_is_taken_on_the_first_tick_and_again_only_once_the_interval_has_passed() {
    let directory = directory("interval");
    let source = office_file(&directory);
    let mut scheduler = Scheduler::new(source, schedule(&directory, 10));
    good_copy(scheduler.tick(start()));
    assert!(scheduler.tick(start() + TimeDelta::minutes(59)).is_none());
    good_copy(scheduler.tick(start() + HOUR));
    assert_eq!(
        names_in(&directory.join("snapshots")),
        [
            "office-20261106T150000Z.sqlite",
            "office-20261106T160000Z.sqlite"
        ]
    );
}

#[test]
fn the_scheduler_waits_until_one_interval_after_the_last_attempt() {
    let directory = directory("wait");
    let source = office_file(&directory);
    let mut scheduler = Scheduler::new(source, schedule(&directory, 10));
    assert_eq!(scheduler.wait(start()), Duration::ZERO);
    good_copy(scheduler.tick(start()));
    assert_eq!(
        scheduler.wait(start() + TimeDelta::minutes(20)),
        Duration::from_secs(40 * 60)
    );
    assert_eq!(scheduler.wait(start() + HOUR * 2), Duration::ZERO);
}

#[test]
fn a_snapshot_holds_the_database_as_it_was_when_taken_in_one_rollback_journal_file() {
    let directory = directory("content");
    let source = office_file(&directory);
    let mut scheduler = Scheduler::new(source.clone(), schedule(&directory, 10));
    let first = good_copy(scheduler.tick(start()));
    rename_practice(&source, "After");
    let second = good_copy(scheduler.tick(start() + HOUR));
    assert_eq!(practice_name(&first), "Before");
    assert_eq!(practice_name(&second), "After");
    let journal_mode: String = Connection::open(&first)
        .unwrap()
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))
        .unwrap();
    assert_eq!(journal_mode, "delete");
}

#[test]
fn retention_removes_only_the_oldest_good_copies_beyond_the_count() {
    let directory = directory("retention");
    let source = office_file(&directory);
    let mut scheduler = Scheduler::new(source, schedule(&directory, 2));
    for hour in 0..4 {
        good_copy(scheduler.tick(start() + HOUR * hour));
    }
    assert_eq!(
        names_in(&directory.join("snapshots")),
        [
            "office-20261106T170000Z.sqlite",
            "office-20261106T180000Z.sqlite"
        ]
    );
}

#[test]
fn an_unbalanced_copy_is_reported_failed_and_kept_only_with_a_failed_marker() {
    let directory = directory("unbalanced");
    let source = office_file(&directory);
    unbalance(&source);
    let mut scheduler = Scheduler::new(source, schedule(&directory, 10));
    let failure = failure(scheduler.tick(start()));
    assert!(failure.to_string().contains(UNBALANCED_ENTRY), "{failure}");
    assert_eq!(
        names_in(&directory.join("snapshots")),
        ["office-20261106T150000Z.sqlite.failed"]
    );
}

#[test]
fn a_corrupted_copy_is_reported_failed_by_the_integrity_check() {
    let directory = directory("corrupted");
    let source = office_file(&directory);
    corrupt_an_index(&source);
    let mut scheduler = Scheduler::new(source, schedule(&directory, 10));
    let failure = failure(scheduler.tick(start()));
    assert!(
        failure.to_string().contains("corruption_probe_a"),
        "{failure}"
    );
    assert_eq!(
        names_in(&directory.join("snapshots")),
        ["office-20261106T150000Z.sqlite.failed"]
    );
}

#[test]
fn failed_copies_never_count_as_good_so_retention_keeps_the_good_ones() {
    let directory = directory("failed_not_counted");
    let source = office_file(&directory);
    let mut scheduler = Scheduler::new(source.clone(), schedule(&directory, 2));
    good_copy(scheduler.tick(start()));
    good_copy(scheduler.tick(start() + HOUR));
    unbalance(&source);
    for hour in 2..5 {
        failure(scheduler.tick(start() + HOUR * hour));
    }
    let names = names_in(&directory.join("snapshots"));
    let good: Vec<&String> = names
        .iter()
        .filter(|name| name.ends_with(".sqlite"))
        .collect();
    assert_eq!(
        good,
        [
            "office-20261106T150000Z.sqlite",
            "office-20261106T160000Z.sqlite"
        ]
    );
}

#[test]
fn the_newest_good_copy_survives_however_many_copies_fail_after_it() {
    let directory = directory("newest_good_survives");
    let source = office_file(&directory);
    let mut scheduler = Scheduler::new(source.clone(), schedule(&directory, 1));
    let newest_good = good_copy(scheduler.tick(start()));
    corrupt_an_index(&source);
    for hour in 1..4 {
        failure(scheduler.tick(start() + HOUR * hour));
    }
    assert!(newest_good.exists());
}

#[test]
fn failed_copies_beyond_the_count_are_removed_oldest_first() {
    let directory = directory("failed_retention");
    let source = office_file(&directory);
    unbalance(&source);
    let mut scheduler = Scheduler::new(source, schedule(&directory, 2));
    for hour in 0..3 {
        failure(scheduler.tick(start() + HOUR * hour));
    }
    assert_eq!(
        names_in(&directory.join("snapshots")),
        [
            "office-20261106T160000Z.sqlite.failed",
            "office-20261106T170000Z.sqlite.failed"
        ]
    );
}

fn copies_then_a_restart_a_day_behind(name: &str, keep: usize) -> (TempDir, PathBuf, PathBuf) {
    let directory = directory(name);
    let source = office_file(&directory);
    let mut before = Scheduler::new(source.clone(), schedule(&directory, keep));
    for hour in 0..keep {
        good_copy(before.tick(start() + HOUR * i32::try_from(hour).unwrap()));
    }
    rename_practice(&source, STEPPED_BACK);
    let mut restarted = Scheduler::new(source, schedule(&directory, keep));
    let copy = good_copy(restarted.tick(start() - TimeDelta::days(1)));
    let snapshots = directory.join("snapshots");
    (directory, snapshots, copy)
}

#[test]
fn a_copy_taken_after_the_clock_steps_back_survives_retention_when_keeping_one() {
    let (_directory, snapshots, copy) =
        copies_then_a_restart_a_day_behind("clock_back_keep_one", 1);
    assert_eq!(copy, snapshots.join("office-20261105T150000Z.sqlite"));
    assert!(
        copy.exists(),
        "the copy just written must survive retention"
    );
    assert_eq!(practice_name(&copy), STEPPED_BACK);
    assert_eq!(names_in(&snapshots), ["office-20261105T150000Z.sqlite"]);
}

#[test]
fn a_copy_taken_after_the_clock_steps_back_survives_retention_when_keeping_two() {
    let (_directory, snapshots, copy) =
        copies_then_a_restart_a_day_behind("clock_back_keep_two", 2);
    assert_eq!(copy, snapshots.join("office-20261105T150000Z.sqlite"));
    assert!(
        copy.exists(),
        "the copy just written must survive retention"
    );
    assert_eq!(practice_name(&copy), STEPPED_BACK);
    assert_eq!(
        names_in(&snapshots),
        [
            "office-20261105T150000Z.sqlite",
            "office-20261106T160000Z.sqlite"
        ]
    );
}

#[test]
fn a_failed_copy_taken_after_the_clock_steps_back_is_kept_for_inspection() {
    let directory = directory("clock_back_failed");
    let source = office_file(&directory);
    unbalance(&source);
    let mut before = Scheduler::new(source.clone(), schedule(&directory, 1));
    failure(before.tick(start()));
    let mut restarted = Scheduler::new(source, schedule(&directory, 1));
    let kept = match failure(restarted.tick(start() - TimeDelta::days(1))) {
        BackupError::CopyFailed {
            kept_as: Some(kept),
            ..
        } => kept,
        other => panic!("the failed copy must be kept: {other}"),
    };
    assert!(kept.exists(), "the failed copy just written must survive");
    assert_eq!(
        names_in(&directory.join("snapshots")),
        ["office-20261105T150000Z.sqlite.failed"]
    );
}

#[test]
fn a_retention_failure_is_reported_apart_from_the_good_copy_it_followed() {
    let directory = directory("retention_fails");
    let source = office_file(&directory);
    let snapshots = directory.join("snapshots");
    let undeletable = snapshots.join("office-20261101T000000Z.sqlite");
    fs::create_dir_all(&undeletable).unwrap();
    let mut scheduler = Scheduler::new(source, schedule(&directory, 1));
    let attempt = scheduler.tick(start()).expect("the tick must be due");
    let copy = attempt
        .copy
        .as_ref()
        .expect("a good copy must be reported good");
    assert_eq!(copy, &snapshots.join("office-20261106T150000Z.sqlite"));
    assert_eq!(practice_name(copy), "Before");
    let retention = attempt
        .retention
        .as_ref()
        .expect_err("the undeletable copy must fail retention");
    assert!(
        retention.to_string().contains("office-20261101T000000Z"),
        "{retention}"
    );
    let lines = attempt.log_lines();
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(
        lines[0].starts_with("snapshot written and checked: "),
        "{lines:?}"
    );
    assert!(
        lines[1].starts_with("snapshot retention FAILED: "),
        "{lines:?}"
    );
    assert!(
        lines.iter().all(|line| !line.contains("snapshot FAILED")),
        "{lines:?}"
    );
}

#[test]
fn backup_into_a_directory_writes_a_checked_copy_named_by_time() {
    let directory = directory("backup_directory");
    let source = office_file(&directory);
    let destination = directory.join("copies");
    fs::create_dir(&destination).unwrap();
    let copy = backup::backup(&source, &destination, start()).unwrap();
    assert_eq!(copy, destination.join("office-20261106T150000Z.sqlite"));
    assert_eq!(practice_name(&copy), "Before");
    assert_eq!(names_in(&destination), ["office-20261106T150000Z.sqlite"]);
}

#[test]
fn backup_to_a_file_path_writes_that_file() {
    let directory = directory("backup_file");
    let source = office_file(&directory);
    let destination = directory.join("before-upgrade.sqlite");
    let copy = backup::backup(&source, &destination, start()).unwrap();
    assert_eq!(copy, destination);
    assert_eq!(practice_name(&destination), "Before");
}

#[test]
fn backup_refuses_to_overwrite_an_existing_file() {
    let directory = directory("backup_exists");
    let source = office_file(&directory);
    let destination = directory.join("taken.sqlite");
    fs::write(&destination, b"keep me").unwrap();
    let failure = backup::backup(&source, &destination, start())
        .expect_err("backup must refuse an existing file");
    assert!(matches!(failure, BackupError::Exists(_)), "{failure}");
    assert_eq!(fs::read(&destination).unwrap(), b"keep me");
}

#[test]
fn backup_of_an_unbalanced_database_fails_and_marks_the_copy_failed() {
    let directory = directory("backup_unbalanced");
    let source = office_file(&directory);
    unbalance(&source);
    let destination = directory.join("copy.sqlite");
    let failure =
        backup::backup(&source, &destination, start()).expect_err("backup must fail the check");
    assert!(failure.to_string().contains(UNBALANCED_ENTRY), "{failure}");
    assert!(!destination.exists());
    assert!(directory.join("copy.sqlite.failed").exists());
}

#[test]
fn backup_copies_a_database_at_another_schema_version() {
    let directory = directory("backup_other_version");
    let source = office_file(&directory);
    Connection::open(&source)
        .unwrap()
        .pragma_update(None, "user_version", 999)
        .unwrap();
    let copy = backup::backup(&source, &directory.join("copy.sqlite"), start()).unwrap();
    let version: i64 = Connection::open(&copy)
        .unwrap()
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, 999);
}

#[test]
fn the_server_lock_cannot_be_taken_twice() {
    let directory = directory("lock_twice");
    let source = office_file(&directory);
    let _held = ServerLock::acquire(&source).unwrap();
    let failure = ServerLock::acquire(&source).expect_err("a second holder must be refused");
    assert!(
        matches!(failure, BackupError::ServerRunning(_)),
        "{failure}"
    );
}

#[test]
fn the_server_lock_is_free_again_once_its_holder_drops_it() {
    let directory = directory("lock_released");
    let source = office_file(&directory);
    drop(ServerLock::acquire(&source).unwrap());
    assert!(ServerLock::acquire(&source).is_ok());
}

#[test]
fn restore_is_refused_while_the_server_lock_is_held_and_replaces_nothing() {
    let directory = directory("restore_locked");
    let source = office_file(&directory);
    let copy = backup::backup(&source, &directory.join("copy.sqlite"), start()).unwrap();
    rename_practice(&source, "Live");
    let _server = ServerLock::acquire(&source).unwrap();
    let failure =
        backup::restore(&source, &copy, start() + HOUR).expect_err("restore must be refused");
    assert!(
        matches!(failure, BackupError::ServerRunning(_)),
        "{failure}"
    );
    assert_eq!(practice_name(&source), "Live");
    assert_eq!(
        names_in(&directory),
        ["copy.sqlite", "office.sqlite", "office.sqlite.lock"]
    );
}

#[test]
fn restore_puts_the_copy_in_place_and_keeps_the_replaced_file_beside_it() {
    let directory = directory("restore_keeps_replaced");
    let source = office_file(&directory);
    let copy = backup::backup(&source, &directory.join("copy.sqlite"), start()).unwrap();
    rename_practice(&source, "Replaced");
    let replaced = backup::restore(&source, &copy, start() + HOUR)
        .unwrap()
        .expect("the live file must be kept");
    assert_eq!(
        replaced,
        directory.join("office.sqlite.replaced-20261106T160000Z")
    );
    assert_eq!(practice_name(&source), "Before");
    assert_eq!(practice_name(&replaced), "Replaced");
    assert_eq!(practice_name(&copy), "Before");
}

fn suffixed(path: &Path, suffix: &str) -> PathBuf {
    PathBuf::from(format!("{}{suffix}", path.display()))
}

fn crash_with_a_change_only_in_the_wal(source: &Path, crashed: &Path) {
    let open = Db::open(source, Clock::System).unwrap();
    open.conn()
        .pragma_update(None, "wal_autocheckpoint", 0)
        .unwrap();
    open.conn()
        .execute("UPDATE practice SET name = ?1", [ONLY_IN_THE_WAL])
        .unwrap();
    for suffix in ["", "-wal", "-shm"] {
        fs::copy(suffixed(source, suffix), suffixed(crashed, suffix)).unwrap();
    }
    drop(open);
}

#[test]
fn restore_moves_the_stale_wal_and_shm_beside_the_replaced_file_without_losing_their_data() {
    let directory = directory("restore_wal");
    let source = office_file(&directory);
    let copy = backup::backup(&source, &directory.join("copy.sqlite"), start()).unwrap();
    let crashed = directory.join("crashed.sqlite");
    crash_with_a_change_only_in_the_wal(&source, &crashed);
    let replaced = backup::restore(&crashed, &copy, start() + HOUR)
        .unwrap()
        .unwrap();
    assert!(!directory.join("crashed.sqlite-wal").exists());
    assert!(!directory.join("crashed.sqlite-shm").exists());
    assert!(
        directory
            .join("crashed.sqlite.replaced-20261106T160000Z-wal")
            .exists()
    );
    assert_eq!(practice_name(&crashed), "Before");
    assert_eq!(practice_name(&replaced), ONLY_IN_THE_WAL);
}

#[test]
fn restore_onto_a_missing_file_sets_aside_a_stale_wal_and_shm_so_the_copy_reads_as_taken() {
    let directory = directory("restore_missing_with_wal");
    let source = office_file(&directory);
    let copy = backup::backup(&source, &directory.join("copy.sqlite"), start()).unwrap();
    let crashed = directory.join("crashed.sqlite");
    crash_with_a_change_only_in_the_wal(&source, &crashed);
    fs::remove_file(&crashed).unwrap();
    let stale_wal = fs::read(suffixed(&crashed, "-wal")).unwrap();
    let stale_shm = fs::read(suffixed(&crashed, "-shm")).unwrap();
    let replaced = backup::restore(&crashed, &copy, start() + HOUR).unwrap();
    assert_eq!(replaced, None);
    assert_eq!(practice_name(&crashed), "Before");
    let set_aside = suffixed(&crashed, REPLACED_AT_ONE_HOUR);
    assert_eq!(fs::read(suffixed(&set_aside, "-wal")).unwrap(), stale_wal);
    assert_eq!(fs::read(suffixed(&set_aside, "-shm")).unwrap(), stale_shm);
    assert!(!set_aside.exists());
    assert!(!suffixed(&crashed, "-wal").exists());
    assert!(!suffixed(&crashed, "-shm").exists());
}

fn a_name_whose_replaced_wal_name_is_too_long() -> String {
    let longest_suffix = format!("{REPLACED_AT_ONE_HOUR}-wal").len();
    let extension = ".sqlite";
    format!(
        "{}{extension}",
        "o".repeat(NAME_MAX + 1 - longest_suffix - extension.len())
    )
}

#[test]
fn restore_moves_back_what_it_set_aside_when_a_later_rename_fails() {
    let directory = directory("restore_set_aside_rolls_back");
    let source = office_file(&directory);
    let copy = backup::backup(&source, &directory.join("copy.sqlite"), start()).unwrap();
    let database = directory.join(a_name_whose_replaced_wal_name_is_too_long());
    let live = [
        ("", "live database"),
        ("-wal", "live wal"),
        ("-shm", "live shm"),
    ];
    for (suffix, content) in live {
        fs::write(suffixed(&database, suffix), content).unwrap();
    }
    let failure = backup::restore(&database, &copy, start() + HOUR)
        .expect_err("restore must fail when a file cannot be set aside");
    assert!(
        matches!(
            &failure,
            BackupError::SetAsideFailed { path, not_moved_back, .. }
                if path == &suffixed(&database, "-wal") && not_moved_back.is_empty()
        ),
        "{failure}"
    );
    for (suffix, content) in live {
        assert_eq!(
            fs::read_to_string(suffixed(&database, suffix)).unwrap(),
            content
        );
    }
    assert!(!suffixed(&database, REPLACED_AT_ONE_HOUR).exists());
}

#[test]
fn restore_refuses_a_copy_that_fails_its_check_and_replaces_nothing() {
    let directory = directory("restore_bad_copy");
    let source = office_file(&directory);
    let bad = directory.join("bad.sqlite");
    fs::copy(&source, &bad).unwrap();
    unbalance(&bad);
    let names_before = names_in(&directory);
    let live_before = fs::read(&source).unwrap();
    let failure =
        backup::restore(&source, &bad, start()).expect_err("restore must refuse the copy");
    assert!(failure.to_string().contains(UNBALANCED_ENTRY), "{failure}");
    assert_eq!(fs::read(&source).unwrap(), live_before);
    let mut expected = names_before;
    expected.push("office.sqlite.lock".to_string());
    expected.sort();
    assert_eq!(names_in(&directory), expected);
}

#[test]
fn restore_onto_a_missing_file_puts_the_copy_in_place_and_replaces_nothing() {
    let directory = directory("restore_missing");
    let source = office_file(&directory);
    let copy = backup::backup(&source, &directory.join("copy.sqlite"), start()).unwrap();
    let target = directory.join("new.sqlite");
    let replaced = backup::restore(&target, &copy, start()).unwrap();
    assert_eq!(replaced, None);
    assert_eq!(practice_name(&target), "Before");
}

#[test]
fn the_offsite_checklist_is_published_and_linked_from_adr_0004() {
    let docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs");
    let checklist = fs::read_to_string(docs.join("backup-checklist.md")).unwrap();
    let adr = fs::read_to_string(docs.join("adr/0004-backup-and-replication.md")).unwrap();
    assert!(adr.contains("(../backup-checklist.md)"));
    for item in [
        "sync service",
        "never in a synced folder",
        "`-wal`, `-shm`",
        "business associate agreement",
        "version history",
        "whole-folder rollback",
        "not online-only",
    ] {
        assert!(checklist.contains(item), "the checklist must cover {item}");
    }
}

#[test]
fn the_checklist_says_to_stop_and_finish_by_hand_when_the_restoring_rename_fails() {
    let checklist =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/backup-checklist.md"))
            .unwrap();
    assert!(
        checklist.contains("Stop everything before you finish by hand"),
        "{checklist}"
    );
    assert!(
        checklist.contains("rename `<file>.restoring` to `<file>`"),
        "{checklist}"
    );
    assert!(
        checklist.contains("move the `<file>.replaced-<UTC time>` files back"),
        "{checklist}"
    );
    assert!(
        checklist.contains("the message names those files"),
        "{checklist}"
    );
    assert!(!checklist.contains("even if it set aside"), "{checklist}");
}

#[test]
fn backup_of_a_crashed_database_leaves_its_main_file_and_wal_untouched() {
    let directory = directory("backup_read_only");
    let source = office_file(&directory);
    let crashed = directory.join("crashed.sqlite");
    crash_with_a_change_only_in_the_wal(&source, &crashed);
    let main_before = fs::read(&crashed).unwrap();
    let wal_before = fs::read(suffixed(&crashed, "-wal")).unwrap();
    let copy = backup::backup(&crashed, &directory.join("copy.sqlite"), start()).unwrap();
    assert_eq!(practice_name(&copy), ONLY_IN_THE_WAL);
    assert_eq!(fs::read(&crashed).unwrap(), main_before);
    assert_eq!(fs::read(suffixed(&crashed, "-wal")).unwrap(), wal_before);
}

#[test]
fn backup_while_another_connection_writes_takes_the_committed_state() {
    let directory = directory("backup_beside_writer");
    let source = office_file(&directory);
    let writer = Db::open(&source, Clock::System).unwrap();
    writer
        .conn()
        .execute("UPDATE practice SET name = ?1", [ONLY_IN_THE_WAL])
        .unwrap();
    let copy = backup::backup(&source, &directory.join("copy.sqlite"), start()).unwrap();
    assert_eq!(practice_name(&copy), ONLY_IN_THE_WAL);
}
