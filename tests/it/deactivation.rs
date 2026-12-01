use crate::common::*;
use chrono::DateTime;
use prakari::access::{
    self, AccessError, Conflict, ConflictAcknowledgement, NewOverride, RoleAssignment,
};
use prakari::access_review;
use prakari::breakglass::{self, NewBreakglassUse};
use prakari::chart_state;
use prakari::commands::{self, CommandError, CommandRequest, Reader};
use prakari::credentials::{self, CredentialError};
use prakari::db::{Clock, Db, SYSTEM_USER_ID};
use prakari::deactivation::{
    self, DeactivationClosure, DeactivationCtx, DeactivationEvent, DeactivationRefusal,
    DeactivationState,
};
use prakari::organization::{self, NewUser};
use prakari::permissions::{self, Access, OverrideEffect, Permission};
use prakari::users::{self, SignInError};

const OWNER: &str = "01JA0000000000000000000081";
const SECOND_OWNER: &str = "01JA0000000000000000000082";
const MANAGER: &str = "01JA0000000000000000000083";
const SECOND_MANAGER: &str = "01JA0000000000000000000084";
const STAFF: &str = "01JA0000000000000000000085";
const UNKNOWN: &str = "01JA0000000000000000000099";
const WINDOW_NOTE: &str = "patient called about tomorrow's visit";
const LATE_SAME_EVENING: &str = "2026-11-03T23:59:59-07:00";
const NEXT_MORNING: &str = "2026-11-04T00:00:00-07:00";
const LOGIN: &str = "dana";
const PASSWORD: &str = "correct horse battery";
const WRONG_PASSWORD: &str = "tr0ub4dor-and-3";
const NEW_PASSWORD: &str = "a different long phrase";
const BEFORE_RECEIPT_DENIAL_LAPSES: &str = "2026-12-03T19:59:00-06:00";
const AFTER_RECEIPT_DENIAL_LAPSES: &str = "2026-12-03T20:01:00-06:00";
const A_WEEK_LATER: &str = "2026-11-10T20:00:00-07:00";
const TWO_WEEKS_LATER: &str = "2026-11-17T20:00:00-07:00";

fn as_user<'a>(user_id: &'a str, key: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id,
        idempotency_key: key,
        request_hash: "hash",
    }
}

fn staffed_db() -> Db {
    let db = prakari_db();
    prakari_fixture(&db);
    insert_user_with_template(&db, OWNER, "Owner", "own");
    insert_user_with_template(&db, MANAGER, "Manager", "om");
    insert_user_with_template(&db, STAFF, "Front Desk", "fd");
    db
}

fn two_owner_db() -> Db {
    let db = staffed_db();
    insert_user_with_template(&db, SECOND_OWNER, "Second Owner", "own");
    db
}

fn deactivate(db: &Db, actor: &str, user_id: &str) -> Result<String, CommandError> {
    access::deactivate_user(db, &as_user(actor, user_id), user_id)
}

fn undo(db: &Db, actor: &str, user_id: &str) -> Result<String, CommandError> {
    access::undo_deactivation(db, &as_user(actor, user_id), user_id)
}

fn reactivate(db: &Db, actor: &str, user_id: &str) -> Result<String, CommandError> {
    access::reactivate_user(db, &as_user(actor, user_id), user_id)
}

fn holds(db: &Db, user_id: &str, permission: Permission) -> bool {
    permissions::permits(
        db,
        user_id,
        &Access {
            permission,
            office_id: None,
        },
    )
    .unwrap()
}

fn assert_access_error<T: std::fmt::Debug>(
    outcome: Result<T, CommandError>,
    expected: fn(&AccessError) -> bool,
) {
    match outcome {
        Err(CommandError::Access(refusal)) if expected(&refusal) => {}
        other => panic!("unexpected outcome {other:?}"),
    }
}

fn assert_forbidden<T: std::fmt::Debug>(outcome: Result<T, CommandError>, expected: Permission) {
    match outcome {
        Err(CommandError::Forbidden { permission }) => assert_eq!(permission, expected),
        other => panic!("expected Forbidden {expected:?}, got {other:?}"),
    }
}

fn deactivation_rows(db: &Db) -> i64 {
    count(db, "SELECT COUNT(*) FROM user_deactivation")
}

fn open_deactivations(db: &Db) -> i64 {
    count(
        db,
        "SELECT COUNT(*) FROM user_deactivation WHERE reactivated_at IS NULL",
    )
}

fn audit_rows(db: &Db, action: &str, outcome: &str) -> i64 {
    db.conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event WHERE action = ?1 AND outcome = ?2",
            [action, outcome],
            |row| row.get(0),
        )
        .unwrap()
}

fn instant(text: &str) -> Clock {
    Clock::Fixed(DateTime::parse_from_rfc3339(text).unwrap())
}

fn create_dana(db: &Db) -> String {
    organization::create_user(
        db,
        &as_user(OWNER, "create-dana"),
        &NewUser {
            name: "Dana",
            login: Some(LOGIN),
            template_key: Some("fd"),
            office_id: None,
            password: Some(PASSWORD),
        },
    )
    .unwrap()
}

fn grant_override(db: &Db, user_id: &str, permission: Permission, effect: OverrideEffect) {
    access::add_override(
        db,
        &as_user(OWNER, "override"),
        &NewOverride {
            user_id,
            permission,
            effect,
            reason: "covering the owner this month",
            permanent_reason: None,
        },
    )
    .unwrap();
}

fn assign(db: &Db, actor: &str, user_id: &str, template_key: &str) -> Result<String, CommandError> {
    let role_id = template_role(db, template_key);
    access::assign_role(
        db,
        &as_user(actor, template_key),
        &RoleAssignment {
            user_id,
            role_id: &role_id,
            office_id: None,
        },
    )
}

fn user_audits(db: &Db, user_id: &str, action: &str, outcome: &str) -> i64 {
    db.conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event WHERE user_id = ?1 AND action = ?2 AND outcome = ?3",
            [user_id, action, outcome],
            |row| row.get(0),
        )
        .unwrap()
}

fn failed_attempts(db: &Db, user_id: &str) -> i64 {
    db.conn()
        .query_row(
            "SELECT failed_attempts FROM user_credential WHERE user_id = ?1",
            [user_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn receipt_conflicts(user_id: &str) -> Vec<Conflict> {
    access::CONTROLLING
        .into_iter()
        .map(|controls| Conflict {
            user_id: user_id.to_string(),
            collects: Permission::MoneyReceive,
            controls,
        })
        .collect()
}

#[test]
fn a_manager_cannot_give_a_deactivated_user_a_conflicting_role_to_bring_back() {
    let db = staffed_db();
    deactivate(&db, MANAGER, STAFF).unwrap();
    let outcome = assign(&db, MANAGER, STAFF, "om");
    match outcome {
        Err(CommandError::Access(AccessError::UnacknowledgedConflicts(conflicts))) => {
            assert_eq!(conflicts, receipt_conflicts(STAFF));
        }
        other => panic!("expected UnacknowledgedConflicts, got {other:?}"),
    }
    reactivate(&db, MANAGER, STAFF).unwrap();
    assert!(holds(&db, STAFF, Permission::MoneyReceive));
    assert!(!holds(&db, STAFF, Permission::MoneyDeposit));
    let staff_roles = format!("SELECT COUNT(*) FROM user_role WHERE user_id = '{STAFF}'");
    assert_eq!(count(&db, &staff_roles), 1);
}

fn role_permission_names(db: &Db, role_id: &str) -> Vec<String> {
    db.conn()
        .prepare("SELECT permission FROM role_permission WHERE role_id = ?1 ORDER BY permission")
        .unwrap()
        .query_map([role_id], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn editing_a_role_is_refused_when_a_deactivated_holder_would_have_an_unacknowledged_conflict() {
    let db = staffed_db();
    deactivate(&db, MANAGER, STAFF).unwrap();
    let front_desk = template_role(&db, "fd");
    let before = role_permission_names(&db, &front_desk);
    let mut widened: Vec<Permission> = before
        .iter()
        .map(|text| Permission::parse(text).unwrap())
        .collect();
    widened.push(Permission::MoneyDeposit);
    let outcome = access::edit_role(&db, &as_user(OWNER, "edit"), &front_desk, &widened);
    match outcome {
        Err(CommandError::Access(AccessError::UnacknowledgedConflicts(conflicts))) => {
            assert!(conflicts.iter().any(|conflict| {
                conflict.user_id == STAFF
                    && conflict.collects == Permission::MoneyReceive
                    && conflict.controls == Permission::MoneyDeposit
            }));
        }
        other => panic!("expected UnacknowledgedConflicts, got {other:?}"),
    }
    assert_eq!(role_permission_names(&db, &front_desk), before);
    assert_eq!(open_deactivations(&db), 1);
}

#[test]
fn undo_is_refused_while_the_user_would_come_back_holding_an_unacknowledged_conflict() {
    let mut db = staffed_db();
    grant_override(&db, STAFF, Permission::MoneyReceive, OverrideEffect::Deny);
    assign(&db, MANAGER, STAFF, "om").unwrap();
    db.set_clock(instant(BEFORE_RECEIPT_DENIAL_LAPSES));
    deactivate(&db, MANAGER, STAFF).unwrap();
    db.set_clock(instant(AFTER_RECEIPT_DENIAL_LAPSES));
    match undo(&db, MANAGER, STAFF) {
        Err(CommandError::Access(AccessError::UnacknowledgedConflicts(conflicts))) => {
            assert_eq!(conflicts, receipt_conflicts(STAFF));
        }
        other => panic!("expected UnacknowledgedConflicts, got {other:?}"),
    }
    assert_eq!(open_deactivations(&db), 1);
    for conflict in receipt_conflicts(STAFF) {
        access::acknowledge_conflict(
            &db,
            &as_user(OWNER, conflict.controls.as_str()),
            &ConflictAcknowledgement {
                user_id: STAFF,
                collects: conflict.collects,
                controls: conflict.controls,
                reason: "two-person count at close every evening",
            },
        )
        .unwrap();
    }
    access::undo_deactivation(&db, &as_user(MANAGER, "after-acknowledging"), STAFF).unwrap();
    assert!(users::sign_in(&db, STAFF).is_ok());
}

#[test]
fn a_manager_cannot_reset_the_password_of_a_deactivated_security_admin_holder() {
    let db = staffed_db();
    let dana = create_dana(&db);
    grant_override(&db, &dana, Permission::SecurityAdmin, OverrideEffect::Grant);
    deactivate(&db, OWNER, &dana).unwrap();
    let outcome = credentials::set_password(&db, &as_user(MANAGER, "reset"), &dana, NEW_PASSWORD);
    assert_forbidden(outcome, Permission::SecurityAdmin);
    reactivate(&db, OWNER, &dana).unwrap();
    assert!(credentials::verify_sign_in(&db, LOGIN, PASSWORD).is_ok());
    assert!(matches!(
        credentials::verify_sign_in(&db, LOGIN, NEW_PASSWORD),
        Err(CredentialError::Refused)
    ));
}

#[test]
fn undo_is_forbidden_once_the_deactivator_no_longer_holds_security_admin_for_an_owner() {
    let db = two_owner_db();
    let owner_assignment = assign(&db, OWNER, MANAGER, "own").unwrap();
    deactivate(&db, MANAGER, SECOND_OWNER).unwrap();
    access::end_role(&db, &as_user(OWNER, "end-own"), &owner_assignment).unwrap();
    assert!(!holds(&db, MANAGER, Permission::SecurityAdmin));
    let outcome = undo(&db, MANAGER, SECOND_OWNER);
    assert_forbidden(outcome, Permission::SecurityAdmin);
    assert!(matches!(
        users::sign_in(&db, SECOND_OWNER),
        Err(SignInError::Deactivated)
    ));
    assert_eq!(open_deactivations(&db), 1);
}

#[test]
fn a_deactivated_user_gets_the_wrong_password_refusal_whether_or_not_the_password_is_right() {
    let db = staffed_db();
    let dana = create_dana(&db);
    assert!(matches!(
        credentials::verify_sign_in(&db, LOGIN, WRONG_PASSWORD),
        Err(CredentialError::Refused)
    ));
    deactivate(&db, MANAGER, &dana).unwrap();
    for password in [PASSWORD, WRONG_PASSWORD] {
        let outcome = credentials::verify_sign_in(&db, LOGIN, password);
        assert!(
            matches!(outcome, Err(CredentialError::Refused)),
            "{outcome:?}"
        );
    }
    assert_eq!(user_audits(&db, &dana, "sign_in", "success"), 0);
    assert_eq!(user_audits(&db, &dana, "sign_in", "denied"), 2);
    assert_eq!(failed_attempts(&db, &dana), 1);
}

#[test]
fn a_deactivated_reviewer_is_not_notified_of_a_breakglass_use() {
    let books = books();
    let db = &books.db;
    insert_user_with_template(db, OWNER, "Owner", "own");
    insert_user_with_template(db, MANAGER, "Manager", "om");
    insert_user_with_template(db, STAFF, "Front Desk", "fd");
    deactivate(db, OWNER, MANAGER).unwrap();
    breakglass::open_breakglass(
        db,
        &as_user(STAFF, "glass"),
        &NewBreakglassUse {
            patient_id: &books.patient_id,
            reason_code: "patient_on_phone",
            note: WINDOW_NOTE,
        },
    )
    .unwrap();
    let notified = |user_id: &str| {
        count(
            db,
            &format!("SELECT COUNT(*) FROM notification WHERE user_id = '{user_id}'"),
        )
    };
    assert_eq!(notified(OWNER), 1);
    assert_eq!(notified(MANAGER), 0);
}

#[test]
fn a_deactivated_user_drops_out_of_the_unused_permissions_review() {
    let db = staffed_db();
    let reader = Reader { user_id: OWNER };
    let listed = |db: &Db| {
        access_review::unused_permissions(db, &reader, 90)
            .unwrap()
            .into_iter()
            .filter(|unused| unused.user_id == STAFF)
            .count()
    };
    assert!(listed(&db) > 0);
    deactivate(&db, MANAGER, STAFF).unwrap();
    assert_eq!(listed(&db), 0);
}

#[test]
fn a_deactivated_user_cannot_change_their_password() {
    let db = staffed_db();
    let dana = create_dana(&db);
    deactivate(&db, MANAGER, &dana).unwrap();
    let outcome = credentials::change_password(&db, LOGIN, PASSWORD, NEW_PASSWORD);
    assert!(
        matches!(outcome, Err(CredentialError::Refused)),
        "{outcome:?}"
    );
    assert_eq!(user_audits(&db, &dana, "change_password", "success"), 0);
    reactivate(&db, MANAGER, &dana).unwrap();
    assert!(credentials::verify_sign_in(&db, LOGIN, PASSWORD).is_ok());
}

#[test]
fn a_deactivated_user_fails_sign_in_with_a_distinct_refusal() {
    let db = staffed_db();
    assert!(users::sign_in(&db, STAFF).is_ok());
    deactivate(&db, MANAGER, STAFF).unwrap();
    assert!(matches!(
        users::sign_in(&db, STAFF),
        Err(SignInError::Deactivated)
    ));
    assert!(matches!(
        users::sign_in(&db, UNKNOWN),
        Err(SignInError::UnknownUser)
    ));
}

#[test]
fn a_deactivated_users_next_command_is_refused_and_audited_as_denied() {
    let books = books();
    let db = &books.db;
    insert_user_with_template(db, MANAGER, "Manager", "om");
    insert_user_with_template(db, STAFF, "Front Desk", "fd");
    deactivate(db, MANAGER, STAFF).unwrap();
    let outcome = breakglass::open_breakglass(
        db,
        &as_user(STAFF, "glass"),
        &NewBreakglassUse {
            patient_id: &books.patient_id,
            reason_code: "patient_on_phone",
            note: WINDOW_NOTE,
        },
    );
    assert!(
        matches!(outcome, Err(CommandError::Deactivated)),
        "{outcome:?}"
    );
    assert_eq!(count(db, "SELECT COUNT(*) FROM breakglass_use"), 0);
    assert_eq!(audit_rows(db, "open_breakglass", "denied"), 1);
    assert_eq!(audit_rows(db, "open_breakglass", "success"), 0);
}

#[test]
fn a_deactivated_users_next_read_is_refused() {
    let db = two_owner_db();
    let reader = Reader {
        user_id: SECOND_OWNER,
    };
    assert!(access_review::security_admin_holders(&db, &reader).is_ok());
    deactivate(&db, OWNER, SECOND_OWNER).unwrap();
    let outcome = access_review::security_admin_holders(&db, &reader);
    assert!(
        matches!(outcome, Err(CommandError::Deactivated)),
        "{outcome:?}"
    );
}

#[test]
fn commands_sign_in_refuses_a_deactivated_user() {
    let db = staffed_db();
    deactivate(&db, MANAGER, STAFF).unwrap();
    assert!(matches!(
        commands::sign_in(&db, STAFF),
        Err(CommandError::Deactivated)
    ));
}

#[test]
fn a_deactivated_user_satisfies_no_permission_check() {
    let db = staffed_db();
    assert!(holds(&db, STAFF, Permission::PatientView));
    deactivate(&db, MANAGER, STAFF).unwrap();
    assert!(!holds(&db, STAFF, Permission::PatientView));
    assert!(!holds(&db, STAFF, Permission::BreakglassUse));
    let at_office = Access {
        permission: Permission::PatientView,
        office_id: Some(PRAKARI_OFFICE),
    };
    assert!(!permissions::permits(&db, STAFF, &at_office).unwrap());
}

#[test]
fn a_deactivated_users_open_window_stops_counting_and_counts_again_after_undo() {
    let books = books();
    let db = &books.db;
    insert_user_with_template(db, OWNER, "Owner", "own");
    insert_user_with_template(db, MANAGER, "Manager", "om");
    insert_user_with_template(db, STAFF, "Front Desk", "fd");
    let reader = Reader { user_id: STAFF };
    let open_chart =
        || chart_state::chart_state(db, &reader, &books.chart_id, service_date(), None).map(drop);
    breakglass::open_breakglass(
        db,
        &as_user(STAFF, "glass"),
        &NewBreakglassUse {
            patient_id: &books.patient_id,
            reason_code: "patient_on_phone",
            note: WINDOW_NOTE,
        },
    )
    .unwrap();
    assert!(open_chart().is_ok());
    deactivate(db, MANAGER, STAFF).unwrap();
    assert!(matches!(open_chart(), Err(CommandError::Deactivated)));
    undo(db, MANAGER, STAFF).unwrap();
    assert!(open_chart().is_ok());
    assert_eq!(count(db, "SELECT COUNT(*) FROM breakglass_use"), 1);
}

#[test]
fn a_deactivated_user_is_not_listed_as_a_security_admin_holder() {
    let db = two_owner_db();
    let reader = Reader { user_id: OWNER };
    let before = access_review::security_admin_holders(&db, &reader).unwrap();
    assert_eq!(before.user_ids, [OWNER, SECOND_OWNER]);
    deactivate(&db, OWNER, SECOND_OWNER).unwrap();
    let after = access_review::security_admin_holders(&db, &reader).unwrap();
    assert_eq!(after.user_ids, [OWNER]);
}

#[test]
fn an_office_manager_deactivates_a_front_desk_user_and_the_command_is_audited() {
    let db = staffed_db();
    let result = deactivate(&db, MANAGER, STAFF).unwrap();
    assert_eq!(result, STAFF);
    assert_eq!(open_deactivations(&db), 1);
    let (by, command_id): (String, String) = db
        .conn()
        .query_row(
            "SELECT deactivated_by, command_id FROM user_deactivation WHERE user_id = ?1",
            [STAFF],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(by, MANAGER);
    let audited: (String, String, String) = db
        .conn()
        .query_row(
            "SELECT user_id, target_id, command_id FROM audit_event \
             WHERE action = 'deactivate_user' AND outcome = 'success'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        audited,
        (MANAGER.to_string(), STAFF.to_string(), command_id)
    );
}

#[test]
fn an_office_manager_cannot_deactivate_an_owner() {
    let db = two_owner_db();
    let outcome = deactivate(&db, MANAGER, OWNER);
    assert_forbidden(outcome, Permission::SecurityAdmin);
    assert_eq!(deactivation_rows(&db), 0);
    assert!(users::sign_in(&db, OWNER).is_ok());
    assert_eq!(audit_rows(&db, "deactivate_user", "denied"), 1);
}

#[test]
fn an_office_manager_cannot_deactivate_the_only_owner_either() {
    let db = staffed_db();
    let outcome = deactivate(&db, MANAGER, OWNER);
    assert_forbidden(outcome, Permission::SecurityAdmin);
    assert_eq!(deactivation_rows(&db), 0);
}

#[test]
fn an_office_manager_cannot_deactivate_a_holder_of_security_admin_through_an_override() {
    let db = staffed_db();
    access::add_override(
        &db,
        &as_user(OWNER, "grant"),
        &NewOverride {
            user_id: STAFF,
            permission: Permission::SecurityAdmin,
            effect: OverrideEffect::Grant,
            reason: "covering the owner this month",
            permanent_reason: None,
        },
    )
    .unwrap();
    let outcome = deactivate(&db, MANAGER, STAFF);
    assert_forbidden(outcome, Permission::SecurityAdmin);
    assert_eq!(deactivation_rows(&db), 0);
}

#[test]
fn an_owner_deactivates_another_owner_while_one_remains() {
    let db = two_owner_db();
    deactivate(&db, OWNER, SECOND_OWNER).unwrap();
    assert!(matches!(
        users::sign_in(&db, SECOND_OWNER),
        Err(SignInError::Deactivated)
    ));
    assert!(holds(&db, OWNER, Permission::SecurityAdmin));
}

#[test]
fn a_user_without_users_manage_cannot_deactivate() {
    let db = staffed_db();
    insert_user_with_template(&db, SECOND_MANAGER, "Other Front Desk", "fd");
    let outcome = deactivate(&db, STAFF, SECOND_MANAGER);
    assert_forbidden(outcome, Permission::UsersManage);
    assert_eq!(deactivation_rows(&db), 0);
}

#[test]
fn deactivating_the_only_security_admin_is_refused_and_writes_nothing() {
    let db = staffed_db();
    let outcome = deactivate(&db, OWNER, OWNER);
    assert_access_error(outcome, |refusal| {
        matches!(refusal, AccessError::LastSecurityAdmin)
    });
    assert_eq!(deactivation_rows(&db), 0);
    assert!(users::sign_in(&db, OWNER).is_ok());
    assert!(holds(&db, OWNER, Permission::SecurityAdmin));
}

#[test]
fn a_user_cannot_deactivate_themselves() {
    let db = two_owner_db();
    for actor in [MANAGER, OWNER] {
        let outcome = deactivate(&db, actor, actor);
        assert_access_error(outcome, |refusal| {
            matches!(refusal, AccessError::SelfDeactivation)
        });
    }
    assert_eq!(deactivation_rows(&db), 0);
    assert!(users::sign_in(&db, MANAGER).is_ok());
    assert!(users::sign_in(&db, OWNER).is_ok());
}

#[test]
fn deactivating_the_system_user_an_unknown_user_or_a_deactivated_user_is_refused() {
    let db = staffed_db();
    assert_access_error(deactivate(&db, MANAGER, SYSTEM_USER_ID), |refusal| {
        matches!(refusal, AccessError::SystemUser)
    });
    assert_access_error(deactivate(&db, MANAGER, UNKNOWN), |refusal| {
        matches!(refusal, AccessError::UnknownUser)
    });
    deactivate(&db, MANAGER, STAFF).unwrap();
    let again = access::deactivate_user(&db, &as_user(MANAGER, "again"), STAFF);
    assert_access_error(again, |refusal| {
        matches!(refusal, AccessError::AlreadyDeactivated)
    });
    assert_eq!(deactivation_rows(&db), 1);
}

#[test]
fn undo_by_the_same_user_the_same_day_restores_sign_in_and_keeps_the_history() {
    let db = staffed_db();
    deactivate(&db, MANAGER, STAFF).unwrap();
    assert!(!holds(&db, STAFF, Permission::PatientView));
    let result = undo(&db, MANAGER, STAFF).unwrap();
    assert_eq!(result, STAFF);
    assert!(users::sign_in(&db, STAFF).is_ok());
    assert!(holds(&db, STAFF, Permission::PatientView));
    assert_eq!(deactivation_rows(&db), 1);
    assert_eq!(open_deactivations(&db), 0);
    let recorded: (String, String, String, String) = db
        .conn()
        .query_row(
            "SELECT deactivated_by, reactivated_by, command_id, reactivation_command_id \
             FROM user_deactivation",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(recorded.0, MANAGER);
    assert_eq!(recorded.1, MANAGER);
    assert_ne!(recorded.2, recorded.3);
    let audited_command: String = db
        .conn()
        .query_row(
            "SELECT command_id FROM audit_event \
             WHERE action = 'undo_deactivation' AND outcome = 'success'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(audited_command, recorded.3);
}

#[test]
fn undo_by_another_user_is_refused() {
    let db = staffed_db();
    insert_user_with_template(&db, SECOND_MANAGER, "Other Manager", "om");
    deactivate(&db, MANAGER, STAFF).unwrap();
    let outcome = undo(&db, SECOND_MANAGER, STAFF);
    assert_access_error(outcome, |refusal| {
        matches!(refusal, AccessError::NotTheDeactivator)
    });
    assert!(matches!(
        users::sign_in(&db, STAFF),
        Err(SignInError::Deactivated)
    ));
    assert_eq!(open_deactivations(&db), 1);
}

#[test]
fn undo_is_allowed_late_the_same_local_day_and_refused_the_next_one() {
    let mut db = staffed_db();
    deactivate(&db, MANAGER, STAFF).unwrap();
    db.set_clock(instant(NEXT_MORNING));
    let next_day = undo(&db, MANAGER, STAFF);
    assert_access_error(next_day, |refusal| {
        matches!(refusal, AccessError::DeactivationNotToday)
    });
    assert!(matches!(
        users::sign_in(&db, STAFF),
        Err(SignInError::Deactivated)
    ));
    db.set_clock(instant(LATE_SAME_EVENING));
    undo(&db, MANAGER, STAFF).unwrap();
    assert!(users::sign_in(&db, STAFF).is_ok());
}

#[test]
fn undoing_a_user_who_is_not_deactivated_is_refused() {
    let db = staffed_db();
    let outcome = undo(&db, MANAGER, STAFF);
    assert_access_error(outcome, |refusal| {
        matches!(refusal, AccessError::NotDeactivated)
    });
    deactivate(&db, MANAGER, STAFF).unwrap();
    undo(&db, MANAGER, STAFF).unwrap();
    let again = access::undo_deactivation(&db, &as_user(MANAGER, "again"), STAFF);
    assert_access_error(again, |refusal| {
        matches!(refusal, AccessError::NotDeactivated)
    });
}

#[test]
fn a_reactivated_user_can_be_deactivated_again_and_both_episodes_are_kept() {
    let db = staffed_db();
    deactivate(&db, MANAGER, STAFF).unwrap();
    reactivate(&db, MANAGER, STAFF).unwrap();
    access::deactivate_user(&db, &as_user(MANAGER, "second"), STAFF).unwrap();
    assert_eq!(deactivation_rows(&db), 2);
    assert_eq!(open_deactivations(&db), 1);
    assert!(matches!(
        users::sign_in(&db, STAFF),
        Err(SignInError::Deactivated)
    ));
}

#[test]
fn a_user_without_users_manage_cannot_undo_a_deactivation() {
    let db = staffed_db();
    insert_user_with_template(&db, SECOND_MANAGER, "Other Front Desk", "fd");
    deactivate(&db, MANAGER, STAFF).unwrap();
    let outcome = undo(&db, SECOND_MANAGER, STAFF);
    assert_forbidden(outcome, Permission::UsersManage);
    assert_eq!(open_deactivations(&db), 1);
}

#[test]
fn the_owner_lookup_for_the_admin_tool_skips_a_deactivated_owner() {
    let db = two_owner_db();
    assert_eq!(users::owner_user_id(&db).unwrap().as_deref(), Some(OWNER));
    deactivate(&db, OWNER, SECOND_OWNER).unwrap();
    assert_eq!(users::owner_user_id(&db).unwrap().as_deref(), Some(OWNER));
    let db = two_owner_db();
    deactivate(&db, SECOND_OWNER, OWNER).unwrap();
    assert_eq!(
        users::owner_user_id(&db).unwrap().as_deref(),
        Some(SECOND_OWNER)
    );
}

#[test]
fn reactivation_a_week_later_by_another_manager_restores_sign_in() {
    let mut db = staffed_db();
    insert_user_with_template(&db, SECOND_MANAGER, "Other Manager", "om");
    let dana = create_dana(&db);
    deactivate(&db, MANAGER, &dana).unwrap();
    assert!(matches!(
        credentials::verify_sign_in(&db, LOGIN, PASSWORD),
        Err(CredentialError::Refused)
    ));
    db.set_clock(instant(A_WEEK_LATER));
    let result =
        access::reactivate_user(&db, &as_user(SECOND_MANAGER, "week-later"), &dana).unwrap();
    assert_eq!(result, dana);
    assert!(credentials::verify_sign_in(&db, LOGIN, PASSWORD).is_ok());
    assert!(users::sign_in(&db, &dana).is_ok());
    assert_eq!(open_deactivations(&db), 0);
    let (reactivated_by, action): (String, String) = db
        .conn()
        .query_row(
            "SELECT user_deactivation.reactivated_by, audit_event.action \
             FROM user_deactivation \
             JOIN audit_event ON audit_event.command_id = user_deactivation.reactivation_command_id \
             WHERE user_deactivation.user_id = ?1 AND audit_event.outcome = 'success'",
            [&dana],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(reactivated_by, SECOND_MANAGER);
    assert_eq!(action, "reactivate_user");
}

#[test]
fn an_office_manager_cannot_reactivate_an_owner() {
    let db = two_owner_db();
    deactivate(&db, OWNER, SECOND_OWNER).unwrap();
    let outcome = reactivate(&db, MANAGER, SECOND_OWNER);
    assert_forbidden(outcome, Permission::SecurityAdmin);
    assert!(matches!(
        users::sign_in(&db, SECOND_OWNER),
        Err(SignInError::Deactivated)
    ));
    assert_eq!(open_deactivations(&db), 1);
}

#[test]
fn reactivation_is_refused_while_the_user_would_come_back_holding_an_unacknowledged_conflict() {
    let mut db = staffed_db();
    grant_override(&db, STAFF, Permission::MoneyReceive, OverrideEffect::Deny);
    assign(&db, MANAGER, STAFF, "om").unwrap();
    deactivate(&db, MANAGER, STAFF).unwrap();
    db.set_clock(instant(AFTER_RECEIPT_DENIAL_LAPSES));
    match reactivate(&db, MANAGER, STAFF) {
        Err(CommandError::Access(AccessError::UnacknowledgedConflicts(conflicts))) => {
            assert_eq!(conflicts, receipt_conflicts(STAFF));
        }
        other => panic!("expected UnacknowledgedConflicts, got {other:?}"),
    }
    assert_eq!(open_deactivations(&db), 1);
    for conflict in receipt_conflicts(STAFF) {
        access::acknowledge_conflict(
            &db,
            &as_user(OWNER, conflict.controls.as_str()),
            &ConflictAcknowledgement {
                user_id: STAFF,
                collects: conflict.collects,
                controls: conflict.controls,
                reason: "two-person count at close every evening",
            },
        )
        .unwrap();
    }
    access::reactivate_user(&db, &as_user(MANAGER, "after-acknowledging"), STAFF).unwrap();
    assert!(users::sign_in(&db, STAFF).is_ok());
    assert_eq!(open_deactivations(&db), 0);
}

#[test]
fn two_deactivation_episodes_both_stay_closed_after_reactivation_on_later_days() {
    let mut db = staffed_db();
    deactivate(&db, MANAGER, STAFF).unwrap();
    db.set_clock(instant(A_WEEK_LATER));
    access::reactivate_user(&db, &as_user(MANAGER, "first-return"), STAFF).unwrap();
    access::deactivate_user(&db, &as_user(MANAGER, "second-leave"), STAFF).unwrap();
    db.set_clock(instant(TWO_WEEKS_LATER));
    access::reactivate_user(&db, &as_user(MANAGER, "second-return"), STAFF).unwrap();
    assert_eq!(deactivation_rows(&db), 2);
    assert_eq!(open_deactivations(&db), 0);
    assert!(users::sign_in(&db, STAFF).is_ok());
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(DISTINCT reactivation_command_id) FROM user_deactivation"
        ),
        2
    );
    assert_eq!(audit_rows(&db, "reactivate_user", "success"), 2);
    assert_eq!(audit_rows(&db, "undo_deactivation", "success"), 0);
}

#[test]
fn reactivating_a_user_who_is_not_deactivated_is_refused() {
    let db = staffed_db();
    let outcome = reactivate(&db, MANAGER, STAFF);
    assert_access_error(outcome, |refusal| {
        matches!(refusal, AccessError::NotDeactivated)
    });
    deactivate(&db, MANAGER, STAFF).unwrap();
    reactivate(&db, MANAGER, STAFF).unwrap();
    let again = access::reactivate_user(&db, &as_user(MANAGER, "again"), STAFF);
    assert_access_error(again, |refusal| {
        matches!(refusal, AccessError::NotDeactivated)
    });
    assert_eq!(open_deactivations(&db), 0);
}

#[test]
fn a_user_without_users_manage_cannot_reactivate_a_user() {
    let db = staffed_db();
    insert_user_with_template(&db, SECOND_MANAGER, "Other Front Desk", "fd");
    deactivate(&db, MANAGER, STAFF).unwrap();
    let outcome = reactivate(&db, SECOND_MANAGER, STAFF);
    assert_forbidden(outcome, Permission::UsersManage);
    assert_eq!(open_deactivations(&db), 1);
}

fn specified_deactivation(
    state: DeactivationState,
    event: DeactivationEvent,
    ctx: &DeactivationCtx,
) -> Result<DeactivationState, DeactivationRefusal> {
    use DeactivationEvent::*;
    use DeactivationRefusal::*;
    use DeactivationState::*;
    match (state, event) {
        (Active, Deactivate) => Ok(Deactivated),
        (Active, Undo | Reactivate) => Err(NotDeactivated),
        (Deactivated, Deactivate) => Err(AlreadyDeactivated),
        (Deactivated, Reactivate) => Ok(Active),
        (Deactivated, Undo) if !ctx.actor_is_deactivator => Err(NotTheDeactivator),
        (Deactivated, Undo) if !ctx.on_deactivation_practice_day => Err(DeactivationNotToday),
        (Deactivated, Undo) => Ok(Active),
    }
}

fn deactivation_contexts() -> [DeactivationCtx; 4] {
    [
        DeactivationCtx {
            actor_is_deactivator: false,
            on_deactivation_practice_day: false,
        },
        DeactivationCtx {
            actor_is_deactivator: false,
            on_deactivation_practice_day: true,
        },
        DeactivationCtx {
            actor_is_deactivator: true,
            on_deactivation_practice_day: false,
        },
        DeactivationCtx {
            actor_is_deactivator: true,
            on_deactivation_practice_day: true,
        },
    ]
}

#[test]
fn every_deactivation_state_and_event_follows_the_lifecycle_table() {
    use DeactivationEvent::*;
    use DeactivationRefusal::*;
    use DeactivationState::*;
    let ignored = DeactivationCtx::IGNORED;
    let stranger = DeactivationCtx {
        actor_is_deactivator: false,
        on_deactivation_practice_day: true,
    };
    let later = DeactivationCtx {
        actor_is_deactivator: true,
        on_deactivation_practice_day: false,
    };
    let same_day = DeactivationCtx {
        actor_is_deactivator: true,
        on_deactivation_practice_day: true,
    };
    assert_eq!(
        deactivation::transition(Active, Deactivate, &ignored),
        Ok(Deactivated)
    );
    assert_eq!(
        deactivation::transition(Active, Undo, &same_day),
        Err(NotDeactivated)
    );
    assert_eq!(
        deactivation::transition(Active, Reactivate, &same_day),
        Err(NotDeactivated)
    );
    assert_eq!(
        deactivation::transition(Deactivated, Deactivate, &ignored),
        Err(AlreadyDeactivated)
    );
    assert_eq!(
        deactivation::transition(Deactivated, Reactivate, &stranger),
        Ok(Active)
    );
    assert_eq!(
        deactivation::transition(Deactivated, Undo, &stranger),
        Err(NotTheDeactivator)
    );
    assert_eq!(
        deactivation::transition(Deactivated, Undo, &later),
        Err(DeactivationNotToday)
    );
    assert_eq!(
        deactivation::transition(Deactivated, Undo, &same_day),
        Ok(Active)
    );
    assert_eq!(
        DeactivationState::ALL.map(DeactivationState::as_str),
        ["active", "deactivated"]
    );
    assert_eq!(DeactivationClosure::Undo.as_str(), "undo");
    assert_eq!(DeactivationClosure::Reactivate.as_str(), "reactivate");
    let mut seen = 0;
    for state in DeactivationState::ALL {
        for event in DeactivationEvent::ALL {
            for ctx in deactivation_contexts() {
                assert_eq!(
                    deactivation::transition(state, event, &ctx),
                    specified_deactivation(state, event, &ctx),
                    "{state:?} {event:?} {ctx:?}"
                );
                seen += 1;
            }
        }
    }
    assert_eq!(
        seen,
        DeactivationState::ALL.len() * DeactivationEvent::ALL.len() * deactivation_contexts().len()
    );
    assert_eq!(seen, 24);
}

#[test]
fn an_action_is_allowed_exactly_when_the_deactivation_transition_succeeds() {
    let mut seen = 0;
    for state in DeactivationState::ALL {
        for ctx in deactivation_contexts() {
            let allowed = deactivation::allowed_actions(state, &ctx);
            for event in DeactivationEvent::ALL {
                assert_eq!(
                    allowed.contains(&event),
                    deactivation::transition(state, event, &ctx).is_ok(),
                    "{state:?} {event:?} {ctx:?}"
                );
                seen += 1;
            }
        }
    }
    assert_eq!(seen, 24);
}

#[test]
fn deactivation_state_on_the_user_matches_a_replay_of_the_episodes() {
    let db = staffed_db();
    let matches = |db: &Db| {
        let stored = deactivation::stored_state(db, STAFF).unwrap();
        let events = deactivation::events_of(&deactivation::episodes(db, STAFF).unwrap());
        assert_eq!(deactivation::replay(&events).unwrap(), stored);
        stored
    };
    assert_eq!(matches(&db), DeactivationState::Active);
    access::deactivate_user(&db, &as_user(MANAGER, "off"), STAFF).unwrap();
    assert_eq!(matches(&db), DeactivationState::Deactivated);
    access::undo_deactivation(&db, &as_user(MANAGER, "undo"), STAFF).unwrap();
    assert_eq!(matches(&db), DeactivationState::Active);
    access::deactivate_user(&db, &as_user(MANAGER, "off-again"), STAFF).unwrap();
    access::reactivate_user(&db, &as_user(OWNER, "on"), STAFF).unwrap();
    assert_eq!(matches(&db), DeactivationState::Active);
    let closures: Vec<Option<DeactivationClosure>> = deactivation::episodes(&db, STAFF)
        .unwrap()
        .into_iter()
        .map(|episode| episode.closure)
        .collect();
    assert_eq!(
        closures,
        vec![
            Some(DeactivationClosure::Undo),
            Some(DeactivationClosure::Reactivate)
        ]
    );
}

#[test]
fn the_schema_check_lists_every_deactivation_state() {
    let db = staffed_db();
    let sql: String = db
        .conn()
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'user'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    for state in DeactivationState::ALL {
        assert!(sql.contains(&format!("'{}'", state.as_str())), "{sql}");
    }
}

#[test]
fn the_user_row_rejects_a_deactivation_state_outside_the_lifecycle() {
    let db = staffed_db();
    let rejected = db.conn().execute(
        "UPDATE user SET deactivation_state = 'closed' WHERE id = ?1",
        [STAFF],
    );
    assert!(matches!(
        rejected.unwrap_err().sqlite_error_code(),
        Some(rusqlite::ErrorCode::ConstraintViolation)
    ));
}

#[test]
fn an_episode_cannot_close_without_recording_undo_or_reactivate() {
    let db = staffed_db();
    deactivate(&db, MANAGER, STAFF).unwrap();
    let reversed = db.conn().execute(
        "UPDATE user_deactivation SET closed_by = 'reverse' WHERE user_id = ?1",
        [STAFF],
    );
    assert!(matches!(
        reversed.unwrap_err().sqlite_error_code(),
        Some(rusqlite::ErrorCode::ConstraintViolation)
    ));
    let command_id: String = db
        .conn()
        .query_row(
            "SELECT command_id FROM user_deactivation WHERE user_id = ?1",
            [STAFF],
            |row| row.get(0),
        )
        .unwrap();
    let half_closed = db.conn().execute(
        "UPDATE user_deactivation \
         SET reactivated_at = deactivated_at, reactivated_by = ?1, reactivation_command_id = ?2 \
         WHERE user_id = ?3",
        rusqlite::params![MANAGER, command_id, STAFF],
    );
    assert!(matches!(
        half_closed.unwrap_err().sqlite_error_code(),
        Some(rusqlite::ErrorCode::ConstraintViolation)
    ));
    assert_eq!(open_deactivations(&db), 1);
}

#[test]
fn a_deactivation_whose_stored_state_disagrees_with_its_episodes_is_refused_as_a_database_error() {
    let db = staffed_db();
    deactivate(&db, MANAGER, STAFF).unwrap();
    db.conn()
        .execute(
            "UPDATE user SET deactivation_state = 'active' WHERE id = ?1",
            [STAFF],
        )
        .unwrap();
    let outcome = access::reactivate_user(&db, &as_user(MANAGER, "return"), STAFF);
    assert!(
        matches!(outcome, Err(CommandError::Database(_))),
        "{outcome:?}"
    );
    assert_eq!(open_deactivations(&db), 1);
}

#[test]
fn deactivation_episodes_have_ulids_and_replay_in_entry_order() {
    let db = staffed_db();
    access::deactivate_user(&db, &as_user(MANAGER, "first"), STAFF).unwrap();
    access::undo_deactivation(&db, &as_user(MANAGER, "undo-first"), STAFF).unwrap();
    access::deactivate_user(&db, &as_user(MANAGER, "second"), STAFF).unwrap();
    access::reactivate_user(&db, &as_user(OWNER, "restore-second"), STAFF).unwrap();
    let ids: Vec<String> = db
        .conn()
        .prepare("SELECT CAST(id AS TEXT) FROM user_deactivation ORDER BY position")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        ids.iter().map(String::len).collect::<Vec<_>>(),
        vec![26, 26]
    );
    assert!(ids[0] > ids[1]);
    assert_eq!(
        deactivation::events_of(&deactivation::episodes(&db, STAFF).unwrap()),
        vec![
            DeactivationEvent::Deactivate,
            DeactivationEvent::Undo,
            DeactivationEvent::Deactivate,
            DeactivationEvent::Reactivate
        ]
    );
}

#[test]
fn an_unknown_user_ulid_cannot_be_used_to_undo_a_deactivation() {
    let db = staffed_db();
    assert_access_error(undo(&db, MANAGER, UNKNOWN), |failure| {
        matches!(failure, AccessError::UnknownUser)
    });
    assert_eq!(deactivation_rows(&db), 0);
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AuditRow {
    id: String,
    position: i64,
    occurred_at: String,
    user_id: String,
    action: String,
    target_table: String,
    target_id: String,
    patient_id: Option<String>,
    command_id: Option<String>,
    outcome: String,
    permission: Option<String>,
}

fn audit_table(db: &Db) -> Vec<AuditRow> {
    db.conn()
        .prepare(
            "SELECT id, position, occurred_at, user_id, action, target_table, target_id, \
             patient_id, command_id, outcome, permission FROM audit_event ORDER BY position",
        )
        .unwrap()
        .query_map([], |row| {
            Ok(AuditRow {
                id: row.get(0)?,
                position: row.get(1)?,
                occurred_at: row.get(2)?,
                user_id: row.get(3)?,
                action: row.get(4)?,
                target_table: row.get(5)?,
                target_id: row.get(6)?,
                patient_id: row.get(7)?,
                command_id: row.get(8)?,
                outcome: row.get(9)?,
                permission: row.get(10)?,
            })
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn deactivating_a_user_leaves_every_audit_row_they_wrote_unchanged() {
    let db = staffed_db();
    let dana = create_dana(&db);
    credentials::verify_sign_in(&db, LOGIN, PASSWORD).unwrap();
    assert_forbidden(deactivate(&db, &dana, STAFF), Permission::UsersManage);
    let before = audit_table(&db);
    let written: Vec<AuditRow> = before
        .iter()
        .filter(|row| row.user_id == dana)
        .cloned()
        .collect();
    assert_eq!(
        written
            .iter()
            .map(|row| row.outcome.as_str())
            .collect::<Vec<_>>(),
        ["success", "denied"]
    );
    deactivate(&db, MANAGER, &dana).unwrap();
    let after = audit_table(&db);
    let still: Vec<AuditRow> = after
        .iter()
        .filter(|row| row.user_id == dana)
        .cloned()
        .collect();
    assert_eq!(still, written);
    let added: Vec<&AuditRow> = after
        .iter()
        .filter(|row| before.iter().all(|earlier| earlier.id != row.id))
        .collect();
    assert_eq!(added.len(), 1);
    assert_eq!(added[0].user_id, MANAGER);
    assert_eq!(added[0].action, "deactivate_user");
    assert_eq!(added[0].target_table, "user");
    assert_eq!(added[0].target_id, dana);
    assert_eq!(added[0].outcome, "success");
    assert_eq!(added[0].permission, None);
    let kept: Vec<&AuditRow> = after
        .iter()
        .filter(|row| before.iter().any(|earlier| earlier.id == row.id))
        .collect();
    assert_eq!(kept, before.iter().collect::<Vec<_>>());
}

#[derive(Clone, Copy, Debug)]
enum ListedTarget {
    SelfUser,
    FrontDeskActive,
    DeactivatedTodayByReader,
    DeactivatedTodayBySomeoneElse,
    DeactivatedYesterdayByReader,
    AnOwner,
    SoleSecurityAdmin,
    DeactivatedTodayByReaderWithUnacknowledgedConflicts,
}

const LISTED_TARGETS: [ListedTarget; 8] = [
    ListedTarget::SelfUser,
    ListedTarget::FrontDeskActive,
    ListedTarget::DeactivatedTodayByReader,
    ListedTarget::DeactivatedTodayBySomeoneElse,
    ListedTarget::DeactivatedYesterdayByReader,
    ListedTarget::AnOwner,
    ListedTarget::SoleSecurityAdmin,
    ListedTarget::DeactivatedTodayByReaderWithUnacknowledgedConflicts,
];

fn expected_actions(owner_reads: bool, target: ListedTarget) -> Vec<DeactivationEvent> {
    use DeactivationEvent::*;
    match target {
        ListedTarget::SelfUser | ListedTarget::SoleSecurityAdmin => vec![],
        ListedTarget::FrontDeskActive => vec![Deactivate],
        ListedTarget::DeactivatedTodayByReader => vec![Undo, Reactivate],
        ListedTarget::DeactivatedTodayBySomeoneElse
        | ListedTarget::DeactivatedYesterdayByReader => {
            vec![Reactivate]
        }
        ListedTarget::AnOwner => {
            if owner_reads {
                vec![Deactivate]
            } else {
                vec![]
            }
        }
        ListedTarget::DeactivatedTodayByReaderWithUnacknowledgedConflicts => vec![],
    }
}

fn cell(owner_reads: bool, target: ListedTarget) -> (Db, &'static str, String) {
    let reader = if owner_reads { OWNER } else { MANAGER };
    let mut db = match target {
        ListedTarget::AnOwner => two_owner_db(),
        ListedTarget::SelfUser if owner_reads => two_owner_db(),
        _ => staffed_db(),
    };
    let user_id = match target {
        ListedTarget::SelfUser => reader.to_string(),
        ListedTarget::AnOwner => SECOND_OWNER.to_string(),
        ListedTarget::SoleSecurityAdmin => OWNER.to_string(),
        _ => STAFF.to_string(),
    };
    match target {
        ListedTarget::DeactivatedTodayByReader => {
            deactivate(&db, reader, &user_id).unwrap();
        }
        ListedTarget::DeactivatedTodayBySomeoneElse => {
            let other = if owner_reads { MANAGER } else { OWNER };
            deactivate(&db, other, &user_id).unwrap();
        }
        ListedTarget::DeactivatedYesterdayByReader => {
            deactivate(&db, reader, &user_id).unwrap();
            db.set_clock(instant(NEXT_MORNING));
        }
        ListedTarget::DeactivatedTodayByReaderWithUnacknowledgedConflicts => {
            grant_override(
                &db,
                &user_id,
                Permission::MoneyReceive,
                OverrideEffect::Deny,
            );
            assign(&db, MANAGER, &user_id, "om").unwrap();
            db.set_clock(instant(BEFORE_RECEIPT_DENIAL_LAPSES));
            deactivate(&db, reader, &user_id).unwrap();
            db.set_clock(instant(AFTER_RECEIPT_DENIAL_LAPSES));
        }
        _ => {}
    }
    (db, reader, user_id)
}

struct Probe(bool);

impl From<rusqlite::Error> for Probe {
    fn from(failure: rusqlite::Error) -> Self {
        panic!("listing probe hit the database: {failure}");
    }
}

fn command_accepts(db: &Db, reader: &str, user_id: &str, event: DeactivationEvent) -> bool {
    let key = match event {
        DeactivationEvent::Deactivate => format!("probe-deactivate-{user_id}"),
        DeactivationEvent::Undo => format!("probe-undo-{user_id}"),
        DeactivationEvent::Reactivate => format!("probe-reactivate-{user_id}"),
    };
    let outcome = db.in_transaction(|db| {
        let request = as_user(reader, &key);
        let result = match event {
            DeactivationEvent::Deactivate => access::deactivate_user(db, &request, user_id),
            DeactivationEvent::Undo => access::undo_deactivation(db, &request, user_id),
            DeactivationEvent::Reactivate => access::reactivate_user(db, &request, user_id),
        };
        Err::<(), Probe>(Probe(result.is_ok()))
    });
    match outcome {
        Err(Probe(accepted)) => accepted,
        Ok(()) => panic!("the probe committed"),
    }
}

#[test]
fn the_user_list_offers_each_user_exactly_the_actions_the_commands_accept() {
    for owner_reads in [true, false] {
        for target in LISTED_TARGETS {
            let (db, reader, user_id) = cell(owner_reads, target);
            if matches!(
                target,
                ListedTarget::DeactivatedTodayByReaderWithUnacknowledgedConflicts
            ) {
                for (name, run) in [
                    (
                        "undo",
                        access::undo_deactivation
                            as fn(&Db, &CommandRequest, &str) -> Result<String, CommandError>,
                    ),
                    ("reactivate", access::reactivate_user),
                ] {
                    let key = format!("conflict-{name}-{user_id}");
                    let outcome = run(&db, &as_user(reader, &key), &user_id);
                    match outcome {
                        Err(CommandError::Access(AccessError::UnacknowledgedConflicts(
                            conflicts,
                        ))) => {
                            assert_eq!(conflicts, receipt_conflicts(&user_id), "{name}");
                        }
                        other => panic!("{name} owner_reads={owner_reads}: {other:?}"),
                    }
                }
            }
            let listed = access::list_users(&db, &Reader { user_id: reader }).unwrap();
            assert!(listed.iter().all(|user| user.id != SYSTEM_USER_ID));
            let row = listed
                .iter()
                .find(|user| user.id == user_id)
                .unwrap_or_else(|| panic!("missing {user_id} for {owner_reads} {target:?}"));
            let expected = expected_actions(owner_reads, target);
            assert_eq!(
                row.allowed_actions, expected,
                "owner_reads={owner_reads} {target:?}"
            );
            let state = if matches!(
                target,
                ListedTarget::DeactivatedTodayByReader
                    | ListedTarget::DeactivatedTodayBySomeoneElse
                    | ListedTarget::DeactivatedYesterdayByReader
                    | ListedTarget::DeactivatedTodayByReaderWithUnacknowledgedConflicts
            ) {
                DeactivationState::Deactivated
            } else {
                DeactivationState::Active
            };
            assert_eq!(row.state, state, "owner_reads={owner_reads} {target:?}");
            let accepted: Vec<DeactivationEvent> = DeactivationEvent::ALL
                .into_iter()
                .filter(|event| command_accepts(&db, reader, &user_id, *event))
                .collect();
            assert_eq!(
                row.allowed_actions, accepted,
                "owner_reads={owner_reads} {target:?} list {:?} commands {accepted:?}",
                row.allowed_actions
            );
            if !owner_reads && matches!(target, ListedTarget::FrontDeskActive) {
                assert_eq!(
                    listed
                        .iter()
                        .map(|user| user.id.as_str())
                        .collect::<Vec<_>>(),
                    [STAFF, MANAGER, OWNER]
                );
            }
        }
    }
}

#[test]
fn listing_users_orders_by_name_then_id_and_leaves_out_the_system_user() {
    let db = staffed_db();
    let early = "01JA0000000000000000000070";
    let late = "01JA0000000000000000000090";
    insert_user_with_template(&db, late, "Alex", "fd");
    insert_user_with_template(&db, early, "Alex", "fd");
    db.conn()
        .execute("UPDATE user SET login = 'alex' WHERE id = ?1", [early])
        .unwrap();
    let listed = access::list_users(&db, &Reader { user_id: OWNER }).unwrap();
    assert_eq!(
        listed
            .iter()
            .map(|user| user.id.as_str())
            .collect::<Vec<_>>(),
        [early, late, STAFF, MANAGER, OWNER]
    );
    assert!(listed.iter().all(|user| user.id != SYSTEM_USER_ID));
    assert_eq!(listed[0].name, "Alex");
    assert_eq!(listed[0].login.as_deref(), Some("alex"));
    assert_eq!(listed[1].name, "Alex");
    assert_eq!(listed[1].login, None);
    assert_eq!(listed[0].state, DeactivationState::Active);
}

#[test]
fn listing_users_without_users_manage_is_forbidden_and_audited_as_denied() {
    let db = staffed_db();
    let outcome = access::list_users(&db, &Reader { user_id: STAFF });
    assert_forbidden(outcome, Permission::UsersManage);
    let denied: (String, String, String, Option<String>, String) = db
        .conn()
        .query_row(
            "SELECT action, target_table, target_id, patient_id, permission FROM audit_event \
             WHERE user_id = ?1 AND outcome = 'denied'",
            [STAFF],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(
        denied,
        (
            "list_users".to_string(),
            "query".to_string(),
            "list_users".to_string(),
            None,
            "users.manage".to_string()
        )
    );
    assert_eq!(audit_rows(&db, "list_users", "success"), 0);
    assert_eq!(audit_rows(&db, "list_users", "denied"), 1);
}
