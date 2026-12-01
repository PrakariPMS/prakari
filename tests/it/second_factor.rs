use std::net::IpAddr;

use chrono::DateTime;
use rusqlite::params;

use crate::common::*;
use prakari::commands::CommandRequest;
use prakari::db::{Clock, Db, SYSTEM_USER_ID};
use prakari::second_factor::{
    self, SecondFactorError,
    office_network::{self, Cidr},
};

const RFC_6238_SECRET: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
const DENTIST: &str = "01JA0000000000000000000181";

fn fixed_books(instant: &str) -> Books {
    let mut seeded = books();
    seeded
        .db
        .set_clock(Clock::Fixed(DateTime::parse_from_rfc3339(instant).unwrap()));
    seeded
}

fn req<'a>(user_id: &'a str, key: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id,
        idempotency_key: key,
        request_hash: key,
    }
}

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

fn seed_command(db: &Db, id: &str, user_id: &str) {
    execute(
        db,
        "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, 'enroll_second_factor', ?1, 'hash', ?2, '2026-11-04T12:00:00.000Z')",
        params![id, user_id],
    );
}

#[test]
fn user_second_factor_schema_enforces_checks_and_indexes_command_id() {
    let seeded = fixed_books("2026-11-04T12:00:00Z");
    let db = &seeded.db;
    insert_user_with_template(db, DENTIST, "Dr. Naomi", "dds");
    seed_command(db, "01CMD000000000000000000001", DENTIST);

    let indexes: Vec<(String, Vec<String>)> = db
        .conn()
        .prepare("SELECT name FROM pragma_index_list('user_second_factor') ORDER BY name")
        .unwrap()
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .map(Result::unwrap)
        .map(|name| {
            let columns = db
                .conn()
                .prepare(&format!(
                    "SELECT name FROM pragma_index_info('{name}') ORDER BY seqno"
                ))
                .unwrap()
                .query_map([], |row| row.get::<_, String>(0))
                .unwrap()
                .map(Result::unwrap)
                .collect();
            (name, columns)
        })
        .collect();
    assert!(
        indexes
            .iter()
            .any(|(name, cols)| name == "user_second_factor_command" && cols == &["command_id"]),
        "{indexes:?}"
    );

    let insert = |user_id: &str, secret: &str, last_step: Option<i64>| {
        db.conn().execute(
            "INSERT INTO user_second_factor (user_id, secret, enrolled_at, last_step, command_id) \
             VALUES (?1, ?2, '2026-11-04T12:00:00.000Z', ?3, '01CMD000000000000000000001')",
            params![user_id, secret, last_step],
        )
    };

    assert!(insert(DENTIST, "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJ", None).is_err());
    assert!(insert(DENTIST, "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQA", None).is_err());
    assert!(insert(DENTIST, "gezdgnbvgy3tqojqgezdgnbvgy3tqojq", None).is_err());
    assert!(insert(DENTIST, "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJ0", None).is_err());
    assert!(insert(DENTIST, "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJ1", None).is_err());
    assert!(insert(DENTIST, "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJ8", None).is_err());
    assert!(insert(DENTIST, "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJ=", None).is_err());
    assert!(insert(DENTIST, RFC_6238_SECRET, Some(-1)).is_err());
    assert!(insert(SYSTEM_USER_ID, RFC_6238_SECRET, None).is_err());

    assert!(insert(DENTIST, RFC_6238_SECRET, Some(0)).is_ok());
    execute(
        db,
        "DELETE FROM user_second_factor WHERE user_id = ?1",
        params![DENTIST],
    );
    assert!(insert(DENTIST, RFC_6238_SECRET, None).is_ok());
}

#[test]
fn accept_code_matches_rfc_6238_test_vectors_allows_adjacent_steps_and_refuses_replays() {
    let vectors = [
        (59i64, "287082", 1i64),
        (1_111_111_109, "081804", 37_037_036),
        (1_111_111_111, "050471", 37_037_037),
        (1_234_567_890, "005924", 41_152_263),
        (2_000_000_000, "279037", 66_666_666),
        (20_000_000_000, "353130", 666_666_666),
    ];
    for (unix_time, expected_code, expected_step) in vectors {
        assert_eq!(
            second_factor::accept_code(RFC_6238_SECRET, expected_code, unix_time, None),
            Some(expected_step),
            "time={unix_time}"
        );
    }

    let now = 1_234_567_890i64;
    let step = now / 30;
    let prev_code = second_factor::totp_code(RFC_6238_SECRET, step - 1).unwrap();
    let curr_code = second_factor::totp_code(RFC_6238_SECRET, step).unwrap();
    let next_code = second_factor::totp_code(RFC_6238_SECRET, step + 1).unwrap();
    let too_old = second_factor::totp_code(RFC_6238_SECRET, step - 2).unwrap();
    let too_new = second_factor::totp_code(RFC_6238_SECRET, step + 2).unwrap();

    assert_eq!(
        second_factor::accept_code(RFC_6238_SECRET, &prev_code, now, None),
        Some(step - 1)
    );
    assert_eq!(
        second_factor::accept_code(RFC_6238_SECRET, &curr_code, now, None),
        Some(step)
    );
    assert_eq!(
        second_factor::accept_code(RFC_6238_SECRET, &next_code, now, None),
        Some(step + 1)
    );
    assert_eq!(
        second_factor::accept_code(RFC_6238_SECRET, &too_old, now, None),
        None
    );
    assert_eq!(
        second_factor::accept_code(RFC_6238_SECRET, &too_new, now, None),
        None
    );

    assert_eq!(
        second_factor::accept_code(RFC_6238_SECRET, &curr_code, now, Some(step)),
        None
    );
    assert_eq!(
        second_factor::accept_code(RFC_6238_SECRET, &prev_code, now, Some(step)),
        None
    );
    assert_eq!(
        second_factor::accept_code(RFC_6238_SECRET, &next_code, now, Some(step)),
        Some(step + 1)
    );
    assert_eq!(
        second_factor::accept_code(RFC_6238_SECRET, "12345", now, None),
        None
    );
    assert_eq!(
        second_factor::accept_code(RFC_6238_SECRET, "12345a", now, None),
        None
    );
    assert_eq!(
        second_factor::accept_code("BADSECRET", &curr_code, now, None),
        None
    );
}

#[test]
fn office_network_contains_checks_ipv4_and_ipv6_cidr_edges() {
    let defaults = office_network::defaults();

    assert!(office_network::contains(&defaults, ip("127.0.0.1")));
    assert!(office_network::contains(&defaults, ip("127.255.255.255")));
    assert!(!office_network::contains(&defaults, ip("126.255.255.255")));
    assert!(!office_network::contains(&defaults, ip("128.0.0.0")));

    assert!(office_network::contains(&defaults, ip("10.0.0.0")));
    assert!(office_network::contains(&defaults, ip("10.255.255.255")));
    assert!(!office_network::contains(&defaults, ip("9.255.255.255")));
    assert!(!office_network::contains(&defaults, ip("11.0.0.0")));

    assert!(!office_network::contains(&defaults, ip("172.15.255.255")));
    assert!(office_network::contains(&defaults, ip("172.16.0.0")));
    assert!(office_network::contains(&defaults, ip("172.31.255.255")));
    assert!(!office_network::contains(&defaults, ip("172.32.0.0")));

    assert!(!office_network::contains(&defaults, ip("192.167.255.255")));
    assert!(office_network::contains(&defaults, ip("192.168.0.0")));
    assert!(office_network::contains(&defaults, ip("192.168.255.255")));
    assert!(!office_network::contains(&defaults, ip("192.169.0.0")));

    assert!(!office_network::contains(&defaults, ip("203.0.113.9")));

    assert!(office_network::contains(&defaults, ip("::1")));
    assert!(!office_network::contains(&defaults, ip("::2")));
    assert!(!office_network::contains(
        &defaults,
        ip("fbff:ffff:ffff:ffff:ffff:ffff:ffff:ffff")
    ));
    assert!(office_network::contains(&defaults, ip("fc00::")));
    assert!(office_network::contains(
        &defaults,
        ip("fdff:ffff:ffff:ffff:ffff:ffff:ffff:ffff")
    ));
    assert!(!office_network::contains(&defaults, ip("fe00::")));
    assert!(!office_network::contains(&defaults, ip("2001:db8::1")));

    assert!(office_network::contains(
        &defaults,
        ip("::ffff:192.168.1.5")
    ));
    assert!(!office_network::contains(
        &defaults,
        ip("::ffff:203.0.113.9")
    ));

    let custom = vec![
        Cidr::parse("127.0.0.0/8").unwrap(),
        Cidr::parse("192.168.10.0/24").unwrap(),
    ];
    assert!(office_network::contains(&custom, ip("192.168.10.42")));
    assert!(!office_network::contains(&custom, ip("192.168.11.1")));
    assert!(!office_network::contains(&custom, ip("10.8.0.5")));
}

#[test]
fn verify_second_factor_tracks_last_step_and_counts_five_wrong_codes_toward_lockout() {
    let mut seeded = fixed_books("2026-11-04T12:00:00Z");
    insert_user_with_template(&seeded.db, DENTIST, "Dr. Naomi", "dds");
    execute(
        &seeded.db,
        "UPDATE user SET login = 'naomi' WHERE id = ?1",
        params![DENTIST],
    );
    execute(
        &seeded.db,
        "INSERT INTO user_credential (user_id, password_hash, changed_at) \
         VALUES (?1, '$argon2id$v=19$m=19456,t=2,p=1$AAAAAAAAAAAAAAAAAAAAAA$BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB', '2026-11-04T12:00:00.000Z')",
        params![DENTIST],
    );

    let step_zero = seeded.db.now_utc().and_utc().timestamp() / 30;
    let enroll_code = second_factor::totp_code(RFC_6238_SECRET, step_zero).unwrap();
    second_factor::enroll_second_factor(
        &seeded.db,
        &req(DENTIST, "enroll-1"),
        Some(RFC_6238_SECRET),
        &enroll_code,
    )
    .unwrap();
    assert!(second_factor::has_second_factor(&seeded.db, DENTIST).unwrap());

    assert!(matches!(
        second_factor::verify_second_factor(&seeded.db, DENTIST, &enroll_code),
        Err(SecondFactorError::CodeMismatch)
    ));

    seeded.db.set_clock(Clock::Fixed(
        DateTime::parse_from_rfc3339("2026-11-04T12:00:30Z").unwrap(),
    ));
    let step_one = seeded.db.now_utc().and_utc().timestamp() / 30;
    let code_one = second_factor::totp_code(RFC_6238_SECRET, step_one).unwrap();
    second_factor::verify_second_factor(&seeded.db, DENTIST, &code_one).unwrap();
    assert!(matches!(
        second_factor::verify_second_factor(&seeded.db, DENTIST, &code_one),
        Err(SecondFactorError::CodeMismatch)
    ));

    seeded.db.set_clock(Clock::Fixed(
        DateTime::parse_from_rfc3339("2026-11-04T12:01:00Z").unwrap(),
    ));
    for _ in 0..4 {
        assert!(matches!(
            second_factor::verify_second_factor(&seeded.db, DENTIST, "000000"),
            Err(SecondFactorError::CodeMismatch)
        ));
    }

    let step_two = seeded.db.now_utc().and_utc().timestamp() / 30;
    let code_two = second_factor::totp_code(RFC_6238_SECRET, step_two).unwrap();
    assert!(matches!(
        second_factor::verify_second_factor(&seeded.db, DENTIST, &code_two),
        Err(SecondFactorError::Locked)
    ));

    seeded.db.set_clock(Clock::Fixed(
        DateTime::parse_from_rfc3339("2026-11-04T12:16:01Z").unwrap(),
    ));
    let step_later = seeded.db.now_utc().and_utc().timestamp() / 30;
    let code_later = second_factor::totp_code(RFC_6238_SECRET, step_later).unwrap();
    second_factor::verify_second_factor(&seeded.db, DENTIST, &code_later).unwrap();
}
