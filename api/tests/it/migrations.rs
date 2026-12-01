use std::fs;
use std::path::Path;

use crate::common::TempPath;
use std::process::{Child, Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use api::startup;
use prakari::db::{Clock, Db};
use prakari::migrations::{self, Change, STEPS, Step};

const EXIT_LIMIT: Duration = Duration::from_secs(120);
const POLL_INTERVAL: Duration = Duration::from_millis(50);

const CREATE_PROBE: Step = Step {
    version: 1,
    change: Change::Sql(
        "CREATE TABLE startup_probe (version INTEGER NOT NULL) STRICT;
         INSERT INTO startup_probe VALUES (1);",
    ),
    rebuilds_tables: false,
};
const FAILING_STEP: Step = Step {
    version: 2,
    change: Change::Sql("INSERT INTO no_such_table VALUES (2);"),
    rebuilds_tables: false,
};

fn office_file_at(name: &str, version: i64) -> TempPath {
    let path = crate::common::unique_temp_dir(&format!("migrations_{name}")).file("office.sqlite");
    let db = Db::create_prakari_file(&path, Clock::System).unwrap();
    db.conn()
        .pragma_update(None, "user_version", version)
        .unwrap();
    path
}

fn office_file(name: &str) -> TempPath {
    office_file_at(name, migrations::latest_version(STEPS))
}

fn version(path: &Path) -> i64 {
    Db::open(path, Clock::System)
        .unwrap()
        .conn()
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap()
}

fn files_beside(path: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(path.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn without_lock_file(names: Vec<String>) -> Vec<String> {
    names
        .into_iter()
        .filter(|name| !name.ends_with(".lock"))
        .collect()
}

fn newer_than_this_binary(name: &str) -> TempPath {
    office_file_at(name, migrations::latest_version(STEPS) + 1)
}

fn output_within_limit(mut child: Child) -> Output {
    let deadline = Instant::now() + EXIT_LIMIT;
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > deadline {
            child.kill().unwrap();
            panic!("the server kept running instead of refusing the database");
        }
        thread::sleep(POLL_INTERVAL);
    }
    child.wait_with_output().unwrap()
}

#[tokio::test]
async fn startup_runs_the_pending_steps_before_it_serves_the_database() {
    let path = office_file("startup_runs_steps");
    let store = startup::database_store(&path, Clock::System, &[CREATE_PROBE], None).unwrap();
    let (schema_version, probes) = store
        .call(|db| {
            let conn = db.conn();
            let schema_version: i64 = conn
                .query_row("PRAGMA user_version", [], |row| row.get(0))
                .unwrap();
            let probes: i64 = conn
                .query_row("SELECT COUNT(*) FROM startup_probe", [], |row| row.get(0))
                .unwrap();
            (schema_version, probes)
        })
        .await
        .unwrap();
    assert_eq!((schema_version, probes), (1, 1));
}

#[test]
fn startup_stops_at_a_failing_step_and_leaves_the_version_of_the_step_before() {
    let path = office_file("startup_failing_step");
    let failure =
        startup::database_store(&path, Clock::System, &[CREATE_PROBE, FAILING_STEP], None)
            .err()
            .expect("startup must stop at the failing step");
    assert!(failure.to_string().contains("step 2"), "{failure}");
    assert_eq!(version(&path), 1);
}

#[test]
fn startup_refuses_a_database_newer_than_the_binary() {
    let path = newer_than_this_binary("startup_newer");
    let failure = startup::database_store(&path, Clock::System, STEPS, None)
        .err()
        .expect("startup must refuse a newer database");
    assert!(failure.to_string().contains("newer"), "{failure}");
}

#[test]
fn the_server_exits_without_listening_when_the_database_is_newer_than_it() {
    let path = newer_than_this_binary("server_newer");
    let child = Command::new(env!("CARGO_BIN_EXE_prakari-server"))
        .args(["--db", path.to_str().unwrap(), "--bind", "127.0.0.1:0"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let output = output_within_limit(child);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{output:?}");
    assert!(stderr.contains("newer"), "{stderr}");
    assert!(!stderr.contains("listening"), "{stderr}");
}

#[test]
fn the_admin_cli_refuses_a_database_at_another_version_and_writes_nothing() {
    let path = crate::admin_setup::office_file_at_version(
        "admin_mismatch",
        Some(migrations::latest_version(STEPS) + 1),
    );
    let before = fs::read(&path).unwrap();
    let files_before = without_lock_file(files_beside(&path));
    let output = Command::new(env!("CARGO_BIN_EXE_prakari-admin"))
        .args([
            "operatory-hide",
            "--db",
            path.to_str().unwrap(),
            "--operatory-name",
            "Chair 1",
        ])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{output:?}");
    assert!(
        stderr.contains("schema version") && stderr.contains("newer than this binary"),
        "{stderr}"
    );
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(without_lock_file(files_beside(&path)), files_before);
}
