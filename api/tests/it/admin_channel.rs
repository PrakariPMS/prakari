use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use api::admin::{self, AdminError, Command};
use api::admin_channel;
use api::session::Sessions;
use api::startup;
use prakari::backup::{BackupError, ServerLock};
use prakari::db::{Clock, Db};
use prakari::migrations::STEPS;

use crate::admin_setup::office_file;
use crate::backup::{RunningServer, run_admin, start_server, text};
use crate::common::TempPath;

const REACH_FAILURE: &str = "prakari-server is running but its admin channel cannot be reached";
const WAIT_LIMIT: Duration = Duration::from_secs(120);
const POLL_INTERVAL: Duration = Duration::from_millis(50);
const OLD_ROOM_TERMINATED: &str =
    "SELECT terminated_on IS NOT NULL FROM operatory WHERE name = 'Old Room'";
const STORE_WRITES: &str = "CREATE TEMP TABLE store_writes (command_id TEXT NOT NULL);
     CREATE TEMP TRIGGER store_writes_log AFTER INSERT ON command
     BEGIN INSERT INTO store_writes VALUES (NEW.id); END;";

struct Served {
    path: TempPath,
    store: api::store::Store,
    sessions: Sessions,
    address: SocketAddr,
}

async fn serve(name: &str) -> Served {
    let path = office_file(name);
    let store = startup::database_store(&path, Clock::System, STEPS, None).unwrap();
    store
        .call(|db| db.conn().execute_batch(STORE_WRITES).unwrap())
        .await
        .unwrap();
    let sessions = Sessions::default();
    let address = admin_channel::start(&path, store.clone(), sessions.clone())
        .await
        .unwrap();
    Served {
        path,
        store,
        sessions,
        address,
    }
}

fn words_vec(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| word.to_string()).collect()
}

fn command(words: &[&str]) -> Command {
    admin::parse(words_vec(words)).unwrap()
}

async fn run_in_background(words: &[&str], password: &str) -> Result<String, AdminError> {
    let argv = words_vec(words);
    let command = admin::parse(argv.iter().cloned()).unwrap();
    let password = password.to_string();
    tokio::task::spawn_blocking(move || {
        admin::run_with_arguments(&command, &argv, &password, Clock::System)
    })
    .await
    .unwrap()
}

fn stored_flag(path: &Path, sql: &str) -> i64 {
    Db::open_prakari(path, Clock::System)
        .unwrap()
        .conn()
        .query_row(sql, [], |row| row.get(0))
        .unwrap()
}

fn post(port: u16, authorization: Option<&str>, body: &str) -> (u16, String) {
    let authorization = authorization
        .map(|value| format!("Authorization: {value}\r\n"))
        .unwrap_or_default();
    let request = format!(
        "POST /admin/command HTTP/1.1\r\nHost: 127.0.0.1\r\n{authorization}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    stream.write_all(request.as_bytes()).unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    let status = reply.split_whitespace().nth(1).unwrap().parse().unwrap();
    let text = reply.split_once("\r\n\r\n").unwrap().1.to_string();
    (status, text)
}

fn token_in(database: &Path) -> (u16, String) {
    let contents = std::fs::read_to_string(admin_channel::token_path(database)).unwrap();
    let mut lines = contents.lines();
    (
        lines.next().unwrap().parse().unwrap(),
        lines.next().unwrap().to_string(),
    )
}

fn wait_for_token_file(database: &Path) {
    let deadline = Instant::now() + WAIT_LIMIT;
    while !admin_channel::token_path(database).exists() {
        assert!(Instant::now() < deadline, "the server wrote no token file");
        thread::sleep(POLL_INTERVAL);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_admin_write_while_the_server_runs_is_executed_by_the_store_connection() {
    let served = serve("admin_channel_store_runs_it").await;
    let message = run_in_background(
        &[
            "operatory-hide",
            "--db",
            text(&served.path),
            "--operatory-name",
            "Old Room",
        ],
        "",
    )
    .await
    .unwrap();
    assert!(message.ends_with("hidden after today"), "{message}");
    let written_by_store: i64 = served
        .store
        .call(|db| {
            db.conn()
                .query_row("SELECT COUNT(*) FROM store_writes", [], |row| row.get(0))
                .unwrap()
        })
        .await
        .unwrap();
    assert_eq!(written_by_store, 1);
    assert_eq!(
        stored_flag(&served.path, OLD_ROOM_TERMINATED),
        1,
        "the change reached the file"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn admin_refuses_to_open_the_database_while_another_holder_has_the_lock_and_no_channel_answers()
 {
    let path = office_file("admin_channel_unreachable");
    let _server = ServerLock::acquire(&path).unwrap();
    let failure = run_in_background(
        &[
            "operatory-hide",
            "--db",
            text(&path),
            "--operatory-name",
            "Old Room",
        ],
        "",
    )
    .await
    .unwrap_err();
    assert!(failure.to_string().starts_with(REACH_FAILURE), "{failure}");
    assert_eq!(stored_flag(&path, OLD_ROOM_TERMINATED), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_channel_refuses_a_missing_or_wrong_token_with_401_and_runs_nothing() {
    let served = serve("admin_channel_token").await;
    let (port, token) = token_in(&served.path);
    let body = serde_json::json!({
        "arguments": ["operatory-hide", "--db", text(&served.path), "--operatory-name", "Old Room"],
        "password": "",
    })
    .to_string();
    let wrong = format!("Bearer {}", "0".repeat(token.len()));
    let shorter = format!("Bearer {}", &token[1..]);
    let bare = token.clone();
    let refused_body = body.clone();
    let refused = tokio::task::spawn_blocking(move || {
        [
            post(port, None, &refused_body).0,
            post(port, Some(&wrong), &refused_body).0,
            post(port, Some(&shorter), &refused_body).0,
            post(port, Some(&bare), &refused_body).0,
        ]
    })
    .await
    .unwrap();
    assert_eq!(refused, [401, 401, 401, 401]);
    assert_eq!(stored_flag(&served.path, OLD_ROOM_TERMINATED), 0);
    let bearer = format!("Bearer {token}");
    let accepted = tokio::task::spawn_blocking(move || post(port, Some(&bearer), &body).0)
        .await
        .unwrap();
    assert_eq!(accepted, 200);
    assert_eq!(stored_flag(&served.path, OLD_ROOM_TERMINATED), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_channel_listens_on_the_loopback_address_only_and_the_token_file_is_private() {
    let served = serve("admin_channel_loopback").await;
    assert_eq!(served.address.ip(), Ipv4Addr::LOCALHOST);
    let (port, token) = token_in(&served.path);
    assert_eq!(port, served.address.port());
    assert_eq!(token.len(), 64);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(admin_channel::token_path(&served.path))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_channel_refuses_backup_restore_and_export() {
    let served = serve("admin_channel_no_backup").await;
    let (port, token) = token_in(&served.path);
    let db = text(&served.path);
    for arguments in [
        vec!["backup", "--db", &db, "--to", "elsewhere"],
        vec!["restore", "--db", &db, "--from", "elsewhere"],
        vec!["export", "--db", &db, "--to", "elsewhere"],
    ] {
        let body = serde_json::json!({ "arguments": arguments, "password": "" }).to_string();
        let bearer = format!("Bearer {token}");
        let (status, reply) = tokio::task::spawn_blocking(move || post(port, Some(&bearer), &body))
            .await
            .unwrap();
        assert_eq!(status, 400, "{arguments:?}");
        assert_eq!(
            reply, "backup, restore and export do not use the admin channel",
            "{arguments:?}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_channel_refuses_a_request_with_a_stray_field_and_runs_nothing() {
    let served = serve("admin_channel_stray").await;
    let (port, token) = token_in(&served.path);
    let body = serde_json::json!({
        "arguments": ["operatory-hide", "--db", text(&served.path), "--operatory-name", "Old Room"],
        "password": "",
        "dry_run": true,
    })
    .to_string();
    let bearer = format!("Bearer {token}");
    let (status, reply) = tokio::task::spawn_blocking(move || post(port, Some(&bearer), &body))
        .await
        .unwrap();
    assert_eq!(status, 400);
    assert!(reply.contains("unknown field `dry_run`"), "{reply}");
    assert_eq!(stored_flag(&served.path, OLD_ROOM_TERMINATED), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deactivation_sent_through_the_channel_closes_that_users_sessions_only() {
    let served = serve("admin_channel_deactivate").await;
    let (front_desk, owner) = served
        .store
        .call(|db| {
            db.conn()
                .execute(
                    "UPDATE user SET login = 'front' WHERE name = 'Front Desk'",
                    [],
                )
                .unwrap();
            let id = |name: &str| -> String {
                db.conn()
                    .query_row("SELECT id FROM user WHERE name = ?1", [name], |row| {
                        row.get(0)
                    })
                    .unwrap()
            };
            (id("Front Desk"), id("Owner"))
        })
        .await
        .unwrap();
    served
        .sessions
        .open("front-token".into(), "front-session".into(), front_desk);
    served
        .sessions
        .open("owner-token".into(), "owner-session".into(), owner.clone());
    let message = run_in_background(
        &[
            "deactivate-user",
            "--db",
            text(&served.path),
            "--login",
            "front",
        ],
        "",
    )
    .await
    .unwrap();
    assert_eq!(message, "deactivated front");
    assert_eq!(served.sessions.user_for("front-token"), None);
    assert_eq!(served.sessions.user_for("owner-token"), Some(owner));
}

#[test]
fn direct_admin_work_runs_while_admin_holds_the_server_lock() {
    let path = office_file("admin_channel_lock_held");
    let during = admin::with_direct_database(&path, Clock::System, |_| {
        Ok(ServerLock::acquire(&path).map(drop))
    })
    .unwrap();
    assert!(matches!(during, Err(BackupError::ServerRunning(_))));
}

#[test]
fn with_the_server_stopped_admin_writes_directly_and_frees_the_lock_when_it_closes() {
    let path = office_file("admin_channel_direct");
    let hide = command(&[
        "operatory-hide",
        "--db",
        text(&path),
        "--operatory-name",
        "Old Room",
    ]);
    let message = admin::run(&hide, "", Clock::System).unwrap();
    assert!(message.ends_with("hidden after today"), "{message}");
    assert_eq!(stored_flag(&path, OLD_ROOM_TERMINATED), 1);
    let deadline = Instant::now() + WAIT_LIMIT;
    while ServerLock::acquire(&path).is_err() {
        assert!(Instant::now() < deadline, "admin kept the server lock");
        thread::sleep(POLL_INTERVAL);
    }
}

#[test]
fn a_running_server_process_takes_admin_writes_through_its_channel() {
    let path = office_file("admin_channel_process");
    let snapshots = path.parent().unwrap().join("snapshots");
    let _server: RunningServer = start_server(&path, &snapshots);
    wait_for_token_file(&path);
    let output = run_admin(&[
        "operatory-hide",
        "--db",
        text(&path),
        "--operatory-name",
        "Old Room",
    ]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(stored_flag(&path, OLD_ROOM_TERMINATED), 1);
}

#[test]
fn every_write_command_survives_the_trip_through_its_arguments() {
    let database = "office.sqlite";
    let commands = [
        vec!["set-password", "--db", database, "--login", "dana"],
        vec![
            "create-user",
            "--db",
            database,
            "--login",
            "dana",
            "--name",
            "Dana",
            "--template",
            "fd",
            "--office",
            "O1",
        ],
        vec!["deactivate-user", "--db", database, "--login", "dana"],
        vec!["reactivate-user", "--db", database, "--login", "dana"],
        vec!["operatory-hide", "--db", database, "--operatory", "O9"],
        vec![
            "operatory-hide",
            "--db",
            database,
            "--operatory-name",
            "Old Room",
            "--on",
            "2026-11-08",
        ],
        vec!["operatory-unhide", "--db", database, "--operatory", "O9"],
        vec![
            "operatory-kind",
            "--db",
            database,
            "--operatory",
            "O9",
            "--kind",
            "note_lane",
        ],
        vec![
            "provider-hide",
            "--db",
            database,
            "--provider-name",
            "Dr. Rivera",
        ],
        vec!["provider-unhide", "--db", database, "--provider", "P1"],
        vec![
            "provider-role",
            "--db",
            database,
            "--provider",
            "P1",
            "--role",
            "none",
        ],
        vec![
            "provider-role",
            "--db",
            database,
            "--provider",
            "P1",
            "--role",
            "dentist",
        ],
        vec![
            "appointment-type-booking",
            "--db",
            database,
            "--appointment-type-name",
            "Hygiene",
            "--role",
            "hygienist",
            "--default-minutes",
            "50",
            "--exam-minutes",
            "10",
        ],
        vec![
            "appointment-type-booking",
            "--db",
            database,
            "--appointment-type",
            "T1",
        ],
    ];
    for words in commands {
        let original = command(&words);
        assert!(original.is_write());
    }
}

#[cfg(unix)]
fn assert_signal_stops_the_server_and_removes_its_admin_file(name: &str, signal: &str) {
    let path = office_file(name);
    let snapshots = path.parent().unwrap().join("snapshots");
    let mut server = start_server(&path, &snapshots);
    wait_for_token_file(&path);
    let status = server.signal_and_wait(signal);
    assert!(status.success(), "{status:?}");
    assert!(!admin_channel::token_path(&path).exists());
}

#[cfg(unix)]
#[test]
fn a_server_that_stops_cleanly_on_sigint_leaves_no_admin_file_behind() {
    assert_signal_stops_the_server_and_removes_its_admin_file("admin_channel_sigint", "-INT");
}

#[cfg(unix)]
#[test]
fn a_server_that_stops_cleanly_on_sigterm_leaves_no_admin_file_behind() {
    assert_signal_stops_the_server_and_removes_its_admin_file("admin_channel_sigterm", "-TERM");
}

#[test]
fn a_direct_admin_write_removes_the_stale_admin_file_a_crashed_server_left() {
    let path = office_file("admin_channel_stale");
    let stale = admin_channel::token_path(&path);
    std::fs::write(&stale, "1\nstale-token\n").unwrap();
    let hide = command(&[
        "operatory-hide",
        "--db",
        text(&path),
        "--operatory-name",
        "Old Room",
    ]);
    admin::run(&hide, "", Clock::System).unwrap();
    assert!(!stale.exists());
    assert_eq!(stored_flag(&path, OLD_ROOM_TERMINATED), 1);
}

#[cfg(unix)]
#[test]
fn after_a_killed_server_the_next_admin_write_goes_direct_and_removes_the_stale_file() {
    let path = office_file("admin_channel_killed");
    let snapshots = path.parent().unwrap().join("snapshots");
    let mut server = start_server(&path, &snapshots);
    wait_for_token_file(&path);
    server.signal_and_wait("-KILL");
    let deadline = Instant::now() + WAIT_LIMIT;
    let output = loop {
        let output = run_admin(&[
            "operatory-hide",
            "--db",
            text(&path),
            "--operatory-name",
            "Old Room",
        ]);
        if output.status.success() || Instant::now() > deadline {
            break output;
        }
        thread::sleep(POLL_INTERVAL);
    };
    assert!(output.status.success(), "{output:?}");
    assert!(!admin_channel::token_path(&path).exists());
    assert_eq!(stored_flag(&path, OLD_ROOM_TERMINATED), 1);
}

fn request_a_stale_file_sends_to_a_stranger(name: &str, words: &[&str]) -> String {
    let path = office_file(name);
    let _holder = ServerLock::acquire(&path).unwrap();
    let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    std::fs::write(
        admin_channel::token_path(&path),
        format!("{port}\nstale-token\n"),
    )
    .unwrap();
    let mut words = words.to_vec();
    words.extend(["--db", text(&path)]);
    let argv = words_vec(&words);
    let reset = admin::parse(argv.iter().cloned()).unwrap();
    let (finished, outcome) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let _ = finished.send(admin::run_with_arguments(
            &reset,
            &argv,
            "a-new-password",
            Clock::System,
        ));
    });
    listener.set_nonblocking(true).unwrap();
    let deadline = Instant::now() + WAIT_LIMIT;
    let mut stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(failure) if failure.kind() == std::io::ErrorKind::WouldBlock => {
                assert!(
                    Instant::now() < deadline,
                    "admin never connected to the port in the stale file"
                );
                thread::sleep(POLL_INTERVAL);
            }
            Err(failure) => panic!("{failure}"),
        }
    };
    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut request = String::new();
    let mut chunk = [0_u8; 4096];
    while !request.contains("a-new-password") {
        let read = stream.read(&mut chunk).unwrap();
        assert!(read > 0, "{request}");
        request.push_str(&String::from_utf8_lossy(&chunk[..read]));
    }
    drop(stream);
    let _ = outcome
        .recv_timeout(WAIT_LIMIT)
        .expect("admin did not finish after the listener closed");
    request
}

#[test]
fn while_another_process_holds_the_lock_a_stale_admin_file_sends_the_token_and_set_password_password_to_whoever_listens_on_its_port()
 {
    let request = request_a_stale_file_sends_to_a_stranger(
        "admin_channel_residual_set_password",
        &["set-password", "--login", "owner"],
    );
    assert!(
        request.contains("Authorization: Bearer stale-token"),
        "{request}"
    );
    assert!(request.contains("a-new-password"), "{request}");
}

#[test]
fn while_another_process_holds_the_lock_a_stale_admin_file_sends_the_token_and_create_user_password_to_whoever_listens_on_its_port()
 {
    let request = request_a_stale_file_sends_to_a_stranger(
        "admin_channel_residual_create_user",
        &[
            "create-user",
            "--login",
            "dana",
            "--name",
            "Dana",
            "--template",
            "fd",
        ],
    );
    assert!(
        request.contains("Authorization: Bearer stale-token"),
        "{request}"
    );
    assert!(request.contains("a-new-password"), "{request}");
}
