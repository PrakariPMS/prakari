use std::collections::BTreeSet;

use chrono::{DateTime, Duration};
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::dates::instant_text;
use prakari::db::{Clock, Db, IdSource, OfflineMode};
use prakari::offline_clock::{
    self, HeartbeatInput, OFFLINE_SKEW_FLAG_THRESHOLD_MS, OFFLINE_SKEW_LIMIT_MS, OfflineClockError,
};
use prakari::patients::{self, NewPerson};
use prakari::permissions::Permission;
use rusqlite::{ErrorCode, params};

use crate::common::{
    PRAKARI_CHICAGO_OFFICE, PRAKARI_OFFICE, PRAKARI_PRACTICE, assign_template, count,
    insert_prakari_chicago_office, insert_user, insert_user_with_template, prakari_db,
};

const OWNER: &str = "01JD0000000000000000008101";
const FRONT_DESK: &str = "01JD0000000000000000008102";
const SCOPED_OWNER: &str = "01JD0000000000000000008103";
const UNKNOWN_OFFICE: &str = "01JD0000000000000000008999";

fn fixed_clock(rfc3339: &str) -> Clock {
    Clock::Fixed(DateTime::parse_from_rfc3339(rfc3339).unwrap())
}

fn req<'a>(user_id: &'a str, key: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id,
        idempotency_key: key,
        request_hash: key,
    }
}

fn setup_db(server_time: &str) -> Db {
    let mut db = prakari_db();
    db.set_clock(fixed_clock(server_time));
    db.conn()
        .execute_batch(&format!(
            "INSERT INTO practice (id, name, timezone) VALUES ('{PRAKARI_PRACTICE}', 'Prakari Dental', 'America/Denver'); \
             INSERT INTO building (id, street, city, region, postal_code, timezone) \
             VALUES ('B1', '100 Main St', 'Denver', 'CO', '80202', 'America/Denver'); \
             INSERT INTO office (id, practice_id, building_id, name) \
             VALUES ('{PRAKARI_OFFICE}', '{PRAKARI_PRACTICE}', 'B1', 'Denver Main');"
        ))
        .unwrap();
    insert_user_with_template(&db, OWNER, "Practice Owner", "own");
    insert_user_with_template(&db, FRONT_DESK, "Front Desk", "fd");
    insert_user(&db, SCOPED_OWNER, "Scoped Owner");
    assign_template(&db, SCOPED_OWNER, "own", Some(PRAKARI_OFFICE));
    db
}

fn index_columns(db: &Db, table: &str, index_name: &str) -> Vec<String> {
    let mut stmt = db
        .conn()
        .prepare(&format!(
            "SELECT name FROM pragma_index_info('{index_name}') ORDER BY seqno"
        ))
        .unwrap();
    let names: Vec<String> = stmt
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    let belongs: bool = db
        .conn()
        .query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM pragma_index_list('{table}') WHERE name = ?1)"),
            [index_name],
            |row| row.get(0),
        )
        .unwrap();
    assert!(belongs, "{index_name} missing on {table}");
    names
}

fn create_sample_person(
    db: &Db,
    user_id: &str,
    key: &str,
    name: &str,
) -> Result<String, CommandError> {
    patients::create_person(
        db,
        &req(user_id, key),
        &NewPerson {
            first_name: name,
            last_name: "OfflineTest",
            birth_date: None,
            email: None,
            mobile_phone: None,
        },
    )
}

#[test]
fn office_heartbeat_table_enforces_checks_immutability_and_indexes_every_foreign_key() {
    let db = setup_db("2026-11-25T15:00:00Z");
    assert_eq!(
        index_columns(&db, "office_heartbeat", "office_heartbeat_pc_recorded"),
        vec!["office_id", "office_pc_id", "recorded_at", "position"]
    );
    assert_eq!(
        index_columns(&db, "office_heartbeat", "office_heartbeat_command"),
        vec!["command_id"]
    );
    let mut fk_stmt = db
        .conn()
        .prepare("SELECT \"from\" FROM pragma_foreign_key_list('office_heartbeat')")
        .unwrap();
    let fk_cols: BTreeSet<String> = fk_stmt
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<BTreeSet<_>>>()
        .unwrap();
    assert_eq!(
        fk_cols,
        ["command_id", "office_id"]
            .into_iter()
            .map(String::from)
            .collect()
    );
    let mut idx_stmt = db
        .conn()
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'index' AND tbl_name = 'office_heartbeat'",
        )
        .unwrap();
    let idx_names: Vec<String> = idx_stmt
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    let mut leading_cols = BTreeSet::new();
    for name in idx_names {
        let mut info = db
            .conn()
            .prepare(&format!(
                "SELECT name FROM pragma_index_info('{name}') WHERE seqno = 0"
            ))
            .unwrap();
        if let Ok(col) = info.query_row([], |row| row.get::<_, String>(0)) {
            leading_cols.insert(col);
        }
    }
    for fk in &fk_cols {
        assert!(
            leading_cols.contains(fk),
            "office_heartbeat.{fk} must be covered as seqno = 0 of an index; leading={leading_cols:?}"
        );
    }

    let recorded = offline_clock::record_heartbeat(
        &db,
        &req(OWNER, "hb-schema-valid"),
        &HeartbeatInput {
            office_pc_id: "front-desk-pc-1",
            office_id: PRAKARI_OFFICE,
            office_clock_utc: "2026-11-25T15:00:10Z",
            limit_ms: None,
        },
    )
    .unwrap();
    let command_id: String = db
        .conn()
        .query_row(
            "SELECT command_id FROM office_heartbeat WHERE id = ?1",
            [&recorded.id],
            |row| row.get(0),
        )
        .unwrap();

    let update_err = db
        .conn()
        .execute(
            "UPDATE office_heartbeat SET skew_ms = 0 WHERE id = ?1",
            [&recorded.id],
        )
        .unwrap_err();
    assert!(
        update_err
            .to_string()
            .contains("office heartbeat is immutable"),
        "{update_err}"
    );
    let delete_err = db
        .conn()
        .execute("DELETE FROM office_heartbeat WHERE id = ?1", [&recorded.id])
        .unwrap_err();
    assert!(
        delete_err
            .to_string()
            .contains("office heartbeat is immutable"),
        "{delete_err}"
    );

    let insert_sql = "INSERT INTO office_heartbeat \
        (id, position, office_pc_id, office_id, office_clock_utc, server_clock_utc, skew_ms, limit_ms, exceeds_limit, recorded_at, command_id) \
        VALUES (?1, 99, ?2, ?3, '2026-11-25T15:00:00.000Z', '2026-11-25T15:00:00.000Z', ?4, ?5, ?6, '2026-11-25T15:00:00.000Z', ?7)";

    for (id, pc_id, office_id, skew_ms, limit_ms, exceeds_limit, cmd_id, label) in [
        (
            "bad-pc-empty",
            "",
            PRAKARI_OFFICE,
            0,
            120_000,
            0,
            command_id.as_str(),
            "empty pc",
        ),
        (
            "bad-pc-spaces",
            "   ",
            PRAKARI_OFFICE,
            0,
            120_000,
            0,
            command_id.as_str(),
            "blank pc",
        ),
        (
            "bad-limit-zero",
            "pc-1",
            PRAKARI_OFFICE,
            0,
            0,
            0,
            command_id.as_str(),
            "zero limit",
        ),
        (
            "bad-limit-neg",
            "pc-1",
            PRAKARI_OFFICE,
            0,
            -5,
            0,
            command_id.as_str(),
            "neg limit",
        ),
        (
            "bad-exceeds-2",
            "pc-1",
            PRAKARI_OFFICE,
            0,
            120_000,
            2,
            command_id.as_str(),
            "exceeds=2",
        ),
        (
            "bad-exceeds-false",
            "pc-1",
            PRAKARI_OFFICE,
            120_001,
            120_000,
            0,
            command_id.as_str(),
            "inconsistent 0",
        ),
        (
            "bad-exceeds-true",
            "pc-1",
            PRAKARI_OFFICE,
            120_000,
            120_000,
            1,
            command_id.as_str(),
            "inconsistent 1",
        ),
        (
            "bad-office-fk",
            "pc-1",
            UNKNOWN_OFFICE,
            0,
            120_000,
            0,
            command_id.as_str(),
            "bad office fk",
        ),
        (
            "bad-cmd-fk",
            "pc-1",
            PRAKARI_OFFICE,
            0,
            120_000,
            0,
            "01JD0000000000000000008888",
            "bad cmd fk",
        ),
    ] {
        let err = db
            .conn()
            .execute(
                insert_sql,
                params![
                    id,
                    pc_id,
                    office_id,
                    skew_ms,
                    limit_ms,
                    exceeds_limit,
                    cmd_id
                ],
            )
            .unwrap_err();
        assert_eq!(
            err.sqlite_error_code(),
            Some(ErrorCode::ConstraintViolation),
            "{label}: {err}"
        );
    }
    let bad_pos = db
        .conn()
        .execute(
            "INSERT INTO office_heartbeat \
             (id, position, office_pc_id, office_id, office_clock_utc, server_clock_utc, skew_ms, limit_ms, exceeds_limit, recorded_at, command_id) \
             VALUES ('bad-pos', 0, 'pc-1', ?1, '2026-11-25T15:00:00.000Z', '2026-11-25T15:00:00.000Z', 0, 120000, 0, '2026-11-25T15:00:00.000Z', ?2)",
            params![PRAKARI_OFFICE, command_id],
        )
        .unwrap_err();
    assert_eq!(
        bad_pos.sqlite_error_code(),
        Some(ErrorCode::ConstraintViolation)
    );
}

#[test]
fn heartbeat_measures_zero_positive_negative_boundary_and_above_limit_skew_with_tray_warning() {
    let db = setup_db("2026-11-25T15:00:00Z");

    let zero = offline_clock::record_heartbeat(
        &db,
        &req(OWNER, "hb-zero"),
        &HeartbeatInput {
            office_pc_id: "desk-pc-1",
            office_id: PRAKARI_OFFICE,
            office_clock_utc: "2026-11-25T15:00:00Z",
            limit_ms: None,
        },
    )
    .unwrap();
    assert_eq!(zero.skew_ms, 0);
    assert_eq!(zero.limit_ms, OFFLINE_SKEW_LIMIT_MS);
    assert!(!zero.exceeds_limit);
    assert!(!zero.offline_writes_blocked);
    assert_eq!(zero.tray_warning, None);

    let ahead_exact = offline_clock::record_heartbeat(
        &db,
        &req(OWNER, "hb-ahead-exact"),
        &HeartbeatInput {
            office_pc_id: "desk-pc-1",
            office_id: PRAKARI_OFFICE,
            office_clock_utc: "2026-11-25T15:02:00.000Z",
            limit_ms: None,
        },
    )
    .unwrap();
    assert_eq!(ahead_exact.skew_ms, 120_000);
    assert!(!ahead_exact.exceeds_limit);
    assert!(!ahead_exact.offline_writes_blocked);
    assert_eq!(ahead_exact.tray_warning, None);

    let behind_exact = offline_clock::record_heartbeat(
        &db,
        &req(OWNER, "hb-behind-exact"),
        &HeartbeatInput {
            office_pc_id: "desk-pc-1",
            office_id: PRAKARI_OFFICE,
            office_clock_utc: "2026-11-25T14:58:00.000Z",
            limit_ms: None,
        },
    )
    .unwrap();
    assert_eq!(behind_exact.skew_ms, -120_000);
    assert!(!behind_exact.exceeds_limit);
    assert!(!behind_exact.offline_writes_blocked);
    assert_eq!(behind_exact.tray_warning, None);

    let ahead_over = offline_clock::record_heartbeat(
        &db,
        &req(OWNER, "hb-ahead-over"),
        &HeartbeatInput {
            office_pc_id: "desk-pc-1",
            office_id: PRAKARI_OFFICE,
            office_clock_utc: "2026-11-25T15:03:05.000Z",
            limit_ms: None,
        },
    )
    .unwrap();
    assert_eq!(ahead_over.skew_ms, 185_000);
    assert!(ahead_over.exceeds_limit);
    assert!(ahead_over.offline_writes_blocked);
    assert_eq!(
        ahead_over.tray_warning.as_deref(),
        Some(
            "Offline writes are blocked on desk-pc-1: this computer's clock is 3 minutes 5 seconds ahead of the hosted server, exceeding the 2-minute limit. Sync this computer's clock before working offline."
        )
    );

    let ahead_1ms_over = offline_clock::record_heartbeat(
        &db,
        &req(OWNER, "hb-ahead-1ms"),
        &HeartbeatInput {
            office_pc_id: "desk-pc-1",
            office_id: PRAKARI_OFFICE,
            office_clock_utc: "2026-11-25T15:02:00.001Z",
            limit_ms: None,
        },
    )
    .unwrap();
    assert_eq!(ahead_1ms_over.skew_ms, 120_001);
    assert!(ahead_1ms_over.exceeds_limit);
    assert!(ahead_1ms_over.offline_writes_blocked);
    assert_eq!(
        ahead_1ms_over.tray_warning.as_deref(),
        Some(
            "Offline writes are blocked on desk-pc-1: this computer's clock is 2 minutes 1 second ahead of the hosted server, exceeding the 2-minute limit. Sync this computer's clock before working offline."
        )
    );

    let behind_over = offline_clock::record_heartbeat(
        &db,
        &req(OWNER, "hb-behind-over"),
        &HeartbeatInput {
            office_pc_id: "desk-pc-1",
            office_id: PRAKARI_OFFICE,
            office_clock_utc: "2026-11-25T14:57:00.000Z",
            limit_ms: None,
        },
    )
    .unwrap();
    assert_eq!(behind_over.skew_ms, -180_000);
    assert!(behind_over.exceeds_limit);
    assert!(behind_over.offline_writes_blocked);
    assert_eq!(
        behind_over.tray_warning.as_deref(),
        Some(
            "Offline writes are blocked on desk-pc-1: this computer's clock is 3 minutes behind the hosted server, exceeding the 2-minute limit. Sync this computer's clock before working offline."
        )
    );

    let replayed = offline_clock::record_heartbeat(
        &db,
        &req(OWNER, "hb-behind-over"),
        &HeartbeatInput {
            office_pc_id: "desk-pc-1",
            office_id: PRAKARI_OFFICE,
            office_clock_utc: "2026-11-25T14:57:00.000Z",
            limit_ms: None,
        },
    )
    .unwrap();
    assert_eq!(replayed, behind_over);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM office_heartbeat"), 6);

    assert!(matches!(
        offline_clock::record_heartbeat(
            &db,
            &req(OWNER, "hb-blank-pc"),
            &HeartbeatInput {
                office_pc_id: "   ",
                office_id: PRAKARI_OFFICE,
                office_clock_utc: "2026-11-25T15:00:00Z",
                limit_ms: None,
            },
        ),
        Err(CommandError::OfflineClock(
            OfflineClockError::BlankOfficePcId
        ))
    ));
    assert!(matches!(
        offline_clock::record_heartbeat(
            &db,
            &req(OWNER, "hb-non-utc"),
            &HeartbeatInput {
                office_pc_id: "desk-pc-1",
                office_id: PRAKARI_OFFICE,
                office_clock_utc: "2026-11-25T10:00:00-05:00",
                limit_ms: None,
            },
        ),
        Err(CommandError::OfflineClock(
            OfflineClockError::InvalidOfficeClock
        ))
    ));
    assert!(matches!(
        offline_clock::record_heartbeat(
            &db,
            &req(OWNER, "hb-bad-clock"),
            &HeartbeatInput {
                office_pc_id: "desk-pc-1",
                office_id: PRAKARI_OFFICE,
                office_clock_utc: "2026-11-25 15:00:00",
                limit_ms: None,
            },
        ),
        Err(CommandError::OfflineClock(
            OfflineClockError::InvalidOfficeClock
        ))
    ));
    assert!(matches!(
        offline_clock::record_heartbeat(
            &db,
            &req(OWNER, "hb-bad-limit"),
            &HeartbeatInput {
                office_pc_id: "desk-pc-1",
                office_id: PRAKARI_OFFICE,
                office_clock_utc: "2026-11-25T15:00:00Z",
                limit_ms: Some(0),
            },
        ),
        Err(CommandError::OfflineClock(OfflineClockError::InvalidLimit))
    ));
    assert!(matches!(
        offline_clock::record_heartbeat(
            &db,
            &req(OWNER, "hb-unknown-office"),
            &HeartbeatInput {
                office_pc_id: "desk-pc-1",
                office_id: UNKNOWN_OFFICE,
                office_clock_utc: "2026-11-25T15:00:00Z",
                limit_ms: None,
            },
        ),
        Err(CommandError::OfflineClock(OfflineClockError::UnknownOffice))
    ));
}

#[test]
fn office_clock_status_and_list_heartbeats_scope_by_office_and_pc_newest_first() {
    let mut db = setup_db("2026-11-25T15:00:00Z");
    insert_prakari_chicago_office(&db);
    let reader = Reader { user_id: OWNER };

    let initial = offline_clock::office_clock_status(&db, &reader, PRAKARI_OFFICE, "pc-1").unwrap();
    assert_eq!(initial.skew_ms, None);
    assert_eq!(initial.limit_ms, OFFLINE_SKEW_LIMIT_MS);
    assert!(!initial.offline_writes_blocked);
    assert_eq!(initial.tray_warning, None);
    assert_eq!(initial.last_heartbeat_at, None);

    let first_pc1 = offline_clock::record_heartbeat(
        &db,
        &req(OWNER, "hb-1"),
        &HeartbeatInput {
            office_pc_id: "pc-1",
            office_id: PRAKARI_OFFICE,
            office_clock_utc: "2026-11-25T15:04:00Z",
            limit_ms: None,
        },
    )
    .unwrap();
    db.set_clock(fixed_clock("2026-11-25T15:05:00Z"));
    let second_pc1 = offline_clock::record_heartbeat(
        &db,
        &req(OWNER, "hb-2"),
        &HeartbeatInput {
            office_pc_id: "pc-1",
            office_id: PRAKARI_OFFICE,
            office_clock_utc: "2026-11-25T15:05:02Z",
            limit_ms: None,
        },
    )
    .unwrap();
    let pc2 = offline_clock::record_heartbeat(
        &db,
        &req(OWNER, "hb-3"),
        &HeartbeatInput {
            office_pc_id: "pc-2",
            office_id: PRAKARI_OFFICE,
            office_clock_utc: "2026-11-25T15:01:00Z",
            limit_ms: None,
        },
    )
    .unwrap();
    let chicago_pc1 = offline_clock::record_heartbeat(
        &db,
        &req(OWNER, "hb-4"),
        &HeartbeatInput {
            office_pc_id: "pc-1",
            office_id: PRAKARI_CHICAGO_OFFICE,
            office_clock_utc: "2026-11-25T15:09:00Z",
            limit_ms: None,
        },
    )
    .unwrap();

    let status_pc1 =
        offline_clock::office_clock_status(&db, &reader, PRAKARI_OFFICE, "pc-1").unwrap();
    assert_eq!(status_pc1.skew_ms, Some(2_000));
    assert!(!status_pc1.offline_writes_blocked);
    assert_eq!(status_pc1.tray_warning, None);
    assert_eq!(status_pc1.last_heartbeat_at, Some(second_pc1.recorded_at));
    assert_eq!(
        status_pc1.office_clock_utc,
        Some(second_pc1.office_clock_utc)
    );
    assert_eq!(
        status_pc1.server_clock_utc,
        Some(second_pc1.server_clock_utc)
    );

    let status_pc2 =
        offline_clock::office_clock_status(&db, &reader, PRAKARI_OFFICE, "pc-2").unwrap();
    assert_eq!(status_pc2.skew_ms, Some(-240_000));
    assert!(status_pc2.offline_writes_blocked);
    assert_eq!(
        status_pc2.tray_warning.as_deref(),
        Some(
            "Offline writes are blocked on pc-2: this computer's clock is 4 minutes behind the hosted server, exceeding the 2-minute limit. Sync this computer's clock before working offline."
        )
    );

    let status_chicago =
        offline_clock::office_clock_status(&db, &reader, PRAKARI_CHICAGO_OFFICE, "pc-1").unwrap();
    assert_eq!(status_chicago.skew_ms, Some(240_000));
    assert!(status_chicago.offline_writes_blocked);

    let pc1_history =
        offline_clock::list_office_heartbeats(&db, &reader, PRAKARI_OFFICE, Some("pc-1")).unwrap();
    assert_eq!(
        pc1_history
            .iter()
            .map(|h| h.id.as_str())
            .collect::<Vec<_>>(),
        vec![second_pc1.id.as_str(), first_pc1.id.as_str()]
    );

    let denver_all =
        offline_clock::list_office_heartbeats(&db, &reader, PRAKARI_OFFICE, None).unwrap();
    assert_eq!(denver_all.len(), 3);
    assert!(denver_all.iter().all(|h| h.office_id == PRAKARI_OFFICE));
    assert!(denver_all.iter().any(|h| h.id == pc2.id));
    assert!(!denver_all.iter().any(|h| h.id == chicago_pc1.id));

    db.set_id_source(IdSource::descending());
    let tie_first = offline_clock::record_heartbeat(
        &db,
        &req(OWNER, "hb-tie-1"),
        &HeartbeatInput {
            office_pc_id: "pc-tie",
            office_id: PRAKARI_OFFICE,
            office_clock_utc: "2026-11-25T15:09:00Z",
            limit_ms: None,
        },
    )
    .unwrap();
    let tie_second = offline_clock::record_heartbeat(
        &db,
        &req(OWNER, "hb-tie-2"),
        &HeartbeatInput {
            office_pc_id: "pc-tie",
            office_id: PRAKARI_OFFICE,
            office_clock_utc: "2026-11-25T15:05:00Z",
            limit_ms: None,
        },
    )
    .unwrap();
    assert!(tie_first.id > tie_second.id);
    let tie_status =
        offline_clock::office_clock_status(&db, &reader, PRAKARI_OFFICE, "pc-tie").unwrap();
    assert_eq!(tie_status.skew_ms, Some(0));
    assert!(!tie_status.offline_writes_blocked);
    let tie_history =
        offline_clock::list_office_heartbeats(&db, &reader, PRAKARI_OFFICE, Some("pc-tie"))
            .unwrap();
    assert_eq!(
        tie_history
            .iter()
            .map(|h| h.id.as_str())
            .collect::<Vec<_>>(),
        vec![tie_second.id.as_str(), tie_first.id.as_str()]
    );
}

#[test]
fn offline_mode_refuses_writes_above_two_minute_limit_ahead_and_behind_and_records_skew_within_limit()
 {
    let db = setup_db("2026-11-25T15:00:00Z");

    let online_person = create_sample_person(&db, FRONT_DESK, "online-1", "Online").unwrap();
    let online_skew: Option<i64> = db
        .conn()
        .query_row(
            "SELECT offline_clock_skew_ms FROM command WHERE result = ?1",
            [&online_person],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(online_skew, None);

    db.set_offline_mode(Some(OfflineMode {
        office_pc_id: "desk-pc-1".to_string(),
        skew_ms: 120_000,
        limit_ms: OFFLINE_SKEW_LIMIT_MS,
    }));
    let boundary_ahead =
        create_sample_person(&db, FRONT_DESK, "offline-ok-ahead", "AheadOk").unwrap();
    let ahead_skew: Option<i64> = db
        .conn()
        .query_row(
            "SELECT offline_clock_skew_ms FROM command WHERE result = ?1",
            [&boundary_ahead],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(ahead_skew, Some(120_000));

    db.set_offline_mode(Some(OfflineMode {
        office_pc_id: "desk-pc-1".to_string(),
        skew_ms: -120_000,
        limit_ms: OFFLINE_SKEW_LIMIT_MS,
    }));
    let boundary_behind =
        create_sample_person(&db, FRONT_DESK, "offline-ok-behind", "BehindOk").unwrap();
    let behind_skew: Option<i64> = db
        .conn()
        .query_row(
            "SELECT offline_clock_skew_ms FROM command WHERE result = ?1",
            [&boundary_behind],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(behind_skew, Some(-120_000));

    let commands_before = count(&db, "SELECT COUNT(*) FROM command");
    let persons_before = count(&db, "SELECT COUNT(*) FROM person");
    let audits_before = count(&db, "SELECT COUNT(*) FROM audit_event");

    db.set_offline_mode(Some(OfflineMode {
        office_pc_id: "desk-pc-1".to_string(),
        skew_ms: 120_001,
        limit_ms: OFFLINE_SKEW_LIMIT_MS,
    }));
    let refused_ahead = create_sample_person(&db, FRONT_DESK, "offline-bad-ahead", "RefusedAhead");
    assert!(matches!(
        refused_ahead,
        Err(CommandError::OfflineClockSkewExceeded {
            ref office_pc_id,
            skew_ms: 120_001,
            limit_ms: OFFLINE_SKEW_LIMIT_MS,
        }) if office_pc_id == "desk-pc-1"
    ));
    assert_eq!(count(&db, "SELECT COUNT(*) FROM command"), commands_before);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM person"), persons_before);
    assert_eq!(
        count(&db, "SELECT COUNT(*) FROM audit_event"),
        audits_before + 1
    );
    let last_outcome: String = db
        .conn()
        .query_row(
            "SELECT outcome FROM audit_event ORDER BY position DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(last_outcome, "failed");

    db.set_offline_mode(Some(OfflineMode {
        office_pc_id: "desk-pc-1".to_string(),
        skew_ms: -120_001,
        limit_ms: OFFLINE_SKEW_LIMIT_MS,
    }));
    let refused_behind =
        create_sample_person(&db, FRONT_DESK, "offline-bad-behind", "RefusedBehind");
    assert!(matches!(
        refused_behind,
        Err(CommandError::OfflineClockSkewExceeded {
            ref office_pc_id,
            skew_ms: -120_001,
            limit_ms: OFFLINE_SKEW_LIMIT_MS,
        }) if office_pc_id == "desk-pc-1"
    ));
    assert_eq!(count(&db, "SELECT COUNT(*) FROM command"), commands_before);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM person"), persons_before);
    assert_eq!(
        count(&db, "SELECT COUNT(*) FROM audit_event"),
        audits_before + 2
    );

    let replayed = create_sample_person(&db, FRONT_DESK, "offline-ok-ahead", "AheadOk").unwrap();
    assert_eq!(replayed, boundary_ahead);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM command"), commands_before);
}

#[test]
fn replay_offline_command_instants_corrects_ahead_and_behind_timestamps_and_flags_at_threshold() {
    let mut db = setup_db("2026-11-25T15:00:00Z");
    let reader = Reader { user_id: OWNER };

    let online_id = create_sample_person(&db, FRONT_DESK, "replay-online", "Online").unwrap();

    let cases = [
        (
            "2026-11-25T15:01:30Z",
            30_000_i64,
            "replay-ahead-30s",
            "2026-11-25T15:01:00.000Z",
            true,
        ),
        (
            "2026-11-25T15:02:15Z",
            -45_000_i64,
            "replay-behind-45s",
            "2026-11-25T15:03:00.000Z",
            true,
        ),
        (
            "2026-11-25T15:03:04.999Z",
            4_999_i64,
            "replay-just-under",
            "2026-11-25T15:03:00.000Z",
            false,
        ),
        (
            "2026-11-25T15:04:00Z",
            -5_000_i64,
            "replay-at-threshold",
            "2026-11-25T15:04:05.000Z",
            true,
        ),
        (
            "2026-11-25T15:05:00Z",
            0_i64,
            "replay-zero",
            "2026-11-25T15:05:00.000Z",
            false,
        ),
    ];

    for (clock_time, skew_ms, key, _, _) in cases {
        db.set_clock(fixed_clock(clock_time));
        db.set_offline_mode(Some(OfflineMode {
            office_pc_id: "desk-pc-1".to_string(),
            skew_ms,
            limit_ms: OFFLINE_SKEW_LIMIT_MS,
        }));
        create_sample_person(&db, FRONT_DESK, key, key).unwrap();
    }
    db.set_offline_mode(None);

    let replayed = offline_clock::replay_offline_command_instants(&db, &reader, None).unwrap();
    assert_eq!(OFFLINE_SKEW_FLAG_THRESHOLD_MS, 5_000);
    assert_eq!(replayed.len(), cases.len());
    assert!(replayed.iter().all(|row| row.command_id != online_id));

    for (row, (clock_time, skew_ms, _, expected_corrected, expected_flagged)) in
        replayed.iter().zip(cases.iter())
    {
        assert_eq!(row.operation, "create_person");
        assert_eq!(row.skew_ms, *skew_ms);
        let expected_raw = DateTime::parse_from_rfc3339(clock_time)
            .unwrap()
            .naive_utc();
        assert_eq!(row.raw_received_at, expected_raw);
        assert_eq!(
            row.corrected_received_at,
            expected_raw - Duration::milliseconds(*skew_ms)
        );
        assert_eq!(instant_text(row.corrected_received_at), *expected_corrected);
        assert_eq!(row.flagged, *expected_flagged);
    }

    let tighter =
        offline_clock::replay_offline_command_instants(&db, &reader, Some(1_000)).unwrap();
    assert_eq!(
        tighter.iter().map(|r| r.flagged).collect::<Vec<_>>(),
        vec![true, true, true, true, false]
    );

    assert!(matches!(
        offline_clock::replay_offline_command_instants(&db, &reader, Some(-1)),
        Err(CommandError::OfflineClock(
            OfflineClockError::InvalidThreshold
        ))
    ));
}

#[test]
fn offline_clock_operations_require_practice_wide_security_admin_with_denied_audit_and_no_existence_leak()
 {
    let db = setup_db("2026-11-25T15:00:00Z");

    for denied_user in [FRONT_DESK, SCOPED_OWNER] {
        let reader = Reader {
            user_id: denied_user,
        };
        for office_id in [PRAKARI_OFFICE, UNKNOWN_OFFICE] {
            let before = count(&db, "SELECT COUNT(*) FROM audit_event");
            let hb = offline_clock::record_heartbeat(
                &db,
                &req(denied_user, &format!("deny-hb-{denied_user}-{office_id}")),
                &HeartbeatInput {
                    office_pc_id: "pc-1",
                    office_id,
                    office_clock_utc: "2026-11-25T15:00:00Z",
                    limit_ms: None,
                },
            );
            assert!(matches!(
                hb,
                Err(CommandError::Forbidden {
                    permission: Permission::SecurityAdmin
                })
            ));
            assert_eq!(count(&db, "SELECT COUNT(*) FROM audit_event"), before + 1);
            let audit: (String, String, String) = db
                .conn()
                .query_row(
                    "SELECT action, outcome, permission FROM audit_event ORDER BY position DESC LIMIT 1",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .unwrap();
            assert_eq!(
                audit,
                (
                    "record_heartbeat".to_string(),
                    "denied".to_string(),
                    "security.admin".to_string()
                )
            );

            let before_status = count(&db, "SELECT COUNT(*) FROM audit_event");
            let status = offline_clock::office_clock_status(&db, &reader, office_id, "pc-1");
            assert!(matches!(
                status,
                Err(CommandError::Forbidden {
                    permission: Permission::SecurityAdmin
                })
            ));
            assert_eq!(
                count(&db, "SELECT COUNT(*) FROM audit_event"),
                before_status + 1
            );

            let before_list = count(&db, "SELECT COUNT(*) FROM audit_event");
            let listed = offline_clock::list_office_heartbeats(&db, &reader, office_id, None);
            assert!(matches!(
                listed,
                Err(CommandError::Forbidden {
                    permission: Permission::SecurityAdmin
                })
            ));
            assert_eq!(
                count(&db, "SELECT COUNT(*) FROM audit_event"),
                before_list + 1
            );
        }

        let before_replay = count(&db, "SELECT COUNT(*) FROM audit_event");
        let replay = offline_clock::replay_offline_command_instants(&db, &reader, None);
        assert!(matches!(
            replay,
            Err(CommandError::Forbidden {
                permission: Permission::SecurityAdmin
            })
        ));
        assert_eq!(
            count(&db, "SELECT COUNT(*) FROM audit_event"),
            before_replay + 1
        );
    }

    assert_eq!(count(&db, "SELECT COUNT(*) FROM office_heartbeat"), 0);
    assert_eq!(
        db.conn()
            .query_row(
                "SELECT COUNT(*) FROM command WHERE operation = 'record_heartbeat'",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap(),
        0
    );
}
