use crate::common::*;
use chrono::{Duration, FixedOffset, TimeZone};
use prakari::access;
use prakari::commands::{CommandError, CommandRequest};
use prakari::credentials::{
    self, CredentialError, LOCKOUT_MINUTES, MAX_FAILED_ATTEMPTS, MIN_PASSWORD_LENGTH,
};
use prakari::db::{Clock, Db, SYSTEM_USER_ID};
use prakari::organization::{self, NewUser};

const OWNER: &str = "01JA0000000000000000000201";
const OTHER_STAFF: &str = "01JA0000000000000000000202";
const PASSWORD: &str = "correct horse battery";
const WRONG_PASSWORD: &str = "tr0ub4dor-and-3";
const NEW_PASSWORD: &str = "a different long phrase";
const LOGIN: &str = "dana";

fn credentials_db() -> Db {
    let db = prakari_db();
    prakari_fixture(&db);
    insert_user_with_template(&db, OWNER, "Owner", "own");
    db
}

fn as_user<'a>(user_id: &'a str, key: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id,
        idempotency_key: key,
        request_hash: "hash",
    }
}

fn new_front_desk(login: &'static str, password: Option<&'static str>) -> NewUser<'static> {
    NewUser {
        name: "Dana",
        login: Some(login),
        template_key: Some("fd"),
        office_id: None,
        password,
    }
}

fn create_dana(db: &Db) -> String {
    organization::create_user(
        db,
        &as_user(OWNER, "create-dana"),
        &new_front_desk(LOGIN, Some(PASSWORD)),
    )
    .unwrap()
}

fn clock_after(minutes: i64) -> Clock {
    let start = FixedOffset::west_opt(6 * 3600)
        .unwrap()
        .with_ymd_and_hms(2026, 11, 3, 20, 0, 0)
        .unwrap();
    Clock::Fixed(start + Duration::minutes(minutes))
}

fn fail_sign_in_times(db: &Db, times: i64) {
    for _ in 0..times {
        let outcome = credentials::verify_sign_in(db, LOGIN, WRONG_PASSWORD);
        assert!(matches!(outcome, Err(CredentialError::Refused)));
    }
}

fn sign_in_audits(db: &Db, user_id: &str, outcome: &str) -> i64 {
    db.conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event \
             WHERE user_id = ?1 AND action = 'sign_in' AND outcome = ?2",
            [user_id, outcome],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn the_right_password_signs_in_and_audits_a_success() {
    let db = credentials_db();
    let user_id = create_dana(&db);
    let user = credentials::verify_sign_in(&db, LOGIN, PASSWORD).unwrap();
    assert_eq!(user.id, user_id);
    assert_eq!(user.name, "Dana");
    assert_eq!(sign_in_audits(&db, &user_id, "success"), 1);
    assert_eq!(sign_in_audits(&db, &user_id, "failed"), 0);
}

#[test]
fn a_wrong_password_is_refused_and_audited_as_a_failure() {
    let db = credentials_db();
    let user_id = create_dana(&db);
    let outcome = credentials::verify_sign_in(&db, LOGIN, WRONG_PASSWORD);
    assert!(matches!(outcome, Err(CredentialError::Refused)));
    assert_eq!(sign_in_audits(&db, &user_id, "failed"), 1);
    assert_eq!(sign_in_audits(&db, &user_id, "success"), 0);
}

#[test]
fn a_user_with_no_credential_is_audited_as_a_failure() {
    let db = credentials_db();
    let user_id = organization::create_user(
        &db,
        &as_user(OWNER, "create-dana"),
        &new_front_desk(LOGIN, None),
    )
    .unwrap();
    let outcome = credentials::verify_sign_in(&db, LOGIN, PASSWORD);
    assert!(matches!(outcome, Err(CredentialError::Refused)));
    assert_eq!(sign_in_audits(&db, &user_id, "failed"), 1);
    assert_eq!(sign_in_audits(&db, &user_id, "denied"), 0);
}

#[test]
fn a_deactivated_user_with_no_credential_is_audited_as_denied() {
    let db = credentials_db();
    let user_id = organization::create_user(
        &db,
        &as_user(OWNER, "create-dana"),
        &new_front_desk(LOGIN, None),
    )
    .unwrap();
    access::deactivate_user(&db, &as_user(OWNER, "deactivate"), &user_id).unwrap();
    let outcome = credentials::verify_sign_in(&db, LOGIN, PASSWORD);
    assert!(matches!(outcome, Err(CredentialError::Refused)));
    assert_eq!(sign_in_audits(&db, &user_id, "denied"), 1);
    assert_eq!(sign_in_audits(&db, &user_id, "failed"), 0);
    assert_eq!(sign_in_audits(&db, &user_id, "success"), 0);
}

#[test]
fn an_unknown_login_is_refused_the_same_way_and_writes_no_audit_row() {
    let db = credentials_db();
    create_dana(&db);
    let audits_before = count(&db, "SELECT COUNT(*) FROM audit_event");
    let outcome = credentials::verify_sign_in(&db, "nobody", PASSWORD);
    assert!(matches!(outcome, Err(CredentialError::Refused)));
    assert_eq!(
        count(&db, "SELECT COUNT(*) FROM audit_event"),
        audits_before
    );
}

#[test]
fn the_login_matches_without_regard_to_case_or_surrounding_spaces() {
    let db = credentials_db();
    let user_id = create_dana(&db);
    let user = credentials::verify_sign_in(&db, "  DANA ", PASSWORD).unwrap();
    assert_eq!(user.id, user_id);
}

#[test]
fn the_password_is_stored_only_as_a_salted_argon2id_hash() {
    let db = credentials_db();
    let first = create_dana(&db);
    let second = organization::create_user(
        &db,
        &as_user(OWNER, "create-second"),
        &new_front_desk("erin", Some(PASSWORD)),
    )
    .unwrap();
    let hash_of = |user_id: &str| -> String {
        db.conn()
            .query_row(
                "SELECT password_hash FROM user_credential WHERE user_id = ?1",
                [user_id],
                |row| row.get(0),
            )
            .unwrap()
    };
    let first_hash = hash_of(&first);
    assert!(first_hash.starts_with("$argon2id$"));
    assert!(!first_hash.contains(PASSWORD));
    assert_ne!(first_hash, hash_of(&second));
}

#[test]
fn no_table_holds_the_password_in_any_text_column() {
    let db = credentials_db();
    let user_id = create_dana(&db);
    credentials::set_password(&db, &as_user(OWNER, "reset"), &user_id, NEW_PASSWORD).unwrap();
    credentials::verify_sign_in(&db, LOGIN, WRONG_PASSWORD).unwrap_err();
    let tables: Vec<String> = db
        .conn()
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    for table in tables {
        let columns: Vec<String> = db
            .conn()
            .prepare(&format!("SELECT name FROM pragma_table_info('{table}')"))
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        for column in columns {
            for secret in [PASSWORD, NEW_PASSWORD, WRONG_PASSWORD] {
                let leaks = count(
                    &db,
                    &format!(
                        "SELECT COUNT(*) FROM \"{table}\" WHERE instr(CAST(\"{column}\" AS TEXT), '{secret}') > 0"
                    ),
                );
                assert_eq!(leaks, 0, "{table}.{column} holds {secret}");
            }
        }
    }
}

#[test]
fn a_user_with_a_login_but_no_credential_cannot_sign_in() {
    let db = credentials_db();
    let user_id = organization::create_user(
        &db,
        &as_user(OWNER, "create-dana"),
        &new_front_desk(LOGIN, None),
    )
    .unwrap();
    let outcome = credentials::verify_sign_in(&db, LOGIN, PASSWORD);
    assert!(matches!(outcome, Err(CredentialError::Refused)));
    assert_eq!(sign_in_audits(&db, &user_id, "failed"), 1);
}

#[test]
fn the_system_user_cannot_hold_a_credential() {
    let db = credentials_db();
    let outcome = db.conn().execute(
        "INSERT INTO user_credential (user_id, password_hash, changed_at) \
         VALUES (?1, '$argon2id$x', '2026-11-04 02:00:00')",
        [SYSTEM_USER_ID],
    );
    assert!(outcome.is_err());
}

#[test]
fn the_credential_table_refuses_a_value_that_is_not_an_argon2id_hash() {
    let db = credentials_db();
    let user_id = create_dana(&db);
    let outcome = db.conn().execute(
        "UPDATE user_credential SET password_hash = ?1 WHERE user_id = ?2",
        [PASSWORD, user_id.as_str()],
    );
    assert!(outcome.is_err());
}

#[test]
fn the_account_locks_after_the_maximum_number_of_failures_even_for_the_right_password() {
    let db = credentials_db();
    let user_id = create_dana(&db);
    fail_sign_in_times(&db, MAX_FAILED_ATTEMPTS);
    let outcome = credentials::verify_sign_in(&db, LOGIN, PASSWORD);
    assert!(matches!(outcome, Err(CredentialError::Locked)));
    assert_eq!(
        sign_in_audits(&db, &user_id, "failed"),
        MAX_FAILED_ATTEMPTS + 1
    );
    assert_eq!(sign_in_audits(&db, &user_id, "success"), 0);
}

#[test]
fn one_failure_fewer_than_the_maximum_does_not_lock() {
    let db = credentials_db();
    create_dana(&db);
    fail_sign_in_times(&db, MAX_FAILED_ATTEMPTS - 1);
    assert!(credentials::verify_sign_in(&db, LOGIN, PASSWORD).is_ok());
}

#[test]
fn a_success_clears_the_failure_count() {
    let db = credentials_db();
    create_dana(&db);
    fail_sign_in_times(&db, MAX_FAILED_ATTEMPTS - 1);
    credentials::verify_sign_in(&db, LOGIN, PASSWORD).unwrap();
    fail_sign_in_times(&db, MAX_FAILED_ATTEMPTS - 1);
    assert!(credentials::verify_sign_in(&db, LOGIN, PASSWORD).is_ok());
}

#[test]
fn the_lock_lifts_exactly_when_the_window_ends_and_attempts_during_it_do_not_extend_it() {
    let mut db = credentials_db();
    create_dana(&db);
    fail_sign_in_times(&db, MAX_FAILED_ATTEMPTS);
    db.set_clock(clock_after(LOCKOUT_MINUTES - 1));
    assert!(matches!(
        credentials::verify_sign_in(&db, LOGIN, PASSWORD),
        Err(CredentialError::Locked)
    ));
    db.set_clock(clock_after(LOCKOUT_MINUTES));
    assert!(credentials::verify_sign_in(&db, LOGIN, PASSWORD).is_ok());
}

#[test]
fn after_the_window_the_failure_count_starts_over() {
    let mut db = credentials_db();
    create_dana(&db);
    fail_sign_in_times(&db, MAX_FAILED_ATTEMPTS);
    db.set_clock(clock_after(LOCKOUT_MINUTES));
    fail_sign_in_times(&db, MAX_FAILED_ATTEMPTS - 1);
    assert!(credentials::verify_sign_in(&db, LOGIN, PASSWORD).is_ok());
}

#[test]
fn an_administrator_setting_a_password_clears_a_lock_and_replaces_the_old_password() {
    let db = credentials_db();
    let user_id = create_dana(&db);
    fail_sign_in_times(&db, MAX_FAILED_ATTEMPTS);
    let returned =
        credentials::set_password(&db, &as_user(OWNER, "reset"), &user_id, NEW_PASSWORD).unwrap();
    assert_eq!(returned, user_id);
    assert!(matches!(
        credentials::verify_sign_in(&db, LOGIN, PASSWORD),
        Err(CredentialError::Refused)
    ));
    assert!(credentials::verify_sign_in(&db, LOGIN, NEW_PASSWORD).is_ok());
}

#[test]
fn setting_a_password_writes_a_success_audit_row_linked_to_its_command() {
    let db = credentials_db();
    let user_id = create_dana(&db);
    credentials::set_password(&db, &as_user(OWNER, "reset"), &user_id, NEW_PASSWORD).unwrap();
    let linked = count(
        &db,
        &format!(
            "SELECT COUNT(*) FROM audit_event JOIN command ON command.id = audit_event.command_id \
             WHERE audit_event.action = 'set_password' AND audit_event.outcome = 'success' \
             AND audit_event.user_id = '{OWNER}' AND audit_event.target_id = '{user_id}' \
             AND command.operation = 'set_password'"
        ),
    );
    assert_eq!(linked, 1);
}

#[test]
fn a_user_without_users_manage_cannot_set_another_users_password() {
    let db = credentials_db();
    let user_id = create_dana(&db);
    insert_user_with_template(&db, OTHER_STAFF, "Erin", "fd");
    let outcome =
        credentials::set_password(&db, &as_user(OTHER_STAFF, "reset"), &user_id, NEW_PASSWORD);
    assert!(matches!(outcome, Err(CommandError::Forbidden { .. })));
    assert!(credentials::verify_sign_in(&db, LOGIN, PASSWORD).is_ok());
    let denied = count(
        &db,
        &format!(
            "SELECT COUNT(*) FROM audit_event WHERE user_id = '{OTHER_STAFF}' \
             AND action = 'set_password' AND outcome = 'denied' AND permission = 'users.manage'"
        ),
    );
    assert_eq!(denied, 1);
}

#[test]
fn a_password_shorter_than_the_minimum_is_refused_and_nothing_changes() {
    let db = credentials_db();
    let user_id = create_dana(&db);
    let short = "x".repeat(MIN_PASSWORD_LENGTH - 1);
    let outcome = credentials::set_password(&db, &as_user(OWNER, "reset"), &user_id, &short);
    assert!(matches!(
        outcome,
        Err(CommandError::Credential(CredentialError::PasswordTooShort))
    ));
    assert!(credentials::verify_sign_in(&db, LOGIN, PASSWORD).is_ok());
}

#[test]
fn setting_a_password_for_an_unknown_user_or_a_user_without_a_login_is_refused() {
    let db = credentials_db();
    let unknown = credentials::set_password(
        &db,
        &as_user(OWNER, "unknown"),
        "01JA0000000000000000000999",
        NEW_PASSWORD,
    );
    assert!(matches!(
        unknown,
        Err(CommandError::Credential(CredentialError::UnknownUser))
    ));
    let without_login = organization::create_user(
        &db,
        &as_user(OWNER, "no-login"),
        &NewUser {
            name: "Pat",
            template_key: Some("fd"),
            ..NewUser::default()
        },
    )
    .unwrap();
    let outcome = credentials::set_password(
        &db,
        &as_user(OWNER, "no-login-password"),
        &without_login,
        NEW_PASSWORD,
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Credential(CredentialError::UserHasNoLogin))
    ));
}

#[test]
fn a_user_changes_their_own_password_with_the_old_one() {
    let db = credentials_db();
    let user_id = create_dana(&db);
    credentials::change_password(&db, LOGIN, PASSWORD, NEW_PASSWORD).unwrap();
    assert!(matches!(
        credentials::verify_sign_in(&db, LOGIN, PASSWORD),
        Err(CredentialError::Refused)
    ));
    assert!(credentials::verify_sign_in(&db, LOGIN, NEW_PASSWORD).is_ok());
    let audited = count(
        &db,
        &format!(
            "SELECT COUNT(*) FROM audit_event WHERE user_id = '{user_id}' \
             AND action = 'change_password' AND outcome = 'success'"
        ),
    );
    assert_eq!(audited, 1);
}

#[test]
fn changing_a_password_with_the_wrong_old_one_is_refused_audited_and_counted_toward_the_lock() {
    let db = credentials_db();
    let user_id = create_dana(&db);
    for _ in 0..MAX_FAILED_ATTEMPTS {
        let outcome = credentials::change_password(&db, LOGIN, WRONG_PASSWORD, NEW_PASSWORD);
        assert!(matches!(outcome, Err(CredentialError::Refused)));
    }
    let failures = count(
        &db,
        &format!(
            "SELECT COUNT(*) FROM audit_event WHERE user_id = '{user_id}' \
             AND action = 'change_password' AND outcome = 'failed'"
        ),
    );
    assert_eq!(failures, MAX_FAILED_ATTEMPTS);
    assert!(matches!(
        credentials::verify_sign_in(&db, LOGIN, PASSWORD),
        Err(CredentialError::Locked)
    ));
}

#[test]
fn changing_to_a_password_shorter_than_the_minimum_is_refused_and_keeps_the_old_one() {
    let db = credentials_db();
    create_dana(&db);
    let short = "x".repeat(MIN_PASSWORD_LENGTH - 1);
    let outcome = credentials::change_password(&db, LOGIN, PASSWORD, &short);
    assert!(matches!(outcome, Err(CredentialError::PasswordTooShort)));
    assert!(credentials::verify_sign_in(&db, LOGIN, PASSWORD).is_ok());
}

#[test]
fn creating_a_user_assigns_the_template_role_at_the_chosen_office() {
    let db = credentials_db();
    let user_id = organization::create_user(
        &db,
        &as_user(OWNER, "create-dana"),
        &NewUser {
            office_id: Some(PRAKARI_OFFICE),
            ..new_front_desk(LOGIN, Some(PASSWORD))
        },
    )
    .unwrap();
    let assigned: (String, Option<String>) = db
        .conn()
        .query_row(
            "SELECT role.template_key, user_role.office_id FROM user_role \
             JOIN role ON role.id = user_role.role_id WHERE user_role.user_id = ?1",
            [&user_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(
        assigned,
        ("fd".to_string(), Some(PRAKARI_OFFICE.to_string()))
    );
}

#[test]
fn creating_a_user_writes_a_success_audit_row_linked_to_its_command() {
    let db = credentials_db();
    let user_id = create_dana(&db);
    let linked = count(
        &db,
        &format!(
            "SELECT COUNT(*) FROM audit_event JOIN command ON command.id = audit_event.command_id \
             WHERE audit_event.action = 'create_user' AND audit_event.outcome = 'success' \
             AND audit_event.target_id = '{user_id}' AND audit_event.user_id = '{OWNER}'"
        ),
    );
    assert_eq!(linked, 1);
}

#[test]
fn a_taken_login_is_refused_regardless_of_case_and_creates_nothing() {
    let db = credentials_db();
    create_dana(&db);
    let users_before = count(&db, "SELECT COUNT(*) FROM user");
    let outcome = organization::create_user(
        &db,
        &as_user(OWNER, "create-again"),
        &new_front_desk("DANA", Some(PASSWORD)),
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Credential(CredentialError::LoginTaken))
    ));
    assert_eq!(count(&db, "SELECT COUNT(*) FROM user"), users_before);
}

#[test]
fn an_unknown_template_or_a_short_password_creates_no_user_no_role_and_no_credential() {
    let db = credentials_db();
    let users_before = count(&db, "SELECT COUNT(*) FROM user");
    let roles_before = count(&db, "SELECT COUNT(*) FROM user_role");
    let unknown_template = organization::create_user(
        &db,
        &as_user(OWNER, "bad-template"),
        &NewUser {
            template_key: Some("nonesuch"),
            ..new_front_desk(LOGIN, Some(PASSWORD))
        },
    );
    assert!(matches!(
        unknown_template,
        Err(CommandError::Credential(CredentialError::UnknownTemplate))
    ));
    let short_password = organization::create_user(
        &db,
        &as_user(OWNER, "short"),
        &new_front_desk(LOGIN, Some("short")),
    );
    assert!(matches!(
        short_password,
        Err(CommandError::Credential(CredentialError::PasswordTooShort))
    ));
    assert_eq!(count(&db, "SELECT COUNT(*) FROM user"), users_before);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM user_role"), roles_before);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM user_credential"), 0);
}

#[test]
fn a_password_without_a_login_and_an_empty_login_are_refused() {
    let db = credentials_db();
    let without_login = organization::create_user(
        &db,
        &as_user(OWNER, "no-login"),
        &NewUser {
            login: None,
            ..new_front_desk(LOGIN, Some(PASSWORD))
        },
    );
    assert!(matches!(
        without_login,
        Err(CommandError::Credential(
            CredentialError::PasswordWithoutLogin
        ))
    ));
    let empty = organization::create_user(
        &db,
        &as_user(OWNER, "empty-login"),
        &new_front_desk("   ", None),
    );
    assert!(matches!(
        empty,
        Err(CommandError::Credential(CredentialError::EmptyLogin))
    ));
}

#[test]
fn users_without_a_login_may_coexist() {
    let db = credentials_db();
    let outcome = db.conn().execute(
        "INSERT INTO user (id, name) VALUES ('01JA0000000000000000000301', 'A'), \
         ('01JA0000000000000000000302', 'B')",
        [],
    );
    assert!(outcome.is_ok());
}

const MANAGER: &str = "01JA0000000000000000000203";
const OWNER_LOGIN: &str = "olive";
const FRONT_DESK_LOGIN: &str = "frank";

fn new_owner() -> NewUser<'static> {
    NewUser {
        name: "Olive",
        login: Some(OWNER_LOGIN),
        template_key: Some("own"),
        office_id: None,
        password: Some(PASSWORD),
    }
}

fn managed_db() -> Db {
    let db = credentials_db();
    insert_user_with_template(&db, MANAGER, "Manager", "om");
    db
}

fn denied_for_security_admin(db: &Db, user_id: &str, action: &str) -> i64 {
    count(
        db,
        &format!(
            "SELECT COUNT(*) FROM audit_event WHERE user_id = '{user_id}' AND action = '{action}' \
             AND outcome = 'denied' AND permission = 'security.admin'"
        ),
    )
}

fn create_owner_as(db: &Db, actor: &str, key: &str) -> Result<String, CommandError> {
    organization::create_user(db, &as_user(actor, key), &new_owner())
}

#[test]
fn an_office_manager_creating_an_owner_is_forbidden_writes_nothing_and_is_audited_as_denied() {
    let db = managed_db();
    let users_before = count(&db, "SELECT COUNT(*) FROM user");
    let roles_before = count(&db, "SELECT COUNT(*) FROM user_role");
    let outcome = create_owner_as(&db, MANAGER, "make-owner");
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: prakari::permissions::Permission::SecurityAdmin
        })
    ));
    assert_eq!(count(&db, "SELECT COUNT(*) FROM user"), users_before);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM user_role"), roles_before);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM user_credential"), 0);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM command"), 0);
    assert_eq!(denied_for_security_admin(&db, MANAGER, "create_user"), 1);
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM audit_event WHERE action = 'create_user'"
        ),
        1
    );
}

#[test]
fn an_office_manager_resetting_an_owners_password_is_forbidden_and_the_old_password_still_works() {
    let db = managed_db();
    create_owner_as(&db, OWNER, "make-owner").unwrap();
    let owner_id = users_id(&db, OWNER_LOGIN);
    let outcome = credentials::set_password(
        &db,
        &as_user(MANAGER, "reset-owner"),
        &owner_id,
        NEW_PASSWORD,
    );
    assert!(matches!(outcome, Err(CommandError::Forbidden { .. })));
    assert_eq!(denied_for_security_admin(&db, MANAGER, "set_password"), 1);
    assert!(credentials::verify_sign_in(&db, OWNER_LOGIN, PASSWORD).is_ok());
    assert!(credentials::verify_sign_in(&db, OWNER_LOGIN, NEW_PASSWORD).is_err());
}

#[test]
fn an_office_manager_cannot_reset_a_user_who_holds_security_admin_through_a_custom_role() {
    let db = managed_db();
    let admin_id = organization::create_user(
        &db,
        &as_user(OWNER, "make-admin"),
        &new_front_desk("ada", Some(PASSWORD)),
    )
    .unwrap();
    create_role(
        &db,
        "custom-admin",
        "Custom admin",
        &[prakari::permissions::Permission::SecurityAdmin],
    );
    execute(
        &db,
        "UPDATE role SET assignable_by_manager = 1 WHERE id = 'custom-admin'",
        [],
    );
    assign_role(&db, &admin_id, "custom-admin", None);
    let outcome = credentials::set_password(
        &db,
        &as_user(MANAGER, "reset-admin"),
        &admin_id,
        NEW_PASSWORD,
    );
    assert!(matches!(outcome, Err(CommandError::Forbidden { .. })));
    assert_eq!(denied_for_security_admin(&db, MANAGER, "set_password"), 1);
}

#[test]
fn an_office_manager_cannot_reset_a_user_who_holds_an_unassignable_role_without_security_admin() {
    let db = managed_db();
    let target = organization::create_user(
        &db,
        &as_user(OWNER, "make-target"),
        &new_front_desk("tess", Some(PASSWORD)),
    )
    .unwrap();
    create_role(
        &db,
        "restricted",
        "Restricted",
        &[prakari::permissions::Permission::PatientView],
    );
    assign_role(&db, &target, "restricted", None);
    let outcome = credentials::set_password(
        &db,
        &as_user(MANAGER, "reset-target"),
        &target,
        NEW_PASSWORD,
    );
    assert!(matches!(outcome, Err(CommandError::Forbidden { .. })));
    assert_eq!(denied_for_security_admin(&db, MANAGER, "set_password"), 1);
}

const PRACTICE_YESTERDAY: &str = "2026-11-02";
const PRACTICE_TODAY: &str = "2026-11-03";
const PRACTICE_TOMORROW: &str = "2026-11-04";

fn owner_with_assignment(db: &Db, effective_from: &str, effective_to: Option<&str>) -> String {
    let owner_id = create_owner_as(db, OWNER, "make-owner").unwrap();
    execute(
        db,
        "UPDATE user_role SET effective_from = ?2, effective_to = ?3 WHERE user_id = ?1",
        rusqlite::params![owner_id, effective_from, effective_to],
    );
    owner_id
}

#[test]
fn an_office_manager_can_reset_a_user_whose_owner_assignment_ended_yesterday() {
    let db = managed_db();
    let owner_id = owner_with_assignment(&db, "2020-01-01", Some(PRACTICE_YESTERDAY));
    credentials::set_password(
        &db,
        &as_user(MANAGER, "reset-former-owner"),
        &owner_id,
        NEW_PASSWORD,
    )
    .unwrap();
    assert!(credentials::verify_sign_in(&db, OWNER_LOGIN, NEW_PASSWORD).is_ok());
}

#[test]
fn an_office_manager_can_reset_a_user_whose_owner_assignment_ends_today() {
    let db = managed_db();
    let owner_id = owner_with_assignment(&db, "2020-01-01", Some(PRACTICE_TODAY));
    credentials::set_password(
        &db,
        &as_user(MANAGER, "reset-owner-ending-today"),
        &owner_id,
        NEW_PASSWORD,
    )
    .unwrap();
    assert!(credentials::verify_sign_in(&db, OWNER_LOGIN, NEW_PASSWORD).is_ok());
}

#[test]
fn an_office_manager_can_reset_a_user_whose_owner_assignment_starts_tomorrow() {
    let db = managed_db();
    let owner_id = owner_with_assignment(&db, PRACTICE_TOMORROW, None);
    credentials::set_password(
        &db,
        &as_user(MANAGER, "reset-future-owner"),
        &owner_id,
        NEW_PASSWORD,
    )
    .unwrap();
    assert!(credentials::verify_sign_in(&db, OWNER_LOGIN, NEW_PASSWORD).is_ok());
}

#[test]
fn an_office_manager_cannot_reset_a_user_whose_owner_assignment_ends_tomorrow() {
    let db = managed_db();
    let owner_id = owner_with_assignment(&db, "2020-01-01", Some(PRACTICE_TOMORROW));
    let outcome = credentials::set_password(
        &db,
        &as_user(MANAGER, "reset-current-owner"),
        &owner_id,
        NEW_PASSWORD,
    );
    assert!(matches!(outcome, Err(CommandError::Forbidden { .. })));
    assert!(credentials::verify_sign_in(&db, OWNER_LOGIN, PASSWORD).is_ok());
}

#[test]
fn an_office_manager_cannot_reset_a_user_whose_owner_assignment_starts_today() {
    let db = managed_db();
    let owner_id = owner_with_assignment(&db, PRACTICE_TODAY, None);
    let outcome = credentials::set_password(
        &db,
        &as_user(MANAGER, "reset-new-owner"),
        &owner_id,
        NEW_PASSWORD,
    );
    assert!(matches!(outcome, Err(CommandError::Forbidden { .. })));
}

#[test]
fn an_office_manager_cannot_reset_a_user_whose_unassignable_role_without_security_admin_starts_today()
 {
    let db = managed_db();
    let target = organization::create_user(
        &db,
        &as_user(OWNER, "make-target"),
        &new_front_desk("tess", Some(PASSWORD)),
    )
    .unwrap();
    create_role(
        &db,
        "restricted",
        "Restricted",
        &[prakari::permissions::Permission::PatientView],
    );
    let assignment = assign_role(&db, &target, "restricted", None);
    execute(
        &db,
        "UPDATE user_role SET effective_from = ?2 WHERE id = ?1",
        rusqlite::params![assignment, PRACTICE_TODAY],
    );
    let outcome = credentials::set_password(
        &db,
        &as_user(MANAGER, "reset-target"),
        &target,
        NEW_PASSWORD,
    );
    assert!(matches!(outcome, Err(CommandError::Forbidden { .. })));
}

#[test]
fn an_office_manager_can_deactivate_a_user_whose_owner_assignment_ended_yesterday() {
    let db = managed_db();
    let owner_id = owner_with_assignment(&db, "2020-01-01", Some(PRACTICE_YESTERDAY));
    access::deactivate_user(&db, &as_user(MANAGER, "deactivate-former-owner"), &owner_id).unwrap();
    assert_eq!(
        count(
            &db,
            &format!("SELECT COUNT(*) FROM user_deactivation WHERE user_id = '{owner_id}'")
        ),
        1
    );
}

#[test]
fn an_office_manager_can_still_create_and_reset_front_desk_users() {
    let db = managed_db();
    let created = organization::create_user(
        &db,
        &as_user(MANAGER, "make-frank"),
        &new_front_desk(FRONT_DESK_LOGIN, Some(PASSWORD)),
    )
    .unwrap();
    credentials::set_password(
        &db,
        &as_user(MANAGER, "reset-frank"),
        &created,
        NEW_PASSWORD,
    )
    .unwrap();
    assert!(credentials::verify_sign_in(&db, FRONT_DESK_LOGIN, NEW_PASSWORD).is_ok());
}

#[test]
fn an_owner_can_create_an_owner_and_reset_an_owners_password() {
    let db = managed_db();
    let created = create_owner_as(&db, OWNER, "make-owner").unwrap();
    credentials::set_password(&db, &as_user(OWNER, "reset-owner"), &created, NEW_PASSWORD).unwrap();
    assert!(credentials::verify_sign_in(&db, OWNER_LOGIN, NEW_PASSWORD).is_ok());
}

fn users_id(db: &Db, login: &str) -> String {
    prakari::users::user_id_for_login(db, login)
        .unwrap()
        .unwrap()
}
