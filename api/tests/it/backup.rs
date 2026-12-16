use std::fs;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

use crate::common::TempDir;
use std::process::{Child, Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use api::admin::{self, AdminError};
use api::cli::SnapshotSettings;
use api::startup;
use prakari::backup;
use prakari::db::{Clock, Db};
use prakari::migrations::STEPS;

const SNAPSHOT_LIMIT: Duration = Duration::from_secs(120);
const POLL_INTERVAL: Duration = Duration::from_millis(50);
const UNBALANCED_ENTRY: &str = "E-UNBALANCED";

pub(crate) struct RunningServer(Child);

impl Drop for RunningServer {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl RunningServer {
    pub(crate) fn signal_and_wait(&mut self, signal: &str) -> std::process::ExitStatus {
        let sent = Command::new("kill")
            .args([signal, &self.0.id().to_string()])
            .status()
            .unwrap();
        assert!(sent.success());
        let deadline = Instant::now() + SNAPSHOT_LIMIT;
        loop {
            if let Some(status) = self.0.try_wait().unwrap() {
                return status;
            }
            assert!(Instant::now() < deadline, "the server ignored {signal}");
            thread::sleep(POLL_INTERVAL);
        }
    }
}

fn arguments(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| word.to_string()).collect()
}

fn directory(name: &str) -> TempDir {
    crate::common::unique_temp_dir(&format!("api_backup_{name}"))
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

fn practice_name(path: &Path) -> String {
    Db::open(path, Clock::System)
        .unwrap()
        .conn()
        .query_row("SELECT name FROM practice", [], |row| row.get(0))
        .unwrap()
}

fn rename_practice(path: &Path, name: &str) {
    Db::open(path, Clock::System)
        .unwrap()
        .conn()
        .execute("UPDATE practice SET name = ?1", [name])
        .unwrap();
}

fn unbalance(path: &Path) {
    Db::open(path, Clock::System)
        .unwrap()
        .conn()
        .execute_batch(&format!(
            "PRAGMA foreign_keys = OFF;
             INSERT INTO journal_entry (id, practice_id, occurred_on, entered_at, entered_by, line_count, command_id)
               VALUES ('{UNBALANCED_ENTRY}', 'P', '2026-11-03', '2026-11-03T20:00:00.000Z', 'U', 2, 'C');"
        ))
        .unwrap();
}

pub(crate) fn text(path: &Path) -> &str {
    path.to_str().unwrap()
}

pub(crate) fn run_admin(words: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_prakari-admin"))
        .args(words)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap()
}

fn good_copies_in(directory: &Path) -> Vec<PathBuf> {
    fs::read_dir(directory)
        .map(|entries| {
            entries
                .map(|entry| entry.unwrap().path())
                .filter(|path| {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| {
                            name.ends_with(".sqlite.zst") || name.ends_with(".sqlite")
                        })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn first_snapshot_in(directory: &Path) -> PathBuf {
    let deadline = Instant::now() + SNAPSHOT_LIMIT;
    loop {
        if let Some(copy) = good_copies_in(directory).pop() {
            return copy;
        }
        assert!(
            Instant::now() < deadline,
            "the server wrote no snapshot to {}",
            directory.display()
        );
        thread::sleep(POLL_INTERVAL);
    }
}

pub(crate) fn start_server(database: &Path, snapshots: &Path) -> RunningServer {
    RunningServer(
        Command::new(env!("CARGO_BIN_EXE_prakari-server"))
            .args([
                "--db",
                text(database),
                "--bind",
                "127.0.0.1:0",
                "--snapshot-dir",
                text(snapshots),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    )
}

#[test]
fn backup_and_restore_parse_their_paths() {
    assert_eq!(
        admin::parse(arguments(&[
            "backup",
            "--db",
            "office.sqlite",
            "--to",
            "copies"
        ])),
        Ok(admin::Command::Backup {
            database: PathBuf::from("office.sqlite"),
            to: PathBuf::from("copies"),
        })
    );
    assert_eq!(
        admin::parse(arguments(&[
            "restore",
            "--db",
            "office.sqlite",
            "--from",
            "copy.sqlite"
        ])),
        Ok(admin::Command::Restore {
            database: PathBuf::from("office.sqlite"),
            from: PathBuf::from("copy.sqlite"),
        })
    );
    assert_eq!(
        admin::parse(arguments(&["backup", "--db", "office.sqlite"])),
        Err(AdminError::MissingArgument("--to"))
    );
    assert_eq!(
        admin::parse(arguments(&["restore", "--db", "office.sqlite"])),
        Err(AdminError::MissingArgument("--from"))
    );
}

#[test]
fn backup_and_restore_need_no_password() {
    let backup = admin::parse(arguments(&["backup", "--db", "a", "--to", "b"])).unwrap();
    let restore = admin::parse(arguments(&["restore", "--db", "a", "--from", "b"])).unwrap();
    assert!(!backup.needs_password());
    assert!(!restore.needs_password());
}

#[test]
fn snapshots_default_to_a_folder_beside_the_database() {
    let schedule = startup::snapshot_schedule(
        Path::new("/office/data/office.sqlite"),
        &SnapshotSettings::default(),
    );
    assert_eq!(schedule.directory, PathBuf::from("/office/data/snapshots"));
    assert_eq!(schedule.interval, Duration::from_secs(60 * 60));
    assert_eq!(schedule.keep, NonZeroUsize::new(12).unwrap());
    assert_eq!(schedule.keep_daily, 7);
    assert_eq!(schedule.keep_weekly, 4);
}

#[test]
fn a_configured_snapshot_folder_interval_and_count_are_used() {
    let settings = SnapshotSettings {
        directory: Some(PathBuf::from("/mnt/backups")),
        interval_minutes: 15.try_into().unwrap(),
        keep: 10.try_into().unwrap(),
        keep_daily: 14,
        keep_weekly: 2,
    };
    let schedule = startup::snapshot_schedule(Path::new("office.sqlite"), &settings);
    assert_eq!(schedule.directory, PathBuf::from("/mnt/backups"));
    assert_eq!(schedule.interval, Duration::from_secs(15 * 60));
    assert_eq!(schedule.keep, NonZeroUsize::new(10).unwrap());
    assert_eq!(schedule.keep_daily, 14);
    assert_eq!(schedule.keep_weekly, 2);
}

#[test]
fn the_server_refuses_to_open_a_database_another_server_holds() {
    let directory = directory("second_server");
    let path = office_file(&directory);
    let _first = startup::database_store(&path, Clock::System, STEPS, None).unwrap();
    let failure = startup::database_store(&path, Clock::System, STEPS, None)
        .err()
        .expect("a second server must be refused");
    assert!(failure.to_string().contains("stop it first"), "{failure}");
}

#[test]
fn restore_is_refused_while_the_server_holds_the_database() {
    let directory = directory("restore_while_serving");
    let path = office_file(&directory);
    let copy = directory.join("copy.sqlite");
    assert!(
        run_admin(&["backup", "--db", text(&path), "--to", text(&copy)])
            .status
            .success()
    );
    let _server = startup::database_store(&path, Clock::System, STEPS, None).unwrap();
    let output = run_admin(&["restore", "--db", text(&path), "--from", text(&copy)]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{output:?}");
    assert!(stderr.contains("stop it first"), "{stderr}");
    assert!(!directory.read_dir().unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains("replaced")
    }));
}

#[test]
fn the_running_server_writes_a_checked_snapshot_and_blocks_restore() {
    let directory = directory("running_server");
    let path = office_file(&directory);
    let snapshots = directory.join("snapshots");
    let mut server = start_server(&path, &snapshots);
    let snapshot = first_snapshot_in(&snapshots);
    assert!(snapshot.to_string_lossy().ends_with(".sqlite.zst"));
    assert!(backup::is_zstd_file(&snapshot).unwrap());
    let decompressed = directory.join("checked.sqlite");
    backup::decompress_to(&snapshot, &decompressed).unwrap();
    assert_eq!(practice_name(&decompressed), "Before");
    let output = run_admin(&["restore", "--db", text(&path), "--from", text(&snapshot)]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{output:?}");
    assert!(stderr.contains("stop it first"), "{stderr}");
    assert!(server.signal_and_wait("-TERM").success());
    rename_practice(&path, "After");
    let restored = run_admin(&["restore", "--db", text(&path), "--from", text(&snapshot)]);
    assert!(restored.status.success(), "{restored:?}");
    assert_eq!(practice_name(&path), "Before");
}

#[test]
fn admin_backup_writes_a_checked_copy_and_exits_zero() {
    let directory = directory("admin_backup");
    let path = office_file(&directory);
    let copy = directory.join("copy.sqlite");
    let output = run_admin(&["backup", "--db", text(&path), "--to", text(&copy)]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(practice_name(&copy), "Before");
}

#[test]
fn admin_backup_of_a_database_whose_copy_fails_its_check_exits_non_zero() {
    let directory = directory("admin_backup_bad");
    let path = office_file(&directory);
    unbalance(&path);
    let copy = directory.join("copy.sqlite");
    let output = run_admin(&["backup", "--db", text(&path), "--to", text(&copy)]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{output:?}");
    assert!(stderr.contains(UNBALANCED_ENTRY), "{stderr}");
    assert!(!copy.exists());
    assert!(directory.join("copy.sqlite.failed").exists());
}

#[test]
fn admin_backup_works_on_a_database_at_another_schema_version() {
    let directory = directory("admin_backup_other_version");
    let path = office_file(&directory);
    Db::open(&path, Clock::System)
        .unwrap()
        .conn()
        .pragma_update(None, "user_version", 999)
        .unwrap();
    let copy = directory.join("copy.sqlite");
    let output = run_admin(&["backup", "--db", text(&path), "--to", text(&copy)]);
    assert!(output.status.success(), "{output:?}");
}

#[test]
fn admin_restore_puts_the_copy_in_place_and_keeps_the_replaced_file() {
    let directory = directory("admin_restore");
    let path = office_file(&directory);
    let copy = directory.join("copy.sqlite");
    assert!(
        run_admin(&["backup", "--db", text(&path), "--to", text(&copy)])
            .status
            .success()
    );
    rename_practice(&path, "Replaced");
    let output = run_admin(&["restore", "--db", text(&path), "--from", text(&copy)]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(practice_name(&path), "Before");
    let replaced: Vec<PathBuf> = fs::read_dir(&directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("office.sqlite.replaced-")
        })
        .collect();
    assert_eq!(replaced.len(), 1, "{replaced:?}");
    assert_eq!(practice_name(&replaced[0]), "Replaced");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains(text(&replaced[0])), "{stdout}");
}

#[test]
fn admin_restore_message_leaves_out_replaced_files_from_earlier_restores() {
    let directory = directory("admin_restore_old_replaced");
    let path = office_file(&directory);
    let copy = directory.join("copy.sqlite");
    assert!(
        run_admin(&["backup", "--db", text(&path), "--to", text(&copy)])
            .status
            .success()
    );
    let old = directory.join("office.sqlite.replaced-20200101T000000");
    fs::write(&old, "old").unwrap();
    let output = run_admin(&["restore", "--db", text(&path), "--from", text(&copy)]);
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(!stdout.contains(text(&old)), "{stdout}");
    let set_aside: Vec<PathBuf> = files_with_prefix(&directory, "office.sqlite.replaced-")
        .into_iter()
        .filter(|file| file != &old)
        .collect();
    assert!(!set_aside.is_empty(), "{set_aside:?}");
    for file in &set_aside {
        assert!(stdout.contains(text(file)), "{stdout}");
    }
}

#[test]
fn admin_restore_onto_an_existing_database_names_it_and_its_stale_companions() {
    let directory = directory("admin_restore_existing_wal");
    let path = office_file(&directory);
    let copy = directory.join("copy.sqlite");
    assert!(
        run_admin(&["backup", "--db", text(&path), "--to", text(&copy)])
            .status
            .success()
    );
    fs::write(directory.join("office.sqlite-wal"), "stale wal").unwrap();
    fs::write(directory.join("office.sqlite-shm"), "stale shm").unwrap();
    let output = run_admin(&["restore", "--db", text(&path), "--from", text(&copy)]);
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let set_aside = files_with_prefix(&directory, "office.sqlite.replaced-");
    assert_eq!(set_aside.len(), 3, "{set_aside:?}");
    for file in &set_aside {
        assert!(stdout.contains(text(file)), "{stdout}");
    }
}

#[test]
fn admin_restore_onto_a_missing_database_names_the_stale_wal_it_set_aside() {
    let directory = directory("admin_restore_missing_wal");
    let path = office_file(&directory);
    let copy = directory.join("copy.sqlite");
    assert!(
        run_admin(&["backup", "--db", text(&path), "--to", text(&copy)])
            .status
            .success()
    );
    fs::remove_file(&path).unwrap();
    let wal = directory.join("office.sqlite-wal");
    let shm = directory.join("office.sqlite-shm");
    fs::write(&wal, "stale wal").unwrap();
    fs::write(&shm, "stale shm").unwrap();
    let output = run_admin(&["restore", "--db", text(&path), "--from", text(&copy)]);
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(!stdout.contains("there was no file to replace"), "{stdout}");
    let set_aside = files_with_prefix(&directory, "office.sqlite.replaced-");
    assert_eq!(set_aside.len(), 2, "{set_aside:?}");
    for file in &set_aside {
        assert!(stdout.contains(text(file)), "{stdout}");
    }
    let set_aside_wal = set_aside
        .iter()
        .find(|file| {
            file.file_name()
                .unwrap()
                .to_string_lossy()
                .ends_with("-wal")
        })
        .expect("the stale wal must be set aside");
    assert_eq!(fs::read(set_aside_wal).unwrap(), b"stale wal");
    assert_eq!(practice_name(&path), "Before");
}

#[test]
fn admin_restore_onto_a_missing_database_with_nothing_beside_it_says_there_was_no_file_to_replace()
{
    let directory = directory("admin_restore_missing");
    let path = office_file(&directory);
    let copy = directory.join("copy.sqlite");
    assert!(
        run_admin(&["backup", "--db", text(&path), "--to", text(&copy)])
            .status
            .success()
    );
    let target = directory.join("new.sqlite");
    let output = run_admin(&["restore", "--db", text(&target), "--from", text(&copy)]);
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("there was no file to replace"), "{stdout}");
    assert_eq!(practice_name(&target), "Before");
}

fn files_with_prefix(directory: &Path, prefix: &str) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(prefix)
        })
        .collect();
    found.sort();
    found
}

#[cfg(unix)]
#[test]
fn stopping_the_demo_server_removes_its_private_database_and_wal_files() {
    use std::io::{BufRead, BufReader};
    use std::os::unix::fs::PermissionsExt;
    use std::sync::mpsc;

    let scratch = crate::common::unique_temp_dir("demo-sigterm");
    let child = Command::new(env!("CARGO_BIN_EXE_prakari-server"))
        .args(["--demo", "--bind", "127.0.0.1:0"])
        .env("TMPDIR", scratch.as_ref())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut server = RunningServer(child);
    let stderr = server.0.stderr.take().unwrap();
    let (ready, wait) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if line.starts_with("prakari-server listening on ") {
                let _ = ready.send(());
                break;
            }
        }
    });
    wait.recv_timeout(SNAPSHOT_LIMIT).unwrap();
    let directories: Vec<_> = fs::read_dir(&scratch)
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(directories.len(), 1);
    let directory = directories[0].path();
    assert_eq!(
        fs::metadata(&directory).unwrap().permissions().mode() & 0o077,
        0
    );
    assert!(directory.join("demo.sqlite").is_file());
    assert!(server.signal_and_wait("-TERM").success());
    assert_eq!(fs::read_dir(&scratch).unwrap().count(), 0);
}
