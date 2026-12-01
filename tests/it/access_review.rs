use crate::common::*;
use chrono::{DateTime, Duration, FixedOffset, NaiveDateTime};
use prakari::access::{self, ConflictAcknowledgement, NewOverride, RoleAssignment, RoleDiff};
use prakari::access_review::{
    self, AdjustmentKind, AdjustmentReviewLine, ChartOpen, ChartOpenWindow,
    DeactivatedSecurityAdmin, DenialWindow, ReviewMonth,
};
use prakari::breakglass::{self, NewBreakglassUse, ReviewOutcome, UseReview};
use prakari::chart_state;
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::dates::instant_text;
use prakari::db::{Clock, Db};
use prakari::journal::{self, NewEntry, NewLine};
use prakari::patients::{self, NewPerson, PersonQuery};
use prakari::permissions::{OverrideEffect, Permission, ROLE_TEMPLATES};

const OWNER: &str = "01JA0000000000000000000070";
const SECOND_OWNER: &str = "01JA0000000000000000000071";
const DENIED_OWNER: &str = "01JA0000000000000000000072";
const GRANTED_ADMIN: &str = "01JA0000000000000000000073";
const FRONT_DESK: &str = "01JA0000000000000000000074";
const DENTIST: &str = "01JA0000000000000000000075";
const BILLER: &str = "01JA0000000000000000000076";
const MANAGER: &str = "01JA0000000000000000000077";
const HYGIENIST: &str = "01JA0000000000000000000078";
const SECOND_HYGIENIST: &str = "01JA0000000000000000000079";
const DUAL_ROLE: &str = "01JA000000000000000000007A";
const ASSISTANT: &str = "01JA000000000000000000007B";
const AUDITED: &str = "01JA000000000000000000007C";
const AUDITED_ROLE: &str = "audited-role";
const NOW: &str = "2026-11-04T02:00:00Z";
const REASON: &str = "covering the dentist this week";
const NOTE: &str = "patient called about tomorrow's visit";

fn now() -> DateTime<FixedOffset> {
    DateTime::parse_from_rfc3339(NOW).unwrap()
}

fn days_ago(days: i64) -> Clock {
    Clock::Fixed(now() - Duration::days(days))
}

fn hours_ago(hours: i64) -> Clock {
    Clock::Fixed(now() - Duration::hours(hours))
}

fn naive_days_ago(days: i64) -> NaiveDateTime {
    (now() - Duration::days(days)).naive_utc()
}

fn today() -> Clock {
    Clock::Fixed(now())
}

fn as_user<'a>(user_id: &'a str, key: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id,
        idempotency_key: key,
        request_hash: "hash",
    }
}

fn reader(user_id: &str) -> Reader<'_> {
    Reader { user_id }
}

fn staffed_books() -> Books {
    let books = books();
    insert_user_with_template(&books.db, OWNER, "Owner", "own");
    books
}

fn add_user(books: &Books, user_id: &str, template_key: &str) {
    insert_user_with_template(&books.db, user_id, user_id, template_key);
}

fn override_for(
    books: &Books,
    key: &str,
    user_id: &str,
    permission: Permission,
    effect: OverrideEffect,
    permanent_reason: Option<&str>,
) -> String {
    access::add_override(
        &books.db,
        &as_user(OWNER, key),
        &NewOverride {
            user_id,
            permission,
            effect,
            reason: REASON,
            permanent_reason,
        },
    )
    .unwrap()
}

fn grant(books: &Books, key: &str, user_id: &str, permission: Permission) -> String {
    override_for(books, key, user_id, permission, OverrideEffect::Grant, None)
}

fn role_of(books: &Books, template_key: &str) -> String {
    template_role(&books.db, template_key)
}

fn insert_audit(
    db: &Db,
    user_id: &str,
    action: &str,
    outcome: &str,
    permission: Option<Permission>,
    at: NaiveDateTime,
) {
    execute(
        db,
        "INSERT INTO audit_event \
         (id, position, occurred_at, user_id, action, target_table, target_id, outcome, permission) \
         VALUES (?6, (SELECT COALESCE(MAX(position), 0) + 1 FROM audit_event), ?1, ?2, ?3, 'command', 'fixture', ?4, ?5)",
        rusqlite::params![
            instant_text(at),
            user_id,
            action,
            outcome,
            permission.map(Permission::as_str),
            prakari::ids::new_ulid(db).unwrap()
        ],
    );
}

fn audited_user(books: &Books, permissions: &[Permission]) {
    insert_user(&books.db, AUDITED, "Audited");
    create_role(&books.db, AUDITED_ROLE, "Audited", permissions);
    assign_role(&books.db, AUDITED, AUDITED_ROLE, None);
}

fn unused_for(books: &Books, user_id: &str) -> Vec<Permission> {
    access_review::unused_permissions(
        &books.db,
        &reader(OWNER),
        access_review::UNUSED_PERMISSION_DAYS,
    )
    .unwrap()
    .into_iter()
    .filter(|found| found.user_id == user_id)
    .map(|found| found.permission)
    .collect()
}

fn assert_forbidden<T: std::fmt::Debug>(outcome: Result<T, CommandError>) {
    match outcome {
        Err(CommandError::Forbidden { permission }) => {
            assert_eq!(permission, Permission::SecurityAuditView)
        }
        other => panic!("expected Forbidden SecurityAuditView, got {other:?}"),
    }
}

fn deactivate_as_owner(books: &Books, user_id: &str) {
    access::deactivate_user(&books.db, &as_user(OWNER, user_id), user_id).unwrap();
}

fn reactivate_as_owner(books: &Books, user_id: &str) {
    access::reactivate_user(&books.db, &as_user(OWNER, user_id), user_id).unwrap();
}

fn end_users_only_role(books: &Books, user_id: &str) {
    let assignment_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM user_role WHERE user_id = ?1 ORDER BY id",
            [user_id],
            |row| row.get(0),
        )
        .unwrap();
    access::end_role(&books.db, &as_user(OWNER, "end-role"), &assignment_id).unwrap();
}

fn deactivated_admins(books: &Books) -> Vec<DeactivatedSecurityAdmin> {
    access_review::deactivated_security_admin_holders(&books.db, &reader(OWNER)).unwrap()
}

fn deactivated_admin_ids(books: &Books) -> Vec<String> {
    deactivated_admins(books)
        .into_iter()
        .map(|holder| holder.user_id)
        .collect()
}

#[test]
fn security_admin_holders_list_every_human_user_who_passes_the_check() {
    let books = staffed_books();
    add_user(&books, SECOND_OWNER, "own");
    add_user(&books, DENIED_OWNER, "own");
    add_user(&books, GRANTED_ADMIN, "dds");
    add_user(&books, DENTIST, "dds");
    grant(&books, "grant", GRANTED_ADMIN, Permission::SecurityAdmin);
    override_for(
        &books,
        "deny",
        DENIED_OWNER,
        Permission::SecurityAdmin,
        OverrideEffect::Deny,
        None,
    );
    let holders = access_review::security_admin_holders(&books.db, &reader(OWNER)).unwrap();
    assert_eq!(holders.user_ids, vec![OWNER, SECOND_OWNER, GRANTED_ADMIN]);
}

#[test]
fn security_admin_holders_are_flagged_only_when_there_are_more_than_two() {
    let books = staffed_books();
    let flagged = |books: &Books| {
        access_review::security_admin_holders(&books.db, &reader(OWNER))
            .unwrap()
            .more_than_two
    };
    assert!(!flagged(&books));
    add_user(&books, SECOND_OWNER, "own");
    assert!(!flagged(&books));
    add_user(&books, DENIED_OWNER, "own");
    assert!(flagged(&books));
}

#[test]
fn a_deactivated_owner_is_listed_with_the_roles_that_grant_security_admin() {
    let books = staffed_books();
    insert_user_with_template(&books.db, SECOND_OWNER, "Pat Owner", "own");
    deactivate_as_owner(&books, SECOND_OWNER);
    assert_eq!(
        deactivated_admins(&books),
        vec![DeactivatedSecurityAdmin {
            user_id: SECOND_OWNER.to_string(),
            name: "Pat Owner".to_string(),
            role_names: vec!["Owner".to_string()],
            deactivated_at: books.db.now_utc(),
            deactivated_by: OWNER.to_string(),
        }]
    );
}

#[test]
fn a_reactivated_owner_is_not_listed_as_a_deactivated_security_admin() {
    let books = staffed_books();
    add_user(&books, SECOND_OWNER, "own");
    add_user(&books, DENIED_OWNER, "own");
    deactivate_as_owner(&books, SECOND_OWNER);
    deactivate_as_owner(&books, DENIED_OWNER);
    reactivate_as_owner(&books, SECOND_OWNER);
    assert_eq!(deactivated_admin_ids(&books), vec![DENIED_OWNER]);
}

#[test]
fn a_deactivated_user_without_security_admin_is_not_listed() {
    let books = staffed_books();
    add_user(&books, SECOND_OWNER, "own");
    add_user(&books, FRONT_DESK, "fd");
    deactivate_as_owner(&books, SECOND_OWNER);
    deactivate_as_owner(&books, FRONT_DESK);
    assert_eq!(deactivated_admin_ids(&books), vec![SECOND_OWNER]);
}

#[test]
fn a_deactivated_user_whose_security_admin_assignment_has_ended_is_not_listed() {
    let books = staffed_books();
    add_user(&books, SECOND_OWNER, "own");
    add_user(&books, DENIED_OWNER, "own");
    deactivate_as_owner(&books, SECOND_OWNER);
    end_users_only_role(&books, SECOND_OWNER);
    deactivate_as_owner(&books, DENIED_OWNER);
    assert_eq!(deactivated_admin_ids(&books), vec![DENIED_OWNER]);
}

#[test]
fn a_deactivated_owner_denied_security_admin_is_not_listed() {
    let books = staffed_books();
    add_user(&books, SECOND_OWNER, "own");
    add_user(&books, DENIED_OWNER, "own");
    override_for(
        &books,
        "deny-admin",
        SECOND_OWNER,
        Permission::SecurityAdmin,
        OverrideEffect::Deny,
        None,
    );
    deactivate_as_owner(&books, SECOND_OWNER);
    deactivate_as_owner(&books, DENIED_OWNER);
    assert_eq!(deactivated_admin_ids(&books), vec![DENIED_OWNER]);
}

#[test]
fn an_office_scoped_security_admin_assignment_does_not_list_a_deactivated_user() {
    let books = staffed_books();
    add_user(&books, SECOND_OWNER, "own");
    insert_user(&books.db, GRANTED_ADMIN, "Office Admin");
    create_role(
        &books.db,
        "office-admin",
        "Office Admin",
        &[Permission::SecurityAdmin],
    );
    assign_role(
        &books.db,
        GRANTED_ADMIN,
        "office-admin",
        Some(PRAKARI_OFFICE),
    );
    deactivate_as_owner(&books, SECOND_OWNER);
    deactivate_as_owner(&books, GRANTED_ADMIN);
    assert_eq!(deactivated_admin_ids(&books), vec![SECOND_OWNER]);
}

#[test]
fn a_deactivated_user_who_holds_security_admin_only_by_override_is_not_listed() {
    let books = staffed_books();
    add_user(&books, SECOND_OWNER, "own");
    add_user(&books, FRONT_DESK, "fd");
    grant(&books, "grant-admin", FRONT_DESK, Permission::SecurityAdmin);
    deactivate_as_owner(&books, SECOND_OWNER);
    deactivate_as_owner(&books, FRONT_DESK);
    assert_eq!(deactivated_admin_ids(&books), vec![SECOND_OWNER]);
}

#[test]
fn a_deactivated_user_lists_every_current_role_granting_security_admin() {
    let books = staffed_books();
    add_user(&books, SECOND_OWNER, "own");
    create_role(
        &books.db,
        "backup-admin",
        "Backup Admin",
        &[Permission::SecurityAdmin],
    );
    assign_role(&books.db, SECOND_OWNER, "backup-admin", None);
    deactivate_as_owner(&books, SECOND_OWNER);
    assert_eq!(
        deactivated_admins(&books)
            .into_iter()
            .map(|holder| holder.role_names)
            .collect::<Vec<_>>(),
        vec![vec!["Backup Admin".to_string(), "Owner".to_string()]]
    );
}

#[test]
fn deactivated_security_admin_holders_is_audited_like_the_other_access_review_reads() {
    let books = staffed_books();
    add_user(&books, FRONT_DESK, "fd");
    assert_forbidden(access_review::deactivated_security_admin_holders(
        &books.db,
        &reader(FRONT_DESK),
    ));
    assert_eq!(
        audit_rows(&books.db, FRONT_DESK, "deactivated_security_admin_holders"),
        vec![(
            "denied".to_string(),
            "query".to_string(),
            Some("security.audit_view".to_string())
        )]
    );
    access_review::deactivated_security_admin_holders(&books.db, &reader(OWNER)).unwrap();
    assert_eq!(
        audit_rows(&books.db, OWNER, "deactivated_security_admin_holders"),
        vec![("success".to_string(), "query".to_string(), None)]
    );
}

#[test]
fn override_counts_list_each_users_unexpired_grants_and_nothing_else() {
    let mut books = staffed_books();
    add_user(&books, FRONT_DESK, "fd");
    add_user(&books, DENTIST, "dds");
    grant(&books, "record", FRONT_DESK, Permission::ChartRecord);
    override_for(
        &books,
        "permanent",
        FRONT_DESK,
        Permission::NoteView,
        OverrideEffect::Grant,
        Some("the front desk files the notes"),
    );
    override_for(
        &books,
        "deny",
        FRONT_DESK,
        Permission::MoneyCharge,
        OverrideEffect::Deny,
        None,
    );
    override_for(
        &books,
        "dentist-deny",
        DENTIST,
        Permission::NoteSign,
        OverrideEffect::Deny,
        None,
    );
    books.db.set_clock(days_ago(31));
    grant(&books, "expired", FRONT_DESK, Permission::PlanWrite);
    books.db.set_clock(today());
    let counts = access_review::override_counts(&books.db, &reader(OWNER)).unwrap();
    assert_eq!(
        counts
            .iter()
            .map(|count| (count.user_id.as_str(), count.grants))
            .collect::<Vec<_>>(),
        vec![(FRONT_DESK, 2)]
    );
}

#[test]
fn new_overrides_list_those_created_within_the_window_by_their_command_time() {
    let mut books = staffed_books();
    add_user(&books, FRONT_DESK, "fd");
    books.db.set_clock(days_ago(8));
    grant(&books, "eight", FRONT_DESK, Permission::PlanWrite);
    books.db.set_clock(days_ago(7));
    let seven = grant(&books, "seven", FRONT_DESK, Permission::NoteView);
    books.db.set_clock(days_ago(1));
    let one = grant(&books, "one", FRONT_DESK, Permission::ChartRecord);
    books.db.set_clock(today());
    let denial = override_for(
        &books,
        "deny",
        FRONT_DESK,
        Permission::MoneyCharge,
        OverrideEffect::Deny,
        None,
    );
    let listed =
        access_review::new_overrides(&books.db, &reader(OWNER), access_review::NEW_OVERRIDE_DAYS)
            .unwrap();
    assert_eq!(
        listed
            .iter()
            .map(|found| found.override_id.as_str())
            .collect::<Vec<_>>(),
        vec![seven.as_str(), one.as_str(), denial.as_str()]
    );
    let first = &listed[0];
    assert_eq!(first.user_id, FRONT_DESK);
    assert_eq!(first.permission, Permission::NoteView);
    assert_eq!(first.effect, OverrideEffect::Grant);
    assert!(!first.permanent);
    assert_eq!(first.granted_by, OWNER);
    assert_eq!(first.created_at, naive_days_ago(7));
    assert_eq!(listed[2].effect, OverrideEffect::Deny);
    let wider = access_review::new_overrides(&books.db, &reader(OWNER), 9).unwrap();
    assert_eq!(wider.len(), 4);
}

#[test]
fn a_permanent_override_is_marked_permanent_in_the_weekly_digest() {
    let books = staffed_books();
    add_user(&books, FRONT_DESK, "fd");
    override_for(
        &books,
        "permanent",
        FRONT_DESK,
        Permission::NoteView,
        OverrideEffect::Grant,
        Some("the front desk files the notes"),
    );
    let listed = access_review::new_overrides(&books.db, &reader(OWNER), 7).unwrap();
    assert_eq!(listed.len(), 1);
    assert!(listed[0].permanent);
}

#[test]
fn modified_roles_carry_the_diff_from_their_template_and_unmodified_roles_are_left_out() {
    let books = staffed_books();
    let front_desk = role_of(&books, "fd");
    let template = ROLE_TEMPLATES.iter().find(|t| t.key == "fd").unwrap();
    let mut edited: Vec<Permission> = template
        .permissions
        .iter()
        .copied()
        .filter(|permission| *permission != Permission::MoneyAdjust)
        .collect();
    edited.push(Permission::ChartView);
    access::edit_role(&books.db, &as_user(OWNER, "edit"), &front_desk, &edited).unwrap();
    let modified = access_review::modified_roles(&books.db, &reader(OWNER)).unwrap();
    assert_eq!(modified.len(), 1);
    assert_eq!(modified[0].role_id, front_desk);
    assert_eq!(modified[0].name, "Front desk");
    assert_eq!(
        modified[0].diff,
        Some(RoleDiff {
            template_key: "fd".to_string(),
            added: vec![Permission::ChartView],
            removed: vec![Permission::MoneyAdjust],
        })
    );
}

#[test]
fn a_modified_role_without_a_template_is_listed_with_no_diff() {
    let books = staffed_books();
    create_role(&books.db, "custom", "Custom", &[Permission::PatientView]);
    access::edit_role(
        &books.db,
        &as_user(OWNER, "edit"),
        "custom",
        &[Permission::PatientView, Permission::ScheduleView],
    )
    .unwrap();
    let modified = access_review::modified_roles(&books.db, &reader(OWNER)).unwrap();
    assert_eq!(modified.len(), 1);
    assert_eq!(modified[0].role_id, "custom");
    assert_eq!(modified[0].diff, None);
}

#[test]
fn acknowledged_conflicts_list_each_pair_with_its_reason_and_acknowledger() {
    let books = staffed_books();
    add_user(&books, SECOND_OWNER, "own");
    add_user(&books, MANAGER, "fd");
    add_user(&books, BILLER, "fd");
    access::acknowledge_conflict(
        &books.db,
        &as_user(OWNER, "first"),
        &ConflictAcknowledgement {
            user_id: MANAGER,
            collects: Permission::MoneyReceive,
            controls: Permission::MoneyDeposit,
            reason: "a one person back office",
        },
    )
    .unwrap();
    access::acknowledge_conflict(
        &books.db,
        &as_user(SECOND_OWNER, "second"),
        &ConflictAcknowledgement {
            user_id: MANAGER,
            collects: Permission::ClaimPostPayment,
            controls: Permission::MoneyClosePeriod,
            reason: "closes only after the owner signs",
        },
    )
    .unwrap();
    let listed = access_review::acknowledged_conflicts(&books.db, &reader(OWNER)).unwrap();
    assert_eq!(
        listed
            .iter()
            .map(|found| {
                (
                    found.user_id.as_str(),
                    found.collects,
                    found.controls,
                    found.reason.as_str(),
                    found.acknowledged_by.as_str(),
                )
            })
            .collect::<Vec<_>>(),
        vec![
            (
                MANAGER,
                Permission::MoneyReceive,
                Permission::MoneyDeposit,
                "a one person back office",
                OWNER
            ),
            (
                MANAGER,
                Permission::ClaimPostPayment,
                Permission::MoneyClosePeriod,
                "closes only after the owner signs",
                SECOND_OWNER
            ),
        ]
    );
}

#[test]
fn unused_permissions_list_what_a_user_holds_without_a_successful_use_in_ninety_days() {
    let books = staffed_books();
    audited_user(
        &books,
        &[
            Permission::PatientEdit,
            Permission::ScheduleBook,
            Permission::ChartRecord,
            Permission::PlanWrite,
            Permission::MoneyCharge,
            Permission::PhiViewIdentifiers,
        ],
    );
    let used = |days| naive_days_ago(days);
    insert_audit(
        &books.db,
        AUDITED,
        "create_person",
        "success",
        None,
        used(89),
    );
    insert_audit(
        &books.db,
        AUDITED,
        "book_appointment",
        "success",
        None,
        used(91),
    );
    insert_audit(
        &books.db,
        AUDITED,
        "record_finding",
        "failed",
        None,
        used(1),
    );
    insert_audit(
        &books.db,
        AUDITED,
        "save_plan_version",
        "denied",
        Some(Permission::PlanWrite),
        used(1),
    );
    insert_audit(
        &books.db,
        PRAKARI_ACTOR,
        "post_charge",
        "success",
        None,
        used(1),
    );
    assert_eq!(
        unused_for(&books, AUDITED),
        vec![
            Permission::ScheduleBook,
            Permission::ChartRecord,
            Permission::PlanWrite,
            Permission::MoneyCharge,
        ]
    );
}

#[test]
fn a_permission_used_only_through_a_read_operation_counts_as_used() {
    let books = staffed_books();
    audited_user(
        &books,
        &[Permission::ScheduleView, Permission::ReportFinancial],
    );
    insert_audit(
        &books.db,
        AUDITED,
        "day_book",
        "success",
        None,
        naive_days_ago(5),
    );
    assert_eq!(
        unused_for(&books, AUDITED),
        vec![Permission::ReportFinancial]
    );
}

#[test]
fn listing_the_callers_open_windows_leaves_breakglass_use_unused() {
    let books = staffed_books();
    audited_user(&books, &[Permission::BreakglassUse]);
    breakglass::open_window_patients(&books.db, &reader(AUDITED)).unwrap();
    assert!(unused_for(&books, AUDITED).contains(&Permission::BreakglassUse));
}

#[test]
fn opening_a_break_glass_window_counts_breakglass_use_as_used() {
    let books = staffed_books();
    audited_user(&books, &[Permission::BreakglassUse]);
    let (patient_id, _) = patient_with_chart(&books, "caller");
    open_window(&books, AUDITED, "open", &patient_id);
    assert!(!unused_for(&books, AUDITED).contains(&Permission::BreakglassUse));
}

#[test]
fn the_broader_permission_counts_as_used_when_its_narrower_operation_ran() {
    let books = staffed_books();
    audited_user(
        &books,
        &[Permission::ChartCorrectAny, Permission::ChartCorrectOwn],
    );
    insert_audit(
        &books.db,
        AUDITED,
        "revise_finding",
        "success",
        None,
        naive_days_ago(10),
    );
    assert_eq!(unused_for(&books, AUDITED), Vec::<Permission>::new());
}

#[test]
fn a_broader_permission_whose_narrower_operations_never_ran_is_reported_unused() {
    let books = staffed_books();
    audited_user(&books, &[Permission::ChartCorrectAny]);
    assert_eq!(
        unused_for(&books, AUDITED),
        vec![Permission::ChartCorrectAny]
    );
}

#[test]
fn real_operations_clear_the_permissions_they_exercise() {
    let books = staffed_books();
    audited_user(
        &books,
        &[
            Permission::PatientView,
            Permission::PatientEdit,
            Permission::ScheduleBook,
        ],
    );
    let person = patients::create_person(
        &books.db,
        &as_user(AUDITED, "person"),
        &NewPerson {
            first_name: "Grace",
            last_name: "Hopper",
            birth_date: None,
            mobile_phone: None,
            email: None,
        },
    );
    assert!(person.is_ok());
    patients::search_people(
        &books.db,
        &reader(AUDITED),
        &PersonQuery {
            first_name: "Ada",
            last_name: "Lovelace",
            birth_date: None,
        },
    )
    .unwrap();
    assert_eq!(unused_for(&books, AUDITED), vec![Permission::ScheduleBook]);
}

#[test]
fn a_write_recorded_only_as_a_command_counts_by_its_received_time() {
    let books = staffed_books();
    audited_user(&books, &[Permission::PatientEdit, Permission::ScheduleBook]);
    for (id, operation, days) in [
        ("01JA0000000000000000000301", "create_person", 89),
        ("01JA0000000000000000000302", "book_appointment", 91),
    ] {
        execute(
            &books.db,
            "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
             VALUES (?1, ?2, ?3, ?1, 'hash', '', ?4)",
            rusqlite::params![id, AUDITED, operation, instant_text(naive_days_ago(days))],
        );
    }
    assert_eq!(unused_for(&books, AUDITED), vec![Permission::ScheduleBook]);
}

#[test]
fn a_permission_taken_away_by_a_deny_override_is_not_reported_unused() {
    let books = staffed_books();
    audited_user(&books, &[Permission::ChartRecord, Permission::PlanWrite]);
    override_for(
        &books,
        "deny",
        AUDITED,
        Permission::ChartRecord,
        OverrideEffect::Deny,
        None,
    );
    assert_eq!(unused_for(&books, AUDITED), vec![Permission::PlanWrite]);
}

fn deny_times(books: &Books, user_id: &str, permission: Permission, times: usize, days: i64) {
    for _ in 0..times {
        insert_audit(
            &books.db,
            user_id,
            "fixture_read",
            "denied",
            Some(permission),
            naive_days_ago(days),
        );
    }
}

fn denial_summary(books: &Books, window: &DenialWindow) -> Vec<(String, &'static str, i64, i64)> {
    let mut summary: Vec<(String, &'static str, i64, i64)> =
        access_review::repeated_denials(&books.db, &reader(OWNER), window)
            .unwrap()
            .into_iter()
            .map(|found| {
                (
                    found.role_name,
                    found.permission.as_str(),
                    found.denials,
                    found.users,
                )
            })
            .collect();
    summary.sort();
    summary
}

fn denial_books() -> Books {
    let books = staffed_books();
    add_user(&books, HYGIENIST, "hyg");
    add_user(&books, SECOND_HYGIENIST, "hyg");
    add_user(&books, DUAL_ROLE, "hyg");
    assign_template(&books.db, DUAL_ROLE, "hyg", Some(PRAKARI_OFFICE));
    assign_template(&books.db, DUAL_ROLE, "ef", None);
    add_user(&books, ASSISTANT, "ast");
    add_user(&books, FRONT_DESK, "fd");
    books
}

#[test]
fn repeated_denials_group_by_role_and_permission_with_at_least_five_in_thirty_days() {
    let books = denial_books();
    deny_times(&books, HYGIENIST, Permission::MoneyViewLedger, 3, 1);
    deny_times(&books, SECOND_HYGIENIST, Permission::MoneyViewLedger, 2, 2);
    deny_times(&books, ASSISTANT, Permission::ReportFinancial, 4, 1);
    deny_times(&books, FRONT_DESK, Permission::ChartView, 5, 31);
    assert_eq!(
        denial_summary(&books, &DenialWindow::default()),
        vec![("Hygienist".to_string(), "money.view_ledger", 5, 2)]
    );
}

#[test]
fn a_user_holding_several_roles_counts_toward_each_and_once_per_role() {
    let books = denial_books();
    deny_times(&books, DUAL_ROLE, Permission::ClaimView, 5, 1);
    assert_eq!(
        denial_summary(&books, &DenialWindow::default()),
        vec![
            (
                "Expanded-function hygienist or EFDA".to_string(),
                "claim.view",
                5,
                1
            ),
            ("Hygienist".to_string(), "claim.view", 5, 1),
        ]
    );
}

#[test]
fn the_denial_window_and_threshold_are_parameters() {
    let books = denial_books();
    deny_times(&books, ASSISTANT, Permission::ReportFinancial, 4, 1);
    deny_times(&books, FRONT_DESK, Permission::ChartView, 5, 31);
    let looser = DenialWindow {
        days: 40,
        min_denials: 4,
    };
    assert_eq!(
        denial_summary(&books, &looser),
        vec![
            ("Dental assistant".to_string(), "report.financial", 4, 1),
            ("Front desk".to_string(), "chart.view", 5, 1),
        ]
    );
}

fn move_front_desk_to_office_manager(books: &Books) {
    execute(
        &books.db,
        "UPDATE user_role SET effective_to = '2026-11-03' WHERE user_id = ?1",
        [FRONT_DESK],
    );
    let office_manager = assign_template(&books.db, FRONT_DESK, "om", None);
    execute(
        &books.db,
        "UPDATE user_role SET effective_from = '2026-11-03' WHERE id = ?1",
        [office_manager],
    );
}

#[test]
fn denials_made_under_a_role_still_count_under_it_after_the_role_is_ended() {
    let books = denial_books();
    deny_times(&books, FRONT_DESK, Permission::MoneyDeposit, 5, 1);
    move_front_desk_to_office_manager(&books);
    assert_eq!(
        denial_summary(&books, &DenialWindow::default()),
        vec![("Front desk".to_string(), "money.deposit", 5, 1)]
    );
}

#[test]
fn denials_made_before_a_role_was_assigned_do_not_count_under_it() {
    let books = denial_books();
    deny_times(&books, FRONT_DESK, Permission::MoneyDeposit, 5, 1);
    move_front_desk_to_office_manager(&books);
    deny_times(&books, FRONT_DESK, Permission::SetupFees, 5, 0);
    let summary = denial_summary(&books, &DenialWindow::default());
    assert_eq!(
        summary,
        vec![
            ("Front desk".to_string(), "money.deposit", 5, 1),
            ("Office manager".to_string(), "setup.fees", 5, 1),
        ]
    );
}

const DENVER_OFFSET_IN_NOVEMBER: &str = "-07:00";
const DENVER_OFFSET_IN_OCTOBER: &str = "-06:00";

fn patient_with_chart(books: &Books, key: &str) -> (String, String) {
    let (patient_id, _) = new_patient(&books.db, key, "Patient", key);
    let chart_id = office_chart(&books.db, &patient_id);
    (patient_id, chart_id)
}

fn appoint(books: &Books, chart_id: &str, starts_local: &str, utc_offset: &str) {
    execute(
        &books.db,
        "INSERT INTO appointment \
         (id, chart_id, office_id, starts_local, ends_local, tz_id, tzdata_version, \
          start_utc_offset, end_utc_offset) \
         VALUES (?1, ?2, ?3, ?4, ?4, 'America/Denver', '2026a', ?5, ?5)",
        rusqlite::params![
            format!("appointment-{chart_id}"),
            chart_id,
            PRAKARI_OFFICE,
            starts_local,
            utc_offset
        ],
    );
}

fn open_chart(books: &Books, user_id: &str, chart_id: &str) {
    chart_state::chart_state(&books.db, &reader(user_id), chart_id, service_date(), None).unwrap();
}

fn open_window(books: &Books, user_id: &str, key: &str, patient_id: &str) {
    breakglass::open_breakglass(
        &books.db,
        &as_user(user_id, key),
        &NewBreakglassUse {
            patient_id,
            reason_code: "patient_on_phone",
            note: NOTE,
        },
    )
    .unwrap();
}

fn chart_open_patients(books: &Books, window: &ChartOpenWindow) -> Vec<String> {
    access_review::chart_opens_without_cause(&books.db, &reader(OWNER), window)
        .unwrap()
        .into_iter()
        .map(|open| open.patient_id)
        .collect()
}

#[test]
fn a_chart_opened_with_no_appointment_and_no_break_glass_is_listed_with_its_audit_event() {
    let books = staffed_books();
    add_user(&books, DENTIST, "dds");
    let (patient_id, chart_id) = patient_with_chart(&books, "nobody");
    open_chart(&books, DENTIST, &chart_id);
    let audit_event_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM audit_event WHERE action = 'chart_state' AND user_id = ?1",
            [DENTIST],
            |row| row.get(0),
        )
        .unwrap();
    let listed = access_review::chart_opens_without_cause(
        &books.db,
        &reader(OWNER),
        &ChartOpenWindow::default(),
    )
    .unwrap();
    assert_eq!(
        listed,
        vec![ChartOpen {
            audit_event_id,
            user_id: DENTIST.to_string(),
            patient_id,
            operation: "chart_state".to_string(),
            opened_at: now().naive_utc(),
        }]
    );
}

#[test]
fn appointments_within_seven_days_of_the_read_instant_either_side_explain_the_open() {
    let books = staffed_books();
    add_user(&books, DENTIST, "dds");
    let (_, ahead_edge) = patient_with_chart(&books, "aheadedge");
    let (ahead_past, ahead_past_chart) = patient_with_chart(&books, "aheadpast");
    let (_, behind_edge) = patient_with_chart(&books, "behindedge");
    let (behind_past, behind_past_chart) = patient_with_chart(&books, "behindpast");
    appoint(
        &books,
        &ahead_edge,
        "2026-11-10T19:00:00",
        DENVER_OFFSET_IN_NOVEMBER,
    );
    appoint(
        &books,
        &ahead_past_chart,
        "2026-11-10T20:00:00",
        DENVER_OFFSET_IN_NOVEMBER,
    );
    appoint(
        &books,
        &behind_edge,
        "2026-10-27T20:00:00",
        DENVER_OFFSET_IN_OCTOBER,
    );
    appoint(
        &books,
        &behind_past_chart,
        "2026-10-27T19:00:00",
        DENVER_OFFSET_IN_OCTOBER,
    );
    for chart in [
        &ahead_edge,
        &ahead_past_chart,
        &behind_edge,
        &behind_past_chart,
    ] {
        open_chart(&books, DENTIST, chart);
    }
    assert_eq!(
        chart_open_patients(&books, &ChartOpenWindow::default()),
        vec![ahead_past, behind_past]
    );
}

#[test]
fn the_appointment_margin_is_a_parameter() {
    let books = staffed_books();
    add_user(&books, DENTIST, "dds");
    let (patient_id, chart_id) = patient_with_chart(&books, "later");
    appoint(
        &books,
        &chart_id,
        "2026-11-10T20:00:00",
        DENVER_OFFSET_IN_NOVEMBER,
    );
    open_chart(&books, DENTIST, &chart_id);
    let wider = ChartOpenWindow {
        margin_days: 8,
        ..ChartOpenWindow::default()
    };
    assert!(chart_open_patients(&books, &wider).is_empty());
    assert_eq!(
        chart_open_patients(&books, &ChartOpenWindow::default()),
        vec![patient_id]
    );
}

#[test]
fn a_cancelled_appointment_still_explains_a_chart_open() {
    let books = staffed_books();
    add_user(&books, DENTIST, "dds");
    let (_, chart_id) = patient_with_chart(&books, "cancelled");
    appoint(
        &books,
        &chart_id,
        "2026-11-04T09:00:00",
        DENVER_OFFSET_IN_NOVEMBER,
    );
    execute(&books.db, "UPDATE appointment SET status = 'cancelled'", []);
    open_chart(&books, DENTIST, &chart_id);
    assert!(chart_open_patients(&books, &ChartOpenWindow::default()).is_empty());
}

#[test]
fn only_the_readers_own_unexpired_window_on_that_patient_explains_a_chart_open() {
    let mut books = staffed_books();
    add_user(&books, DENTIST, "dds");
    add_user(&books, FRONT_DESK, "fd");
    let (_, covered_chart) = patient_with_chart(&books, "covered");
    let (_, other_patient_chart) = patient_with_chart(&books, "windowed");
    let (others_window, others_window_chart) = patient_with_chart(&books, "others");
    let (expired, expired_chart) = patient_with_chart(&books, "expired");
    let covered_patient_id = patient_of(&books, &covered_chart);
    let other_patient_id = patient_of(&books, &other_patient_chart);
    open_window(&books, DENTIST, "covered", &covered_patient_id);
    open_window(&books, DENTIST, "windowed", &other_patient_id);
    open_window(&books, FRONT_DESK, "others", &others_window);
    books.db.set_clock(hours_ago(3));
    open_window(&books, DENTIST, "expired", &expired);
    books.db.set_clock(today());
    for chart in [&covered_chart, &others_window_chart, &expired_chart] {
        open_chart(&books, DENTIST, chart);
    }
    assert_eq!(
        chart_open_patients(&books, &ChartOpenWindow::default()),
        vec![others_window, expired]
    );
}

fn patient_of(books: &Books, chart_id: &str) -> String {
    books
        .db
        .conn()
        .query_row(
            "SELECT patient_id FROM chart WHERE id = ?1",
            [chart_id],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn chart_opens_older_than_the_lookback_are_not_listed() {
    let mut books = staffed_books();
    add_user(&books, DENTIST, "dds");
    let (_, old_chart) = patient_with_chart(&books, "old");
    let (recent, recent_chart) = patient_with_chart(&books, "recent");
    books.db.set_clock(days_ago(40));
    open_chart(&books, DENTIST, &old_chart);
    books.db.set_clock(days_ago(29));
    open_chart(&books, DENTIST, &recent_chart);
    books.db.set_clock(today());
    assert_eq!(
        chart_open_patients(&books, &ChartOpenWindow::default()),
        vec![recent]
    );
}

#[test]
fn a_sole_admin_editing_their_own_access_is_listed_with_operation_and_time() {
    let mut books = staffed_books();
    add_user(&books, FRONT_DESK, "fd");
    books.db.set_clock(days_ago(2));
    override_for(
        &books,
        "own-override",
        OWNER,
        Permission::ChartRecord,
        OverrideEffect::Grant,
        None,
    );
    books.db.set_clock(today());
    let dentist_role = role_of(&books, "dds");
    access::assign_role(
        &books.db,
        &as_user(OWNER, "own-role"),
        &RoleAssignment {
            user_id: OWNER,
            role_id: &dentist_role,
            office_id: None,
        },
    )
    .unwrap();
    grant(&books, "other-override", FRONT_DESK, Permission::PlanWrite);
    let listed = access_review::sole_admin_self_edits(&books.db, &reader(OWNER)).unwrap();
    assert_eq!(
        listed
            .iter()
            .map(|edit| (
                edit.user_id.as_str(),
                edit.operation.as_str(),
                edit.edited_at
            ))
            .collect::<Vec<_>>(),
        vec![
            (OWNER, "add_override", naive_days_ago(2)),
            (OWNER, "assign_role", now().naive_utc()),
        ]
    );
    assert!(!listed[0].command_id.is_empty());
}

fn command_id(db: &Db, user_id: &str, operation: &str, key: &str) -> String {
    db.conn()
        .query_row(
            "SELECT id FROM command WHERE user_id = ?1 AND operation = ?2 AND idempotency_key = ?3",
            [user_id, operation, key],
            |row| row.get(0),
        )
        .unwrap()
}

fn own_with_chart_view() -> Vec<Permission> {
    ROLE_TEMPLATES
        .iter()
        .find(|template| template.key == "own")
        .unwrap()
        .permissions
        .iter()
        .copied()
        .chain([Permission::ChartView])
        .collect()
}

fn self_edit_own(books: &Books) {
    let own = role_of(books, "own");
    access::edit_role(
        &books.db,
        &as_user(OWNER, "self-edit"),
        &own,
        &own_with_chart_view(),
    )
    .unwrap();
}

fn open_own_assignment(db: &Db, user_id: &str) -> String {
    open_template_assignment(db, user_id, "own")
}

fn open_template_assignment(db: &Db, user_id: &str, template_key: &str) -> String {
    db.conn()
        .query_row(
            "SELECT user_role.id FROM user_role \
             JOIN role ON role.id = user_role.role_id \
             WHERE user_role.user_id = ?1 AND role.template_key = ?2 \
               AND user_role.effective_to IS NULL",
            [user_id, template_key],
            |row| row.get(0),
        )
        .unwrap()
}

fn sole_admin_window_rows(db: &Db) -> Vec<(String, String)> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT actor_id, removed_user_id FROM sole_admin_window ORDER BY removal_command_id",
        )
        .unwrap();
    statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn reversals(books: &Books) -> Vec<access_review::SameDaySoleAdminReversal> {
    access_review::same_day_sole_admin_reversals(&books.db, &reader(OWNER)).unwrap()
}

fn next_practice_morning() -> Clock {
    Clock::Fixed(DateTime::parse_from_rfc3339("2026-11-04T00:00:00-07:00").unwrap())
}

#[test]
fn deactivating_another_admin_then_self_editing_and_undoing_the_same_day_is_flagged() {
    let books = staffed_books();
    add_user(&books, SECOND_OWNER, "own");
    access::deactivate_user(&books.db, &as_user(OWNER, "remove"), SECOND_OWNER).unwrap();
    self_edit_own(&books);
    access::undo_deactivation(&books.db, &as_user(OWNER, "restore"), SECOND_OWNER).unwrap();
    let listed = reversals(&books);
    assert_eq!(listed.len(), 1);
    let found = &listed[0];
    assert_eq!(found.user_id, OWNER);
    assert_eq!(found.other_user_id, SECOND_OWNER);
    assert_eq!(
        found.removal_command_id,
        command_id(&books.db, OWNER, "deactivate_user", "remove")
    );
    assert_eq!(
        found.self_edit_command_id,
        command_id(&books.db, OWNER, "edit_role", "self-edit")
    );
    assert_eq!(
        found.reversal_command_id,
        command_id(&books.db, OWNER, "undo_deactivation", "restore")
    );
    assert_eq!(found.day, practice_today(&books.db));
}

#[test]
fn a_window_closed_before_the_self_edit_is_not_flagged() {
    let books = staffed_books();
    add_user(&books, SECOND_OWNER, "own");
    access::deactivate_user(&books.db, &as_user(OWNER, "remove-1"), SECOND_OWNER).unwrap();
    access::undo_deactivation(&books.db, &as_user(OWNER, "restore-1"), SECOND_OWNER).unwrap();
    access::deactivate_user(&books.db, &as_user(OWNER, "remove-2"), SECOND_OWNER).unwrap();
    self_edit_own(&books);
    access::undo_deactivation(&books.db, &as_user(OWNER, "restore-2"), SECOND_OWNER).unwrap();
    let listed = reversals(&books);
    assert_eq!(listed.len(), 1);
    assert_eq!(
        listed[0].removal_command_id,
        command_id(&books.db, OWNER, "deactivate_user", "remove-2")
    );
}

#[test]
fn reactivating_another_admin_the_same_day_after_a_self_edit_is_flagged() {
    let books = staffed_books();
    add_user(&books, SECOND_OWNER, "own");
    access::deactivate_user(&books.db, &as_user(OWNER, "remove"), SECOND_OWNER).unwrap();
    self_edit_own(&books);
    access::reactivate_user(&books.db, &as_user(OWNER, "restore"), SECOND_OWNER).unwrap();
    let listed = reversals(&books);
    assert_eq!(listed.len(), 1);
    assert_eq!(
        listed[0].reversal_command_id,
        command_id(&books.db, OWNER, "reactivate_user", "restore")
    );
    assert_eq!(listed[0].other_user_id, SECOND_OWNER);
    assert_eq!(listed[0].day, practice_today(&books.db));
}

#[test]
fn ending_another_admins_role_then_self_editing_and_restoring_it_the_same_day_is_flagged() {
    let books = staffed_books();
    add_user(&books, SECOND_OWNER, "own");
    let own = role_of(&books, "own");
    let assignment = open_own_assignment(&books.db, SECOND_OWNER);
    access::end_role(&books.db, &as_user(OWNER, "remove"), &assignment).unwrap();
    self_edit_own(&books);
    access::assign_role(
        &books.db,
        &as_user(OWNER, "restore"),
        &RoleAssignment {
            user_id: SECOND_OWNER,
            role_id: &own,
            office_id: None,
        },
    )
    .unwrap();
    let listed = reversals(&books);
    assert_eq!(listed.len(), 1);
    let found = &listed[0];
    assert_eq!(found.user_id, OWNER);
    assert_eq!(found.other_user_id, SECOND_OWNER);
    assert_eq!(
        found.removal_command_id,
        command_id(&books.db, OWNER, "end_role", "remove")
    );
    assert_eq!(
        found.self_edit_command_id,
        command_id(&books.db, OWNER, "edit_role", "self-edit")
    );
    assert_eq!(
        found.reversal_command_id,
        command_id(&books.db, OWNER, "assign_role", "restore")
    );
    assert_eq!(found.day, practice_today(&books.db));
}

#[test]
fn a_sole_admin_ending_and_restoring_their_own_extra_admin_role_opens_no_window() {
    let books = staffed_books();
    let own = role_of(&books, "own");
    let extra = RoleAssignment {
        user_id: OWNER,
        role_id: &own,
        office_id: None,
    };
    let assignment = access::assign_role(&books.db, &as_user(OWNER, "extra"), &extra).unwrap();
    access::end_role(&books.db, &as_user(OWNER, "drop-extra"), &assignment).unwrap();
    self_edit_own(&books);
    access::assign_role(&books.db, &as_user(OWNER, "restore-extra"), &extra).unwrap();
    assert!(reversals(&books).is_empty());
}

#[test]
fn a_reversal_on_a_later_practice_day_is_not_flagged() {
    let mut books = staffed_books();
    add_user(&books, SECOND_OWNER, "own");
    let own = role_of(&books, "own");
    let assignment = open_own_assignment(&books.db, SECOND_OWNER);
    access::end_role(&books.db, &as_user(OWNER, "remove"), &assignment).unwrap();
    self_edit_own(&books);
    books.db.set_clock(next_practice_morning());
    access::assign_role(
        &books.db,
        &as_user(OWNER, "restore"),
        &RoleAssignment {
            user_id: SECOND_OWNER,
            role_id: &own,
            office_id: None,
        },
    )
    .unwrap();
    assert!(reversals(&books).is_empty());
}

#[test]
fn removing_and_restoring_another_admin_without_a_self_edit_is_not_flagged() {
    let books = staffed_books();
    add_user(&books, SECOND_OWNER, "own");
    access::deactivate_user(&books.db, &as_user(OWNER, "remove"), SECOND_OWNER).unwrap();
    access::undo_deactivation(&books.db, &as_user(OWNER, "restore"), SECOND_OWNER).unwrap();
    assert!(reversals(&books).is_empty());
}

#[test]
fn deactivating_a_user_who_is_not_a_security_admin_is_not_flagged() {
    let books = staffed_books();
    add_user(&books, FRONT_DESK, "fd");
    access::deactivate_user(&books.db, &as_user(OWNER, "remove"), FRONT_DESK).unwrap();
    self_edit_own(&books);
    access::undo_deactivation(&books.db, &as_user(OWNER, "restore"), FRONT_DESK).unwrap();
    assert!(reversals(&books).is_empty());
}

#[test]
fn a_self_edit_before_removing_the_other_admins_role_is_not_flagged_when_that_role_is_restored_the_same_day()
 {
    let books = staffed_books();
    self_edit_own(&books);
    add_user(&books, SECOND_OWNER, "own");
    let assignment = open_own_assignment(&books.db, SECOND_OWNER);
    let own = role_of(&books, "own");
    access::end_role(&books.db, &as_user(OWNER, "remove"), &assignment).unwrap();
    access::assign_role(
        &books.db,
        &as_user(OWNER, "restore"),
        &RoleAssignment {
            user_id: SECOND_OWNER,
            role_id: &own,
            office_id: None,
        },
    )
    .unwrap();
    assert_eq!(
        sole_admin_window_rows(&books.db),
        vec![(OWNER.to_string(), SECOND_OWNER.to_string())]
    );
    assert!(reversals(&books).is_empty());
}

#[test]
fn a_same_day_deactivation_reversal_stays_flagged_after_the_restored_admins_role_ends() {
    let books = staffed_books();
    add_user(&books, SECOND_OWNER, "own");
    access::deactivate_user(&books.db, &as_user(OWNER, "remove"), SECOND_OWNER).unwrap();
    self_edit_own(&books);
    access::undo_deactivation(&books.db, &as_user(OWNER, "restore"), SECOND_OWNER).unwrap();
    let assignment = open_own_assignment(&books.db, SECOND_OWNER);
    access::end_role(&books.db, &as_user(OWNER, "end-later"), &assignment).unwrap();
    let listed = reversals(&books);
    assert_eq!(listed.len(), 1);
    let found = &listed[0];
    assert_eq!(found.user_id, OWNER);
    assert_eq!(found.other_user_id, SECOND_OWNER);
    assert_eq!(
        found.removal_command_id,
        command_id(&books.db, OWNER, "deactivate_user", "remove")
    );
    assert_eq!(
        found.self_edit_command_id,
        command_id(&books.db, OWNER, "edit_role", "self-edit")
    );
    assert_eq!(
        found.reversal_command_id,
        command_id(&books.db, OWNER, "undo_deactivation", "restore")
    );
    assert_eq!(found.day, practice_today(&books.db));
}

#[test]
fn a_sole_admin_window_is_recorded_only_when_the_removal_leaves_the_actor_as_the_only_holder() {
    let books = staffed_books();
    add_user(&books, FRONT_DESK, "fd");
    add_user(&books, SECOND_OWNER, "own");
    add_user(&books, GRANTED_ADMIN, "own");
    let front_desk = open_template_assignment(&books.db, FRONT_DESK, "fd");
    access::end_role(&books.db, &as_user(OWNER, "end-front"), &front_desk).unwrap();
    assert!(sole_admin_window_rows(&books.db).is_empty());
    access::deactivate_user(&books.db, &as_user(OWNER, "deactivate-front"), FRONT_DESK).unwrap();
    assert!(sole_admin_window_rows(&books.db).is_empty());
    let second_own = open_own_assignment(&books.db, SECOND_OWNER);
    access::end_role(&books.db, &as_user(OWNER, "end-one-of-three"), &second_own).unwrap();
    assert!(sole_admin_window_rows(&books.db).is_empty());
    let own = role_of(&books, "own");
    access::assign_role(
        &books.db,
        &as_user(OWNER, "restore-second"),
        &RoleAssignment {
            user_id: SECOND_OWNER,
            role_id: &own,
            office_id: None,
        },
    )
    .unwrap();
    access::deactivate_user(
        &books.db,
        &as_user(OWNER, "deactivate-one-of-three"),
        GRANTED_ADMIN,
    )
    .unwrap();
    assert!(sole_admin_window_rows(&books.db).is_empty());
    access::deactivate_user(&books.db, &as_user(OWNER, "leaves-sole"), SECOND_OWNER).unwrap();
    assert_eq!(
        sole_admin_window_rows(&books.db),
        vec![(OWNER.to_string(), SECOND_OWNER.to_string())]
    );
}

fn open_use(books: &Books, user_id: &str, key: &str) -> String {
    let patient_id = books.patient_id.clone();
    breakglass::open_breakglass(
        &books.db,
        &as_user(user_id, key),
        &NewBreakglassUse {
            patient_id: &patient_id,
            reason_code: "emergency_care",
            note: NOTE,
        },
    )
    .unwrap()
}

fn review(books: &Books, key: &str, use_id: &str, outcome: ReviewOutcome) {
    breakglass::review_breakglass(
        &books.db,
        &as_user(OWNER, key),
        &UseReview {
            use_id,
            outcome,
            note: Some("not the patient's provider"),
        },
    )
    .unwrap();
}

#[test]
fn only_break_glass_uses_with_a_flagged_review_are_listed() {
    let books = staffed_books();
    add_user(&books, FRONT_DESK, "fd");
    let reviewed = open_use(&books, FRONT_DESK, "reviewed");
    let flagged = open_use(&books, FRONT_DESK, "flagged");
    open_use(&books, FRONT_DESK, "pending");
    let undone = open_use(&books, FRONT_DESK, "undone");
    review(&books, "r1", &reviewed, ReviewOutcome::Reviewed);
    review(&books, "r2", &flagged, ReviewOutcome::Flagged);
    review(&books, "r3", &undone, ReviewOutcome::Flagged);
    breakglass::undo_breakglass_review(&books.db, &as_user(OWNER, "undo"), &undone).unwrap();
    let listed = access_review::flagged_breakglass_uses(&books.db, &reader(OWNER)).unwrap();
    assert_eq!(listed.len(), 1);
    let found = &listed[0];
    assert_eq!(found.use_id, flagged);
    assert_eq!(found.user_id, FRONT_DESK);
    assert_eq!(found.patient_id, books.patient_id);
    assert_eq!(found.reason_code, "emergency_care");
    assert_eq!(found.reviewer_id, OWNER);
    assert_eq!(
        found.review_note.as_deref(),
        Some("not the patient's provider")
    );
}

fn fixture_command(books: &Books, command_id: &str, user_id: &str) {
    execute(
        &books.db,
        "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, 'fixture', ?1, 'hash', '', '2026-11-03T20:00:00.000Z')",
        [command_id, user_id],
    );
}

fn post_write_off(
    books: &Books,
    command_id: &str,
    office_id: &str,
    occurred_on: &str,
    cents: i64,
) -> String {
    let chart_id = Some(books.chart_id.as_str());
    let responsible_person_id = Some(books.person_id.as_str());
    journal::post_entry(
        &books.db,
        &NewEntry {
            practice_id: PRAKARI_PRACTICE,
            occurred_on: date(occurred_on),
            command_id,
            lines: &[
                NewLine {
                    account_id: WRITE_OFF,
                    office_id,
                    chart_id,
                    responsible_person_id,
                    debit_cents: cents,
                    ..NewLine::default()
                },
                NewLine {
                    account_id: RECEIVABLE,
                    office_id,
                    chart_id,
                    responsible_person_id,
                    credit_cents: cents,
                    ..NewLine::default()
                },
            ],
        },
    )
    .unwrap()
}

fn write_off_review(books: &Books, year: i32, month: u32) -> Vec<AdjustmentReviewLine> {
    access_review::monthly_write_off_review(
        &books.db,
        &reader(OWNER),
        ReviewMonth::new(year, month).unwrap(),
    )
    .unwrap()
}

fn line_ids(books: &Books, entry_id: &str) -> Vec<i64> {
    books
        .db
        .conn()
        .prepare(
            "SELECT line.id FROM journal_line line JOIN account ON account.id = line.account_id \
             WHERE line.entry_id = ?1 AND account.role = 'contractual_write_off'",
        )
        .unwrap()
        .query_map([entry_id], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn the_write_off_review_lists_the_months_write_off_lines_with_poster_patient_and_office() {
    let books = staffed_books();
    insert_prakari_chicago_office(&books.db);
    add_user(&books, BILLER, "bil");
    add_user(&books, MANAGER, "om");
    fixture_command(&books, "01JA0000000000000000000201", BILLER);
    fixture_command(&books, "01JA0000000000000000000202", MANAGER);
    post_write_off(
        &books,
        "01JA0000000000000000000201",
        PRAKARI_OFFICE,
        "2026-10-31",
        500,
    );
    let first = post_write_off(
        &books,
        "01JA0000000000000000000201",
        PRAKARI_OFFICE,
        "2026-11-01",
        1000,
    );
    let last = post_write_off(
        &books,
        "01JA0000000000000000000202",
        PRAKARI_CHICAGO_OFFICE,
        "2026-11-30",
        2000,
    );
    post_write_off(
        &books,
        "01JA0000000000000000000201",
        PRAKARI_OFFICE,
        "2026-12-01",
        700,
    );
    let listed = write_off_review(&books, 2026, 11);
    assert_eq!(
        listed,
        vec![
            AdjustmentReviewLine {
                journal_line_id: line_ids(&books, &first)[0],
                entry_id: first,
                kind: AdjustmentKind::ContractualWriteOff,
                front_desk: false,
                amount_cents: 1000,
                patient_id: Some(books.patient_id.clone()),
                posted_by: BILLER.to_string(),
                office_id: PRAKARI_OFFICE.to_string(),
                occurred_on: date("2026-11-01"),
            },
            AdjustmentReviewLine {
                journal_line_id: line_ids(&books, &last)[0],
                entry_id: last,
                kind: AdjustmentKind::ContractualWriteOff,
                front_desk: false,
                amount_cents: 2000,
                patient_id: Some(books.patient_id.clone()),
                posted_by: MANAGER.to_string(),
                office_id: PRAKARI_CHICAGO_OFFICE.to_string(),
                occurred_on: date("2026-11-30"),
            },
        ]
    );
}

#[test]
fn a_reversed_write_off_appears_as_a_negative_line_posted_by_the_reverser() {
    let books = staffed_books();
    add_user(&books, BILLER, "bil");
    add_user(&books, MANAGER, "om");
    fixture_command(&books, "01JA0000000000000000000201", BILLER);
    let original = post_write_off(
        &books,
        "01JA0000000000000000000201",
        PRAKARI_OFFICE,
        "2026-11-02",
        1000,
    );
    let reversal = journal::reverse_entry(
        &books.db,
        &as_user(MANAGER, "reverse"),
        &original,
        date("2026-11-03"),
    )
    .unwrap();
    let listed = write_off_review(&books, 2026, 11);
    assert_eq!(
        listed
            .iter()
            .map(|line| (
                line.entry_id.as_str(),
                line.amount_cents,
                line.posted_by.as_str()
            ))
            .collect::<Vec<_>>(),
        vec![
            (original.as_str(), 1000, BILLER),
            (reversal.as_str(), -1000, MANAGER),
        ]
    );
}

#[test]
fn the_write_off_review_for_december_stops_at_the_end_of_the_year() {
    let books = staffed_books();
    add_user(&books, BILLER, "bil");
    fixture_command(&books, "01JA0000000000000000000201", BILLER);
    post_write_off(
        &books,
        "01JA0000000000000000000201",
        PRAKARI_OFFICE,
        "2026-11-30",
        100,
    );
    let december = post_write_off(
        &books,
        "01JA0000000000000000000201",
        PRAKARI_OFFICE,
        "2026-12-31",
        200,
    );
    post_write_off(
        &books,
        "01JA0000000000000000000201",
        PRAKARI_OFFICE,
        "2027-01-01",
        300,
    );
    let listed = write_off_review(&books, 2026, 12);
    assert_eq!(
        listed
            .iter()
            .map(|line| line.entry_id.clone())
            .collect::<Vec<_>>(),
        vec![december]
    );
}

#[test]
fn a_month_outside_one_to_twelve_is_not_a_review_month() {
    assert_eq!(ReviewMonth::new(2026, 0), None);
    assert_eq!(ReviewMonth::new(2026, 13), None);
    assert!(ReviewMonth::new(2026, 12).is_some());
}

type Query = fn(&Books, &Reader) -> Result<(), CommandError>;

fn queries() -> Vec<(&'static str, Query)> {
    vec![
        ("security_admin_holders", |books, reader| {
            access_review::security_admin_holders(&books.db, reader).map(drop)
        }),
        ("deactivated_security_admin_holders", |books, reader| {
            access_review::deactivated_security_admin_holders(&books.db, reader).map(drop)
        }),
        ("override_counts", |books, reader| {
            access_review::override_counts(&books.db, reader).map(drop)
        }),
        ("new_overrides", |books, reader| {
            access_review::new_overrides(&books.db, reader, access_review::NEW_OVERRIDE_DAYS)
                .map(drop)
        }),
        ("modified_roles", |books, reader| {
            access_review::modified_roles(&books.db, reader).map(drop)
        }),
        ("acknowledged_conflicts", |books, reader| {
            access_review::acknowledged_conflicts(&books.db, reader).map(drop)
        }),
        ("unused_permissions", |books, reader| {
            access_review::unused_permissions(
                &books.db,
                reader,
                access_review::UNUSED_PERMISSION_DAYS,
            )
            .map(drop)
        }),
        ("repeated_denials", |books, reader| {
            access_review::repeated_denials(&books.db, reader, &DenialWindow::default()).map(drop)
        }),
        ("chart_opens_without_cause", |books, reader| {
            access_review::chart_opens_without_cause(&books.db, reader, &ChartOpenWindow::default())
                .map(drop)
        }),
        ("sole_admin_self_edits", |books, reader| {
            access_review::sole_admin_self_edits(&books.db, reader).map(drop)
        }),
        ("same_day_sole_admin_reversals", |books, reader| {
            access_review::same_day_sole_admin_reversals(&books.db, reader).map(drop)
        }),
        ("flagged_breakglass_uses", |books, reader| {
            access_review::flagged_breakglass_uses(&books.db, reader).map(drop)
        }),
        ("monthly_write_off_review", |books, reader| {
            access_review::monthly_write_off_review(
                &books.db,
                reader,
                ReviewMonth::new(2026, 11).unwrap(),
            )
            .map(drop)
        }),
    ]
}

fn audit_rows(db: &Db, user_id: &str, action: &str) -> Vec<(String, String, Option<String>)> {
    db.conn()
        .prepare(
            "SELECT outcome, target_table, permission FROM audit_event \
             WHERE user_id = ?1 AND action = ?2 ORDER BY position",
        )
        .unwrap()
        .query_map([user_id, action], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn every_access_review_query_needs_audit_view_and_writes_one_query_audit() {
    for (operation, call) in queries() {
        let books = staffed_books();
        add_user(&books, FRONT_DESK, "fd");
        assert_forbidden(call(&books, &reader(FRONT_DESK)));
        assert_eq!(
            audit_rows(&books.db, FRONT_DESK, operation),
            vec![(
                "denied".to_string(),
                "query".to_string(),
                Some("security.audit_view".to_string())
            )],
            "{operation}"
        );
        call(&books, &reader(OWNER)).unwrap();
        assert_eq!(
            audit_rows(&books.db, OWNER, operation),
            vec![("success".to_string(), "query".to_string(), None)],
            "{operation}"
        );
    }
}

#[test]
fn an_office_scoped_audit_view_does_not_open_the_practice_wide_queries() {
    for (operation, call) in queries() {
        let books = staffed_books();
        add_user(&books, MANAGER, "om");
        execute(
            &books.db,
            "UPDATE user_role SET office_id = ?2 WHERE user_id = ?1",
            [MANAGER, PRAKARI_OFFICE],
        );
        assert!(
            matches!(
                call(&books, &reader(MANAGER)),
                Err(CommandError::Forbidden { .. })
            ),
            "{operation}"
        );
    }
}

#[test]
fn chart_open_audits_read_in_entry_order_when_ulids_sort_backwards() {
    let books = staffed_books();
    add_user(&books, DENTIST, "dds");
    let (first_patient, first_chart) = patient_with_chart(&books, "first");
    let (second_patient, second_chart) = patient_with_chart(&books, "second");
    open_chart(&books, DENTIST, &first_chart);
    open_chart(&books, DENTIST, &second_chart);
    let opens = access_review::chart_opens_without_cause(
        &books.db,
        &reader(OWNER),
        &ChartOpenWindow::default(),
    )
    .unwrap();
    assert_eq!(
        opens
            .iter()
            .map(|open| open.patient_id.as_str())
            .collect::<Vec<_>>(),
        vec![first_patient.as_str(), second_patient.as_str()]
    );
    assert_eq!(
        opens
            .iter()
            .map(|open| open.audit_event_id.len())
            .collect::<Vec<_>>(),
        vec![26, 26]
    );
    assert!(opens[0].audit_event_id > opens[1].audit_event_id);
    assert_eq!(opens[0].opened_at, opens[1].opened_at);
}

#[test]
fn flagged_uses_read_in_entry_order_when_ulids_sort_backwards() {
    let books = staffed_books();
    add_user(&books, FRONT_DESK, "fd");
    let first = open_use(&books, FRONT_DESK, "first");
    let second = open_use(&books, FRONT_DESK, "second");
    review(&books, "review-first", &first, ReviewOutcome::Flagged);
    review(&books, "review-second", &second, ReviewOutcome::Flagged);
    assert!(first > second);
    let uses = access_review::flagged_breakglass_uses(&books.db, &reader(OWNER)).unwrap();
    assert_eq!(uses[0].started_at, uses[1].started_at);
    assert_eq!(
        uses.into_iter()
            .map(|found| found.use_id)
            .collect::<Vec<_>>(),
        vec![first, second]
    );
}

#[test]
fn acknowledged_conflicts_read_in_entry_order_when_ulids_sort_backwards() {
    let books = staffed_books();
    add_user(&books, MANAGER, "fd");
    let pairs = [
        (Permission::MoneyReceive, Permission::MoneyDeposit),
        (Permission::MoneyReceive, Permission::MoneyClosePeriod),
        (Permission::ClaimPostPayment, Permission::MoneyReverseAny),
    ];
    for (index, (collects, controls)) in pairs.into_iter().enumerate() {
        access::acknowledge_conflict(
            &books.db,
            &as_user(OWNER, &format!("acknowledge-{index}")),
            &ConflictAcknowledgement {
                user_id: MANAGER,
                collects,
                controls,
                reason: "a one person back office",
            },
        )
        .unwrap();
    }
    let listed = access_review::acknowledged_conflicts(&books.db, &reader(OWNER)).unwrap();
    assert_eq!(
        listed
            .iter()
            .map(|found| (found.collects, found.controls))
            .collect::<Vec<_>>(),
        pairs.to_vec()
    );
    assert!(
        listed
            .iter()
            .all(|found| found.acknowledgement_id.len() == 26)
    );
    assert!(listed[0].acknowledgement_id > listed[1].acknowledgement_id);
    assert!(listed[1].acknowledgement_id > listed[2].acknowledgement_id);
}

#[test]
fn new_overrides_created_in_the_same_instant_read_in_entry_order_when_ulids_sort_backwards() {
    let books = staffed_books();
    add_user(&books, FRONT_DESK, "fd");
    let first = grant(&books, "first", FRONT_DESK, Permission::PlanWrite);
    let second = grant(&books, "second", FRONT_DESK, Permission::NoteView);
    let third = grant(&books, "third", FRONT_DESK, Permission::ChartRecord);
    assert!(first > second && second > third);
    let listed =
        access_review::new_overrides(&books.db, &reader(OWNER), access_review::NEW_OVERRIDE_DAYS)
            .unwrap();
    assert_eq!(
        listed
            .iter()
            .map(|found| found.override_id.as_str())
            .collect::<Vec<_>>(),
        vec![first.as_str(), second.as_str(), third.as_str()]
    );
    assert_eq!(listed[0].created_at, listed[2].created_at);
}

fn assign_as_owner(books: &Books, key: &str, user_id: &str, role_id: &str) -> String {
    access::assign_role(
        &books.db,
        &as_user(OWNER, key),
        &RoleAssignment {
            user_id,
            role_id,
            office_id: None,
        },
    )
    .unwrap()
}

#[test]
fn an_unrelated_role_assignment_after_a_self_edit_is_not_the_restoration_of_a_removed_role() {
    let books = staffed_books();
    add_user(&books, SECOND_OWNER, "own");
    add_user(&books, FRONT_DESK, "fd");
    let own = role_of(&books, "own");
    let fd = role_of(&books, "fd");
    let earlier_own = assign_as_owner(&books, "earlier", SECOND_OWNER, &own);
    access::end_role(&books.db, &as_user(OWNER, "end-earlier"), &earlier_own).unwrap();
    let assignment = open_own_assignment(&books.db, SECOND_OWNER);
    access::end_role(&books.db, &as_user(OWNER, "remove"), &assignment).unwrap();
    self_edit_own(&books);
    assign_as_owner(&books, "unrelated", FRONT_DESK, &fd);
    assert!(reversals(&books).is_empty());
}

#[test]
fn a_second_assignment_of_another_role_is_not_the_restoration_of_the_role_that_was_removed() {
    let books = staffed_books();
    add_user(&books, SECOND_OWNER, "own");
    let ast = role_of(&books, "ast");
    assign_as_owner(&books, "first-ast", SECOND_OWNER, &ast);
    let own_assignment = open_own_assignment(&books.db, SECOND_OWNER);
    access::end_role(&books.db, &as_user(OWNER, "remove"), &own_assignment).unwrap();
    self_edit_own(&books);
    assign_as_owner(&books, "second-ast", SECOND_OWNER, &ast);
    assert!(reversals(&books).is_empty());
}

#[test]
fn sole_admin_self_edits_in_the_same_instant_read_in_entry_order_when_ulids_sort_backwards() {
    let books = staffed_books();
    grant(&books, "first", OWNER, Permission::PlanWrite);
    grant(&books, "second", OWNER, Permission::NoteView);
    let first = command_id(&books.db, OWNER, "add_override", "first");
    let second = command_id(&books.db, OWNER, "add_override", "second");
    assert!(first > second);
    let listed = access_review::sole_admin_self_edits(&books.db, &reader(OWNER)).unwrap();
    assert_eq!(
        listed
            .iter()
            .map(|edit| edit.command_id.as_str())
            .collect::<Vec<_>>(),
        vec![first.as_str(), second.as_str()]
    );
    assert_eq!(listed[0].edited_at, now().naive_utc());
    assert_eq!(listed[1].edited_at, now().naive_utc());
}

#[test]
fn sole_admin_reversals_in_the_same_instant_read_in_entry_order_when_ulids_sort_backwards() {
    let books = staffed_books();
    add_user(&books, SECOND_OWNER, "own");
    let own = role_of(&books, "own");
    let mut assignments = vec![open_own_assignment(&books.db, SECOND_OWNER)];
    let mut expected = Vec::new();
    let mut removals = Vec::new();
    let mut cycles = Vec::new();
    for cycle in 0..2 {
        for (index, assignment) in assignments.iter().enumerate() {
            access::end_role(
                &books.db,
                &as_user(OWNER, &format!("remove-{cycle}-{index}")),
                assignment,
            )
            .unwrap();
        }
        let removal = command_id(
            &books.db,
            OWNER,
            "end_role",
            &format!("remove-{cycle}-{}", assignments.len() - 1),
        );
        removals.push(removal.clone());
        let mut edits = Vec::new();
        for index in 0..2 {
            let key = format!("edit-{cycle}-{index}");
            grant(&books, &key, OWNER, Permission::ChartView);
            edits.push(command_id(&books.db, OWNER, "add_override", &key));
        }
        assert!(edits[0] > edits[1]);
        assignments.clear();
        let mut restorations = Vec::new();
        for index in 0..2 {
            let key = format!("restore-{cycle}-{index}");
            assignments.push(assign_as_owner(&books, &key, SECOND_OWNER, &own));
            restorations.push(command_id(&books.db, OWNER, "assign_role", &key));
        }
        assert!(restorations[0] > restorations[1]);
        cycles.push((edits, restorations));
    }
    for (removal_cycle, removal) in removals.iter().enumerate() {
        for (edit_cycle, (edits, _)) in cycles.iter().enumerate().skip(removal_cycle) {
            for edit in edits {
                for (_, restorations) in cycles.iter().skip(edit_cycle) {
                    for restoration in restorations {
                        expected.push((
                            practice_today(&books.db),
                            removal.clone(),
                            edit.clone(),
                            restoration.clone(),
                        ));
                    }
                }
            }
        }
    }
    assert!(removals[0] > removals[1]);
    let listed = reversals(&books);
    assert_eq!(
        listed
            .into_iter()
            .map(|row| (
                row.day,
                row.removal_command_id,
                row.self_edit_command_id,
                row.reversal_command_id
            ))
            .collect::<Vec<_>>(),
        expected
    );
    let mut statement = books.db.conn().prepare(
        "SELECT DISTINCT received_at FROM command WHERE operation IN ('end_role', 'add_override', 'assign_role')"
    ).unwrap();
    let instants = statement
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(instants, vec![instant_text(now().naive_utc())]);
}

#[test]
fn override_counts_order_users_by_id_regardless_of_grant_order() {
    let books = staffed_books();
    for (key, user_id) in [
        ("dentist", DENTIST),
        ("front", FRONT_DESK),
        ("manager", MANAGER),
    ] {
        add_user(&books, user_id, "fd");
        grant(&books, key, user_id, Permission::PlanWrite);
    }
    let listed = access_review::override_counts(&books.db, &reader(OWNER)).unwrap();
    assert_eq!(
        listed
            .into_iter()
            .map(|row| (row.user_id, row.grants))
            .collect::<Vec<_>>(),
        vec![
            (FRONT_DESK.to_string(), 1),
            (DENTIST.to_string(), 1),
            (MANAGER.to_string(), 1)
        ]
    );
}

#[test]
fn modified_roles_order_by_name_then_id_regardless_of_creation_order() {
    let books = staffed_books();
    for (id, name) in [
        ("middle", "Zulu"),
        ("z-last", "Alpha"),
        ("a-first", "Alpha"),
    ] {
        create_role(&books.db, id, name, &[Permission::PatientView]);
        access::edit_role(
            &books.db,
            &as_user(OWNER, id),
            id,
            &[Permission::PatientView, Permission::ScheduleView],
        )
        .unwrap();
    }
    let listed = access_review::modified_roles(&books.db, &reader(OWNER)).unwrap();
    assert_eq!(
        listed
            .into_iter()
            .map(|row| (row.role_id, row.name))
            .collect::<Vec<_>>(),
        vec![
            ("a-first".to_string(), "Alpha".to_string()),
            ("z-last".to_string(), "Alpha".to_string()),
            ("middle".to_string(), "Zulu".to_string())
        ]
    );
}

#[test]
fn unused_permissions_order_user_groups_by_id_regardless_of_creation_order() {
    let books = staffed_books();
    create_role(&books.db, AUDITED_ROLE, "Audited", &[Permission::PlanWrite]);
    for user_id in [DENTIST, FRONT_DESK, MANAGER] {
        insert_user(&books.db, user_id, user_id);
        assign_role(&books.db, user_id, AUDITED_ROLE, None);
    }
    let listed = access_review::unused_permissions(
        &books.db,
        &reader(OWNER),
        access_review::UNUSED_PERMISSION_DAYS,
    )
    .unwrap();
    assert_eq!(
        listed
            .into_iter()
            .filter(|row| [FRONT_DESK, DENTIST, MANAGER].contains(&row.user_id.as_str()))
            .map(|row| (row.user_id, row.permission))
            .collect::<Vec<_>>(),
        vec![
            (FRONT_DESK.to_string(), Permission::PlanWrite),
            (DENTIST.to_string(), Permission::PlanWrite),
            (MANAGER.to_string(), Permission::PlanWrite)
        ]
    );
}

#[test]
fn monthly_write_offs_order_by_posting_day_then_line_id_regardless_of_posting_order() {
    let books = staffed_books();
    fixture_command(&books, "01JA0000000000000000000201", OWNER);
    let mut entries = Vec::new();
    for day in ["2026-11-20", "2026-11-02", "2026-11-02"] {
        entries.push(post_write_off(
            &books,
            "01JA0000000000000000000201",
            PRAKARI_OFFICE,
            day,
            100,
        ));
    }
    let expected = [1, 2, 0].map(|index| {
        (
            date(if index == 0 {
                "2026-11-20"
            } else {
                "2026-11-02"
            }),
            line_ids(&books, &entries[index])[0],
            entries[index].clone(),
        )
    });
    assert_eq!(
        write_off_review(&books, 2026, 11)
            .into_iter()
            .map(|row| (row.occurred_on, row.journal_line_id, row.entry_id))
            .collect::<Vec<_>>(),
        expected.to_vec()
    );
}
