use api::{admin, startup};
use chrono::DateTime;
use prakari::db::{Clock, Db};
use prakari::migrations::STEPS;

fn clock(time: &str) -> Clock {
    Clock::Fixed(DateTime::parse_from_rfc3339(&format!("2026-11-10T{time}Z")).unwrap())
}

fn work(db: &Db) {
    db.conn().execute("INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) SELECT 'work', id, 'work', 'work', 'hash', '', '2026-11-10T10:00:00.000Z' FROM user WHERE login = 'owner'", []).unwrap();
}

#[tokio::test]
async fn file_startup_refuses_a_behind_clock_with_the_exact_fix_message() {
    let path = super::admin_setup::office_file("clock_refusal");
    let db = Db::open_prakari(&path, clock("10:00:00")).unwrap();
    work(&db);
    drop(db);
    let failure = startup::database_store(&path, clock("09:50:00"), STEPS, None)
        .err()
        .unwrap();
    assert_eq!(
        failure.to_string(),
        "this computer's clock is 10 minutes behind the last recorded work: the clock reads 2026-11-10T09:50:00.000Z and the newest command was received at 2026-11-10T10:00:00.000Z. Fix the clock, or run `prakari-admin accept-clock --db <file>` to continue with this clock."
    );
}

#[tokio::test]
async fn an_owner_acceptance_allows_file_startup_with_the_behind_clock() {
    let path = super::admin_setup::office_file("clock_acceptance");
    let db = Db::open_prakari(&path, clock("10:00:00")).unwrap();
    work(&db);
    drop(db);
    let command = admin::Command::AcceptClock {
        database: path.to_path_buf(),
    };
    assert_eq!(
        admin::run(&command, "", clock("09:50:00")).unwrap(),
        "accepted clock"
    );
    let store = startup::database_store(&path, clock("09:50:00"), STEPS, None).unwrap();
    drop(store);
}
