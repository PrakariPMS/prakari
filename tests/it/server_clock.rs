use crate::common::{insert_user_with_template, prakari_db};
use chrono::DateTime;
use prakari::commands::{self, CommandRequest};
use prakari::db::{Clock, Db};
use prakari::permissions::SECURITY_ADMIN;
use prakari::server_clock::{self, AcceptClockError, ClockBehind};

const OWNER: &str = "clock-owner";

fn clock(time: &str) -> Clock {
    Clock::Fixed(DateTime::parse_from_rfc3339(&format!("2026-11-10T{time}Z")).unwrap())
}

fn request(key: &str) -> CommandRequest<'_> {
    CommandRequest {
        user_id: OWNER,
        idempotency_key: key,
        request_hash: "hash",
    }
}

fn store(db: &Db, key: &str) -> String {
    commands::run(
        db,
        "stored_work",
        &request(key),
        SECURITY_ADMIN,
        |_, command| Ok(command.id().to_string()),
    )
    .unwrap()
}

fn prepared() -> (Db, String) {
    let mut db = prakari_db();
    db.conn()
        .execute(
            "INSERT INTO practice (id, name, timezone) VALUES ('P', 'Dental', 'UTC')",
            [],
        )
        .unwrap();
    insert_user_with_template(&db, OWNER, "Owner", "own");
    db.set_clock(clock("10:00:00"));
    let id = store(&db, "work");
    db.set_clock(clock("09:50:00"));
    (db, id)
}

fn counts(db: &Db) -> (i64, i64) {
    db.conn()
        .query_row(
            "SELECT (SELECT COUNT(*) FROM command), (SELECT COUNT(*) FROM audit_event)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
}

#[test]
fn a_clock_ten_minutes_behind_names_both_instants_and_newest_command() {
    let (db, id) = prepared();
    let failure = server_clock::check(&db).unwrap_err();
    match &failure {
        ClockBehind::Behind {
            clock,
            received_at,
            command_id,
        } => {
            assert_eq!(
                *clock,
                DateTime::parse_from_rfc3339("2026-11-10T09:50:00Z")
                    .unwrap()
                    .naive_utc()
            );
            assert_eq!(
                *received_at,
                DateTime::parse_from_rfc3339("2026-11-10T10:00:00Z")
                    .unwrap()
                    .naive_utc()
            );
            assert_eq!(command_id, &id);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        failure.to_string(),
        "this computer's clock is 10 minutes behind the last recorded work: the clock reads 2026-11-10T09:50:00.000Z and the newest command was received at 2026-11-10T10:00:00.000Z. Fix the clock, or run `prakari-admin accept-clock --db <file>` to continue with this clock."
    );
}

#[test]
fn a_clock_thirty_seconds_behind_is_accepted() {
    let (mut db, _) = prepared();
    db.set_clock(clock("09:59:30"));
    assert!(server_clock::check(&db).is_ok());
}

#[test]
fn a_clock_exactly_two_minutes_behind_is_accepted() {
    let (mut db, _) = prepared();
    db.set_clock(clock("09:58:00.000"));
    assert!(server_clock::check(&db).is_ok());
}

#[test]
fn a_clock_two_minutes_and_one_millisecond_behind_is_refused() {
    let (mut db, _) = prepared();
    db.set_clock(clock("09:57:59.999"));
    assert!(matches!(
        server_clock::check(&db),
        Err(ClockBehind::Behind { .. })
    ));
}

#[test]
fn an_empty_database_is_accepted() {
    assert!(server_clock::check(&prakari_db()).is_ok());
}

#[test]
fn accepting_a_behind_clock_records_owner_command_and_audit_at_the_behind_instant() {
    let (db, id) = prepared();
    let before = counts(&db);
    let accepted = server_clock::accept_clock(&db, &request("accept")).unwrap();
    assert_eq!(accepted, id);
    assert_eq!(counts(&db), (before.0 + 1, before.1 + 1));
    let (accepting, command): (String, (String, String, String)) = db
        .conn()
        .query_row(
            "SELECT id, operation, user_id, received_at FROM command WHERE result = ?1",
            [&accepted],
            |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?, r.get(3)?))),
        )
        .unwrap();
    assert_eq!(
        command,
        (
            "accept_clock".into(),
            OWNER.into(),
            "2026-11-10T09:50:00.000Z".into()
        )
    );
    let audit: (String, String, String, String, String, String) = db.conn().query_row("SELECT action, target_table, target_id, user_id, occurred_at, outcome FROM audit_event WHERE command_id = ?1", [&accepting], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))).unwrap();
    assert_eq!(
        audit,
        (
            "accept_clock".into(),
            "command".into(),
            id,
            OWNER.into(),
            "2026-11-10T09:50:00.000Z".into(),
            "success".into()
        )
    );
    assert!(server_clock::check(&db).is_ok());
}

#[test]
fn acceptance_expires_after_newer_work_and_another_backward_step() {
    let (mut db, _) = prepared();
    server_clock::accept_clock(&db, &request("accept")).unwrap();
    db.set_clock(clock("10:05:00"));
    let newest = store(&db, "later");
    db.set_clock(clock("09:50:00"));
    match server_clock::check(&db).unwrap_err() {
        ClockBehind::Behind { command_id, .. } => assert_eq!(command_id, newest),
        other => panic!("{other:?}"),
    }
}

#[test]
fn accepting_a_clock_within_tolerance_refuses_without_writing_rows() {
    let (mut db, _) = prepared();
    for time in ["09:58:00", "10:00:00", "10:05:00"] {
        db.set_clock(clock(time));
        let before = counts(&db);
        let result = server_clock::accept_clock(&db, &request(time));
        assert_eq!(counts(&db), before);
        assert!(matches!(result, Err(AcceptClockError::NothingToAccept)));
        assert_eq!(result.unwrap_err().to_string(), "nothing to accept");
    }
}

#[test]
fn lag_minutes_round_up_in_the_exact_message() {
    let (mut db, _) = prepared();
    assert_eq!(
        server_clock::check(&db).unwrap_err().to_string(),
        "this computer's clock is 10 minutes behind the last recorded work: the clock reads 2026-11-10T09:50:00.000Z and the newest command was received at 2026-11-10T10:00:00.000Z. Fix the clock, or run `prakari-admin accept-clock --db <file>` to continue with this clock."
    );
    db.set_clock(clock("09:57:59.999"));
    assert_eq!(
        server_clock::check(&db).unwrap_err().to_string(),
        "this computer's clock is 3 minutes behind the last recorded work: the clock reads 2026-11-10T09:57:59.999Z and the newest command was received at 2026-11-10T10:00:00.000Z. Fix the clock, or run `prakari-admin accept-clock --db <file>` to continue with this clock."
    );
}

#[test]
fn acceptance_denied_without_security_admin_writes_one_denied_row_and_no_command() {
    let (db, _) = prepared();
    insert_user_with_template(&db, "front-desk", "Front desk", "fd");
    let before = counts(&db);
    let result = server_clock::accept_clock(
        &db,
        &CommandRequest {
            user_id: "front-desk",
            idempotency_key: "denied",
            request_hash: "hash",
        },
    );
    assert!(matches!(
        result,
        Err(AcceptClockError::Command(
            commands::CommandError::Forbidden {
                permission: prakari::permissions::Permission::SecurityAdmin
            }
        ))
    ));
    assert_eq!(counts(&db), (before.0, before.1 + 1));
    let audit: (String, String, String) = db
        .conn()
        .query_row(
            "SELECT outcome, action, permission FROM audit_event ORDER BY position DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        audit,
        (
            "denied".into(),
            "accept_clock".into(),
            "security.admin".into()
        )
    );
}

#[test]
fn an_audit_insert_failure_rolls_back_the_acceptance_command() {
    let (db, _) = prepared();
    db.conn().execute_batch("CREATE TRIGGER reject_accept BEFORE INSERT ON audit_event WHEN NEW.action = 'accept_clock' BEGIN SELECT RAISE(ABORT, 'audit unavailable'); END;").unwrap();
    let before = counts(&db);
    assert!(server_clock::accept_clock(&db, &request("accept")).is_err());
    assert_eq!(counts(&db), before);
    assert!(matches!(
        server_clock::check(&db),
        Err(ClockBehind::Behind { .. })
    ));
}

#[test]
fn accepting_an_empty_database_refuses_without_writing_rows() {
    let db = prakari_db();
    assert!(matches!(
        server_clock::accept_clock(&db, &request("empty")),
        Err(AcceptClockError::NothingToAccept)
    ));
    assert_eq!(counts(&db), (0, 0));
}

#[test]
fn the_latest_acceptance_covers_the_newest_command_despite_a_backward_clock() {
    let (mut db, _) = prepared();
    server_clock::accept_clock(&db, &request("first")).unwrap();
    db.set_clock(clock("10:05:00"));
    store(&db, "later");
    db.set_clock(clock("09:40:00"));
    server_clock::accept_clock(&db, &request("second")).unwrap();
    assert!(server_clock::check(&db).is_ok());
}
