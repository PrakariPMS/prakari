use crate::common::*;
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::permissions::Permission;
use prakari::practice_preferences::{
    self, COMMAND_MENU_OVERLAY_KEY, MAX_OVERLAY_BYTES, PracticePreferenceError,
};

fn req<'a>(user_id: &'a str, key: &'a str, hash: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id,
        idempotency_key: key,
        request_hash: hash,
    }
}

fn index_columns(db: &prakari::db::Db, index_name: &str) -> Vec<String> {
    db.conn()
        .prepare("SELECT name FROM pragma_index_info(?1) ORDER BY seqno")
        .unwrap()
        .query_map([index_name], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn index_table(db: &prakari::db::Db, index_name: &str) -> String {
    db.conn()
        .query_row(
            "SELECT tbl_name FROM sqlite_master WHERE type = 'index' AND name = ?1",
            [index_name],
            |row| row.get(0),
        )
        .unwrap()
}

fn query_text(db: &prakari::db::Db, sql: &str) -> String {
    db.conn().query_row(sql, [], |row| row.get(0)).unwrap()
}

#[test]
fn practice_preference_schema_checks_and_fk_indexes_are_enforced() {
    let books = books();
    let db = &books.db;

    assert_eq!(
        index_table(db, "practice_preference_updated_by"),
        "practice_preference"
    );
    assert_eq!(
        index_columns(db, "practice_preference_updated_by"),
        vec!["updated_by_user_id".to_string()]
    );
    assert_eq!(
        index_table(db, "practice_preference_command"),
        "practice_preference"
    );
    assert_eq!(
        index_columns(db, "practice_preference_command"),
        vec!["command_id".to_string()]
    );

    let stored = practice_preferences::set_command_menu_overlay(
        db,
        &req(PRAKARI_ACTOR, "seed-cmd", "seed-hash"),
        Some(r#"{"goto.today":{"label":"Jump"}}"#),
    )
    .unwrap();
    assert!(stored.is_some());
    let command_id = query_text(
        db,
        "SELECT command_id FROM practice_preference WHERE key = 'command_menu_overlay'",
    );

    let blank_key = db.conn().execute(
        "INSERT INTO practice_preference (key, value_json, updated_at, updated_by_user_id, command_id) \
         VALUES ('   ', '{}', '2026-11-04T10:00:00.000Z', ?1, ?2)",
        rusqlite::params![PRAKARI_ACTOR, command_id],
    );
    assert!(blank_key.is_err());

    let bad_json = db.conn().execute(
        "INSERT INTO practice_preference (key, value_json, updated_at, updated_by_user_id, command_id) \
         VALUES ('other_key', '{not-json', '2026-11-04T10:00:00.000Z', ?1, ?2)",
        rusqlite::params![PRAKARI_ACTOR, command_id],
    );
    assert!(bad_json.is_err());

    let blank_time = db.conn().execute(
        "INSERT INTO practice_preference (key, value_json, updated_at, updated_by_user_id, command_id) \
         VALUES ('time_key', '{}', '', ?1, ?2)",
        rusqlite::params![PRAKARI_ACTOR, command_id],
    );
    assert!(blank_time.is_err());
}

#[test]
fn set_command_menu_overlay_requires_practice_wide_setup_catalog_and_audits_denials() {
    let books = books();
    let db = &books.db;
    insert_prakari_chicago_office(db);

    insert_user_with_template(db, "fd-pref", "Front Desk", "fd");
    let non_admin = practice_preferences::set_command_menu_overlay(
        db,
        &req("fd-pref", "k-fd", "h-fd"),
        Some(r#"{"goto.today":{"label":"Jump"}}"#),
    );
    assert!(matches!(
        non_admin,
        Err(CommandError::Forbidden {
            permission: Permission::SetupCatalog
        })
    ));
    assert_eq!(
        count(
            db,
            "SELECT COUNT(*) FROM audit_event \
             WHERE user_id = 'fd-pref' AND action = 'set_command_menu_overlay' \
               AND outcome = 'denied' AND permission = 'setup.catalog'"
        ),
        1
    );
    assert_eq!(
        count(db, "SELECT COUNT(*) FROM command WHERE user_id = 'fd-pref'"),
        0
    );
    assert_eq!(count(db, "SELECT COUNT(*) FROM practice_preference"), 0);

    insert_user(db, "om-scoped", "Scoped Manager");
    assign_template(db, "om-scoped", "om", Some(PRAKARI_OFFICE));
    let scoped = practice_preferences::set_command_menu_overlay(
        db,
        &req("om-scoped", "k-scoped", "h-scoped"),
        Some(r#"{"goto.today":{"label":"Jump"}}"#),
    );
    assert!(matches!(
        scoped,
        Err(CommandError::Forbidden {
            permission: Permission::SetupCatalog
        })
    ));
    assert_eq!(
        count(
            db,
            "SELECT COUNT(*) FROM audit_event \
             WHERE user_id = 'om-scoped' AND action = 'set_command_menu_overlay' \
               AND outcome = 'denied' AND permission = 'setup.catalog'"
        ),
        1
    );
    assert_eq!(count(db, "SELECT COUNT(*) FROM practice_preference"), 0);

    assign_template(db, "om-scoped", "om", None);
    let saved = practice_preferences::set_command_menu_overlay(
        db,
        &req("om-scoped", "k-wide", "h-wide"),
        Some(r#"{ "goto.today": { "label": "Jump Today" } }"#),
    )
    .unwrap();
    assert_eq!(
        saved.as_deref(),
        Some(r#"{"goto.today":{"label":"Jump Today"}}"#)
    );
    assert_eq!(
        count(
            db,
            "SELECT COUNT(*) FROM audit_event \
             WHERE user_id = 'om-scoped' AND action = 'set_command_menu_overlay' \
               AND target_table = 'practice_preference' AND target_id = 'command_menu_overlay' \
               AND outcome = 'success'"
        ),
        1
    );
    assert_eq!(
        query_text(
            db,
            &format!(
                "SELECT updated_by_user_id FROM practice_preference WHERE key = '{COMMAND_MENU_OVERLAY_KEY}'"
            )
        ),
        "om-scoped"
    );
}

#[test]
fn set_command_menu_overlay_replays_idempotently_updates_clears_and_refuses_invalid_values() {
    let books = books();
    let db = &books.db;
    insert_user_with_template(db, "it-reader", "IT User", "it");
    insert_user_with_template(db, "fd-reader", "Front Desk", "fd");

    assert_eq!(
        practice_preferences::command_menu_overlay(
            db,
            &Reader {
                user_id: "it-reader"
            }
        )
        .unwrap(),
        None
    );

    let first = practice_preferences::set_command_menu_overlay(
        db,
        &req(PRAKARI_ACTOR, "k-1", "h-1"),
        Some(r#"{"goto.today":{"label":"Now"}}"#),
    )
    .unwrap();
    assert_eq!(first.as_deref(), Some(r#"{"goto.today":{"label":"Now"}}"#));
    let cmd_count = count(db, "SELECT COUNT(*) FROM command");

    let replay = practice_preferences::set_command_menu_overlay(
        db,
        &req(PRAKARI_ACTOR, "k-1", "h-1"),
        Some(r#"{"goto.today":{"label":"Now"}}"#),
    )
    .unwrap();
    assert_eq!(replay, first);
    assert_eq!(count(db, "SELECT COUNT(*) FROM command"), cmd_count);

    let conflict = practice_preferences::set_command_menu_overlay(
        db,
        &req(PRAKARI_ACTOR, "k-1", "h-different"),
        Some(r#"{"goto.today":{"label":"Other"}}"#),
    );
    assert!(matches!(
        conflict,
        Err(CommandError::IdempotencyKeyReused { .. })
    ));

    assert_eq!(
        practice_preferences::command_menu_overlay(
            db,
            &Reader {
                user_id: "fd-reader"
            }
        )
        .unwrap(),
        first
    );
    assert_eq!(
        practice_preferences::command_menu_overlay(
            db,
            &Reader {
                user_id: "it-reader"
            }
        )
        .unwrap(),
        first
    );

    for (index, bad) in ["[]", "\"hello\"", "42", "true", "null"].iter().enumerate() {
        let key = format!("k-bad-{index}");
        let res = practice_preferences::set_command_menu_overlay(
            db,
            &req(PRAKARI_ACTOR, &key, &key),
            Some(bad),
        );
        assert!(
            matches!(
                res,
                Err(CommandError::PracticePreference(
                    PracticePreferenceError::OverlayNotObject
                ))
            ),
            "expected OverlayNotObject for {bad}"
        );
    }

    let bad_syntax = practice_preferences::set_command_menu_overlay(
        db,
        &req(PRAKARI_ACTOR, "k-syntax", "h-syntax"),
        Some("{broken"),
    );
    assert!(matches!(
        bad_syntax,
        Err(CommandError::PracticePreference(
            PracticePreferenceError::InvalidOverlayJson
        ))
    ));

    let huge = format!(r#"{{"pad":"{}"}}"#, "a".repeat(MAX_OVERLAY_BYTES));
    let oversized = practice_preferences::set_command_menu_overlay(
        db,
        &req(PRAKARI_ACTOR, "k-huge", "h-huge"),
        Some(&huge),
    );
    assert!(matches!(
        oversized,
        Err(CommandError::PracticePreference(
            PracticePreferenceError::OverlayTooLarge { .. }
        ))
    ));

    assert_eq!(
        practice_preferences::command_menu_overlay(db, &READER).unwrap(),
        first
    );

    let updated = practice_preferences::set_command_menu_overlay(
        db,
        &req(PRAKARI_ACTOR, "k-2", "h-2"),
        Some(r#"{"goto.today":{"label":"Today Updated"}}"#),
    )
    .unwrap();
    assert_eq!(
        updated.as_deref(),
        Some(r#"{"goto.today":{"label":"Today Updated"}}"#)
    );

    let cleared = practice_preferences::set_command_menu_overlay(
        db,
        &req(PRAKARI_ACTOR, "k-clear", "h-clear"),
        None,
    )
    .unwrap();
    assert_eq!(cleared, None);
    assert_eq!(
        practice_preferences::command_menu_overlay(db, &READER).unwrap(),
        None
    );

    let replay_clear = practice_preferences::set_command_menu_overlay(
        db,
        &req(PRAKARI_ACTOR, "k-clear", "h-clear"),
        None,
    )
    .unwrap();
    assert_eq!(replay_clear, None);

    assert!(matches!(
        practice_preferences::command_menu_overlay(
            db,
            &Reader {
                user_id: prakari::db::SYSTEM_USER_ID,
            }
        ),
        Err(CommandError::SystemUser)
    ));
    assert!(matches!(
        practice_preferences::command_menu_overlay(
            db,
            &Reader {
                user_id: "unknown-user"
            }
        ),
        Err(CommandError::UnknownUser)
    ));
}
