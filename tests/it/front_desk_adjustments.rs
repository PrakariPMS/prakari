use crate::common::*;
use chrono::DateTime;
use prakari::access::{self, RoleAssignment};
use prakari::access_review::{self, AdjustmentKind, AdjustmentReviewLine, ReviewMonth};
use prakari::adjustments::{self, AdjustmentError, NewPatientAdjustment};
use prakari::charges;
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::db::Clock;
use prakari::journal::{self, JournalError, NewEntry, NewLine};
use prakari::local_time::LocalRange;
use prakari::permissions::Permission;
use prakari::receipts;
use prakari::schedule::{self, CancelReason, NewAppointment, ResourceSegment};
use prakari::waitlist_policy::{self, PracticePolicies};

const OWNER: &str = "01JA0000000000000000000070";
const FRONT_DESK: &str = "01JA0000000000000000000074";
const MANAGER: &str = "01JA0000000000000000000077";
const BILLER: &str = "01JA0000000000000000000076";
const DENTIST: &str = "01JA0000000000000000000075";
const DUAL_OFFICE: &str = "01JA000000000000000000007A";
const CHICAGO_FD: &str = "01JA000000000000000000007B";
const DISCOUNT_PLAN: &str = "01JA0000000000000000000082";
const DISCOUNT_SUB: &str = "01JA0000000000000000000083";
const LATE_OPERATORY: &str = "01JA0000000000000000000085";
const LATE_PROVIDER: &str = "01JA0000000000000000000086";

fn clock_at(rfc3339: &str) -> Clock {
    Clock::Fixed(DateTime::parse_from_rfc3339(rfc3339).unwrap())
}

fn req<'a>(user_id: &'a str, key: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id,
        idempotency_key: key,
        request_hash: key,
    }
}

fn reader(user_id: &str) -> Reader<'_> {
    Reader { user_id }
}

fn staffed_books() -> Books {
    let mut books = books();
    books.db.set_clock(clock_at("2026-11-10T18:00:00Z"));
    insert_user_with_template(&books.db, OWNER, "Owner", "own");
    insert_user_with_template(&books.db, FRONT_DESK, "Front Desk", "fd");
    insert_user_with_template(&books.db, MANAGER, "Office Manager", "om");
    insert_user_with_template(&books.db, BILLER, "Biller", "bil");
    insert_user_with_template(&books.db, DENTIST, "Dentist", "dds");
    books
}

fn set_cap(books: &Books, cap_cents: i64) {
    execute(
        &books.db,
        "UPDATE practice SET front_desk_adjustment_cap_cents = ?1 WHERE id = ?2",
        rusqlite::params![cap_cents, PRAKARI_PRACTICE],
    );
}

fn review(books: &Books, year: i32, month: u32) -> Vec<AdjustmentReviewLine> {
    access_review::monthly_write_off_review(
        &books.db,
        &reader(OWNER),
        ReviewMonth::new(year, month).unwrap(),
    )
    .unwrap()
}

fn discount_line_id(books: &Books, entry_id: &str) -> i64 {
    books
        .db
        .conn()
        .query_row(
            "SELECT line.id FROM journal_line line \
             JOIN account ON account.id = line.account_id \
             WHERE line.entry_id = ?1 AND account.role = 'discount'",
            [entry_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn fee_income_line_id(books: &Books, entry_id: &str) -> i64 {
    books
        .db
        .conn()
        .query_row(
            "SELECT line.id FROM journal_line line \
             JOIN account ON account.id = line.account_id \
             WHERE line.entry_id = ?1 AND account.role = 'fee_income'",
            [entry_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn write_off_line_id(books: &Books, entry_id: &str) -> i64 {
    books
        .db
        .conn()
        .query_row(
            "SELECT line.id FROM journal_line line \
             JOIN account ON account.id = line.account_id \
             WHERE line.entry_id = ?1 AND account.role = 'contractual_write_off'",
            [entry_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn audit_outcomes(
    books: &Books,
    user_id: &str,
    action: &str,
) -> Vec<(String, Option<String>, Option<String>)> {
    books
        .db
        .conn()
        .prepare(
            "SELECT outcome, permission, reason FROM audit_event \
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

fn adjustment_count(books: &Books) -> i64 {
    books
        .db
        .conn()
        .query_row("SELECT COUNT(*) FROM patient_adjustment", [], |row| {
            row.get(0)
        })
        .unwrap()
}

fn index_columns(books: &Books, index_name: &str) -> Vec<String> {
    books
        .db
        .conn()
        .prepare("SELECT name FROM pragma_index_info(?1) ORDER BY seqno")
        .unwrap()
        .query_map([index_name], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn patient_adjustment_schema_enforces_checks_indexes_and_immutability() {
    let books = staffed_books();
    assert_eq!(
        index_columns(&books, "patient_adjustment_entry"),
        vec!["entry_id".to_string()]
    );
    assert_eq!(
        index_columns(&books, "patient_adjustment_patient"),
        vec!["patient_id".to_string()]
    );
    assert_eq!(
        index_columns(&books, "patient_adjustment_office"),
        vec!["office_id".to_string()]
    );
    assert_eq!(
        index_columns(&books, "patient_adjustment_command"),
        vec!["command_id".to_string()]
    );
    let unique: i64 = books
        .db
        .conn()
        .query_row(
            "SELECT \"unique\" FROM pragma_index_list('patient_adjustment') \
             WHERE name = 'patient_adjustment_entry'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(unique, 1);

    let entry_id = adjustments::post_patient_adjustment(
        &books.db,
        &req(FRONT_DESK, "seed-adj"),
        &NewPatientAdjustment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            amount_cents: 1_000,
            reason: "Courtesy credit",
        },
    )
    .unwrap();
    let (adjustment_id, command_id): (String, String) = books
        .db
        .conn()
        .query_row(
            "SELECT id, command_id FROM patient_adjustment WHERE entry_id = ?1",
            [&entry_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();

    let extra_entry = journal::post_entry(
        &books.db,
        &NewEntry {
            practice_id: PRAKARI_PRACTICE,
            occurred_on: date("2026-11-10"),
            command_id: &command_id,
            lines: &[
                NewLine {
                    chart_id: Some(&books.chart_id),
                    ..NewLine::debit(DISCOUNT, PRAKARI_OFFICE, 500)
                },
                NewLine {
                    chart_id: Some(&books.chart_id),
                    responsible_person_id: Some(&books.person_id),
                    ..NewLine::credit(RECEIVABLE, PRAKARI_OFFICE, 500)
                },
            ],
        },
    )
    .unwrap();

    for (id, entry, amount, reason, front_desk) in [
        ("bad-zero", extra_entry.as_str(), 0, "Zero amount", 1),
        ("bad-blank", extra_entry.as_str(), 500, "   ", 1),
        ("bad-trim", extra_entry.as_str(), 500, " padded ", 1),
        ("bad-flag", extra_entry.as_str(), 500, "Invalid flag", 2),
        ("bad-dup", entry_id.as_str(), 500, "Duplicate entry", 1),
    ] {
        let outcome = books.db.conn().execute(
            "INSERT INTO patient_adjustment \
             (id, entry_id, patient_id, office_id, amount_cents, reason, front_desk, command_id) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            rusqlite::params![
                id,
                entry,
                &books.patient_id,
                PRAKARI_OFFICE,
                amount,
                reason,
                front_desk,
                &command_id,
            ],
        );
        assert!(outcome.is_err(), "expected schema refusal for {id}");
    }

    let update_err = books
        .db
        .conn()
        .execute(
            "UPDATE patient_adjustment SET front_desk = 0 WHERE id = ?1",
            [&adjustment_id],
        )
        .unwrap_err()
        .to_string();
    assert!(update_err.contains("immutable"), "{update_err}");

    let delete_err = books
        .db
        .conn()
        .execute(
            "DELETE FROM patient_adjustment WHERE id = ?1",
            [&adjustment_id],
        )
        .unwrap_err()
        .to_string();
    assert!(delete_err.contains("immutable"), "{delete_err}");
}

#[test]
fn a_front_desk_adjustment_within_the_cap_posts_and_appears_tagged_front_desk_on_the_monthly_review()
 {
    let books = staffed_books();
    let credit_entry = adjustments::post_patient_adjustment(
        &books.db,
        &req(FRONT_DESK, "fd-at-cap"),
        &NewPatientAdjustment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            amount_cents: 2_500,
            reason: "  Courtesy adjustment at cap  ",
        },
    )
    .unwrap();
    let debit_entry = adjustments::post_patient_adjustment(
        &books.db,
        &req(FRONT_DESK, "fd-debit"),
        &NewPatientAdjustment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            amount_cents: -1_500,
            reason: "Returned check fee",
        },
    )
    .unwrap();

    let replayed = adjustments::post_patient_adjustment(
        &books.db,
        &req(FRONT_DESK, "fd-at-cap"),
        &NewPatientAdjustment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            amount_cents: 2_500,
            reason: "  Courtesy adjustment at cap  ",
        },
    )
    .unwrap();
    assert_eq!(replayed, credit_entry);

    let reused = adjustments::post_patient_adjustment(
        &books.db,
        &CommandRequest {
            user_id: FRONT_DESK,
            idempotency_key: "fd-at-cap",
            request_hash: "different-hash",
        },
        &NewPatientAdjustment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            amount_cents: 1_000,
            reason: "Other",
        },
    );
    assert!(matches!(
        reused,
        Err(CommandError::IdempotencyKeyReused { .. })
    ));

    let unbalanced: i64 = books
        .db
        .conn()
        .query_row("SELECT COUNT(*) FROM unbalanced_entries", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(unbalanced, 0);

    let balances = receipts::family_balances(&books.db, &reader(OWNER), PRAKARI_PRACTICE).unwrap();
    assert_eq!(balances.len(), 1);
    assert_eq!(balances[0].responsible_person_id, books.person_id);
    assert_eq!(balances[0].balance_cents, -1_000);

    let stored_reason: String = books
        .db
        .conn()
        .query_row(
            "SELECT reason FROM patient_adjustment WHERE entry_id = ?1",
            [&credit_entry],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored_reason, "Courtesy adjustment at cap");

    assert_eq!(
        audit_outcomes(&books, FRONT_DESK, "post_patient_adjustment"),
        vec![
            (
                "success".to_string(),
                None,
                Some("Courtesy adjustment at cap".to_string()),
            ),
            (
                "success".to_string(),
                None,
                Some("Returned check fee".to_string()),
            ),
            ("failed".to_string(), None, None),
        ]
    );

    let listed = review(&books, 2026, 11);
    assert_eq!(
        listed,
        vec![
            AdjustmentReviewLine {
                journal_line_id: discount_line_id(&books, &credit_entry),
                entry_id: credit_entry,
                kind: AdjustmentKind::PatientAdjustment,
                front_desk: true,
                amount_cents: 2_500,
                patient_id: Some(books.patient_id.clone()),
                posted_by: FRONT_DESK.to_string(),
                office_id: PRAKARI_OFFICE.to_string(),
                occurred_on: date("2026-11-10"),
            },
            AdjustmentReviewLine {
                journal_line_id: discount_line_id(&books, &debit_entry),
                entry_id: debit_entry,
                kind: AdjustmentKind::PatientAdjustment,
                front_desk: true,
                amount_cents: -1_500,
                patient_id: Some(books.patient_id.clone()),
                posted_by: FRONT_DESK.to_string(),
                office_id: PRAKARI_OFFICE.to_string(),
                occurred_on: date("2026-11-10"),
            },
        ]
    );

    let fd_assignment: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM user_role WHERE user_id = ?1 AND effective_to IS NULL",
            [FRONT_DESK],
            |row| row.get(0),
        )
        .unwrap();
    access::end_role(&books.db, &req(OWNER, "revoke-fd"), &fd_assignment).unwrap();
    let replay_after_revoke = adjustments::post_patient_adjustment(
        &books.db,
        &req(FRONT_DESK, "fd-at-cap"),
        &NewPatientAdjustment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            amount_cents: 2_500,
            reason: "  Courtesy adjustment at cap  ",
        },
    );
    assert!(matches!(
        replay_after_revoke,
        Err(CommandError::Forbidden {
            permission: Permission::MoneyAdjust
        })
    ));
}

#[test]
fn a_front_desk_adjustment_one_cent_over_the_cap_is_refused_and_never_appears_on_the_review() {
    let books = staffed_books();
    for (key, amount, patient_id, office_id) in [
        ("over-pos", 2_501, books.patient_id.as_str(), PRAKARI_OFFICE),
        (
            "over-neg",
            -2_501,
            books.patient_id.as_str(),
            PRAKARI_OFFICE,
        ),
        (
            "over-unknown-patient",
            2_501,
            "unknown-patient",
            PRAKARI_OFFICE,
        ),
        (
            "over-unknown-office",
            2_501,
            books.patient_id.as_str(),
            "unknown-office",
        ),
    ] {
        let refused = adjustments::post_patient_adjustment(
            &books.db,
            &req(FRONT_DESK, key),
            &NewPatientAdjustment {
                patient_id,
                office_id,
                amount_cents: amount,
                reason: "Over cap",
            },
        );
        assert!(
            matches!(
                refused,
                Err(CommandError::Forbidden {
                    permission: Permission::MoneyAdjust
                })
            ),
            "expected Forbidden MoneyAdjust for {key}, got {refused:?}"
        );
    }

    set_cap(&books, 0);
    let zero_cap_refused = adjustments::post_patient_adjustment(
        &books.db,
        &req(FRONT_DESK, "zero-cap"),
        &NewPatientAdjustment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            amount_cents: 1,
            reason: "One cent with cap disabled",
        },
    );
    assert!(matches!(
        zero_cap_refused,
        Err(CommandError::Forbidden {
            permission: Permission::MoneyAdjust
        })
    ));

    assert_eq!(adjustment_count(&books), 0);
    let command_count: i64 = books
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM command WHERE operation = 'post_patient_adjustment'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(command_count, 0);
    assert_eq!(
        audit_outcomes(&books, FRONT_DESK, "post_patient_adjustment"),
        vec![("denied".to_string(), Some("money.adjust".to_string()), None); 5]
    );
    assert!(review(&books, 2026, 11).is_empty());
}

#[test]
fn an_office_manager_and_biller_adjustment_are_uncapped_and_appear_untagged_on_the_monthly_review()
{
    let books = staffed_books();
    set_cap(&books, 0);
    let om_entry = adjustments::post_patient_adjustment(
        &books.db,
        &req(MANAGER, "om-adj"),
        &NewPatientAdjustment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            amount_cents: 10_000,
            reason: "Manager courtesy write-off",
        },
    )
    .unwrap();
    let bil_entry = adjustments::post_patient_adjustment(
        &books.db,
        &req(BILLER, "bil-adj"),
        &NewPatientAdjustment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            amount_cents: 5_000,
            reason: "Billing adjustment",
        },
    )
    .unwrap();

    assert_eq!(
        review(&books, 2026, 11),
        vec![
            AdjustmentReviewLine {
                journal_line_id: discount_line_id(&books, &om_entry),
                entry_id: om_entry,
                kind: AdjustmentKind::PatientAdjustment,
                front_desk: false,
                amount_cents: 10_000,
                patient_id: Some(books.patient_id.clone()),
                posted_by: MANAGER.to_string(),
                office_id: PRAKARI_OFFICE.to_string(),
                occurred_on: date("2026-11-10"),
            },
            AdjustmentReviewLine {
                journal_line_id: discount_line_id(&books, &bil_entry),
                entry_id: bil_entry,
                kind: AdjustmentKind::PatientAdjustment,
                front_desk: false,
                amount_cents: 5_000,
                patient_id: Some(books.patient_id.clone()),
                posted_by: BILLER.to_string(),
                office_id: PRAKARI_OFFICE.to_string(),
                occurred_on: date("2026-11-10"),
            },
        ]
    );
}

#[test]
fn a_user_holding_front_desk_and_office_manager_at_different_offices_is_capped_only_where_front_desk_is_their_only_grant()
 {
    let books = staffed_books();
    insert_prakari_chicago_office(&books.db);
    insert_user(&books.db, DUAL_OFFICE, "Dual Office");
    assign_template(&books.db, DUAL_OFFICE, "fd", None);
    assign_template(&books.db, DUAL_OFFICE, "om", Some(PRAKARI_CHICAGO_OFFICE));

    let denver_over = adjustments::post_patient_adjustment(
        &books.db,
        &req(DUAL_OFFICE, "denver-over"),
        &NewPatientAdjustment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            amount_cents: 2_501,
            reason: "Over cap at Denver",
        },
    );
    assert!(matches!(
        denver_over,
        Err(CommandError::Forbidden {
            permission: Permission::MoneyAdjust
        })
    ));

    let denver_ok = adjustments::post_patient_adjustment(
        &books.db,
        &req(DUAL_OFFICE, "denver-ok"),
        &NewPatientAdjustment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            amount_cents: 2_500,
            reason: "Within cap at Denver",
        },
    )
    .unwrap();
    let chicago_ok = adjustments::post_patient_adjustment(
        &books.db,
        &req(DUAL_OFFICE, "chicago-ok"),
        &NewPatientAdjustment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_CHICAGO_OFFICE,
            amount_cents: 10_000,
            reason: "Uncapped at Chicago",
        },
    )
    .unwrap();

    let listed = review(&books, 2026, 11);
    assert_eq!(
        listed
            .iter()
            .map(|line| (
                line.entry_id.as_str(),
                line.office_id.as_str(),
                line.front_desk,
                line.amount_cents
            ))
            .collect::<Vec<_>>(),
        vec![
            (denver_ok.as_str(), PRAKARI_OFFICE, true, 2_500),
            (chicago_ok.as_str(), PRAKARI_CHICAGO_OFFICE, false, 10_000),
        ]
    );
}

#[test]
fn promoting_a_front_desk_user_to_office_manager_keeps_earlier_adjustments_tagged_front_desk() {
    let mut books = staffed_books();
    let before_promotion = adjustments::post_patient_adjustment(
        &books.db,
        &req(FRONT_DESK, "before-promo"),
        &NewPatientAdjustment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            amount_cents: 1_200,
            reason: "Posted while front desk",
        },
    )
    .unwrap();

    books.db.set_clock(clock_at("2026-11-12T18:00:00Z"));
    let fd_assignment: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM user_role WHERE user_id = ?1 AND effective_to IS NULL",
            [FRONT_DESK],
            |row| row.get(0),
        )
        .unwrap();
    access::end_role(&books.db, &req(OWNER, "end-fd"), &fd_assignment).unwrap();
    let om_role = template_role(&books.db, "om");
    access::assign_role(
        &books.db,
        &req(OWNER, "promote-om"),
        &RoleAssignment {
            user_id: FRONT_DESK,
            role_id: &om_role,
            office_id: None,
        },
    )
    .unwrap();

    let after_promotion = adjustments::post_patient_adjustment(
        &books.db,
        &req(FRONT_DESK, "after-promo"),
        &NewPatientAdjustment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            amount_cents: 8_000,
            reason: "Posted after promotion",
        },
    )
    .unwrap();

    let listed = review(&books, 2026, 11);
    assert_eq!(
        listed
            .iter()
            .map(|line| (line.entry_id.as_str(), line.front_desk, line.amount_cents))
            .collect::<Vec<_>>(),
        vec![
            (before_promotion.as_str(), true, 1_200),
            (after_promotion.as_str(), false, 8_000),
        ]
    );
}

#[test]
fn adjustments_in_other_months_including_office_local_boundaries_do_not_appear() {
    let mut books = staffed_books();

    books.db.set_clock(clock_at("2026-11-01T02:00:00Z"));
    let oct_local = adjustments::post_patient_adjustment(
        &books.db,
        &req(FRONT_DESK, "oct-local"),
        &NewPatientAdjustment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            amount_cents: 500,
            reason: "Late October evening in Denver",
        },
    )
    .unwrap();

    books.db.set_clock(clock_at("2026-11-15T18:00:00Z"));
    let mid_nov = adjustments::post_patient_adjustment(
        &books.db,
        &req(FRONT_DESK, "mid-nov"),
        &NewPatientAdjustment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            amount_cents: 1_000,
            reason: "Mid November front desk",
        },
    )
    .unwrap();

    books.db.set_clock(clock_at("2026-12-01T02:00:00Z"));
    let nov_end_local = adjustments::post_patient_adjustment(
        &books.db,
        &req(MANAGER, "nov-end-local"),
        &NewPatientAdjustment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            amount_cents: 2_000,
            reason: "Late November evening in Denver",
        },
    )
    .unwrap();

    books.db.set_clock(clock_at("2026-12-01T07:00:00Z"));
    let dec_local = adjustments::post_patient_adjustment(
        &books.db,
        &req(FRONT_DESK, "dec-local"),
        &NewPatientAdjustment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            amount_cents: 700,
            reason: "First day of December in Denver",
        },
    )
    .unwrap();

    assert_eq!(
        review(&books, 2026, 10)
            .iter()
            .map(|line| (line.entry_id.as_str(), line.occurred_on, line.front_desk))
            .collect::<Vec<_>>(),
        vec![(oct_local.as_str(), date("2026-10-31"), true)]
    );
    assert_eq!(
        review(&books, 2026, 11)
            .iter()
            .map(|line| (line.entry_id.as_str(), line.occurred_on, line.front_desk))
            .collect::<Vec<_>>(),
        vec![
            (mid_nov.as_str(), date("2026-11-15"), true),
            (nov_end_local.as_str(), date("2026-11-30"), false),
        ]
    );
    assert_eq!(
        review(&books, 2026, 12)
            .iter()
            .map(|line| (line.entry_id.as_str(), line.occurred_on, line.front_desk))
            .collect::<Vec<_>>(),
        vec![(dec_local.as_str(), date("2026-12-01"), true)]
    );
}

#[test]
fn reversing_a_front_desk_adjustment_appears_as_a_negative_front_desk_line_by_the_reverser() {
    let mut books = staffed_books();
    let same_day = adjustments::post_patient_adjustment(
        &books.db,
        &req(FRONT_DESK, "fd-same-day"),
        &NewPatientAdjustment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            amount_cents: 2_000,
            reason: "Same-day typo",
        },
    )
    .unwrap();
    let fd_reversal = journal::reverse_entry(
        &books.db,
        &req(FRONT_DESK, "fd-reverse-own"),
        &same_day,
        date("2026-11-10"),
    )
    .unwrap();

    let next_day_target = adjustments::post_patient_adjustment(
        &books.db,
        &req(FRONT_DESK, "fd-next-day"),
        &NewPatientAdjustment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            amount_cents: 1_500,
            reason: "Reviewed next day",
        },
    )
    .unwrap();

    books.db.set_clock(clock_at("2026-11-11T18:00:00Z"));
    let fd_next_day_refused = journal::reverse_entry(
        &books.db,
        &req(FRONT_DESK, "fd-reverse-late"),
        &next_day_target,
        date("2026-11-11"),
    );
    assert!(matches!(
        fd_next_day_refused,
        Err(CommandError::Forbidden {
            permission: Permission::MoneyReverseAny
        })
    ));
    let om_reversal = journal::reverse_entry(
        &books.db,
        &req(MANAGER, "om-reverse"),
        &next_day_target,
        date("2026-11-11"),
    )
    .unwrap();

    let listed = review(&books, 2026, 11);
    assert_eq!(
        listed
            .iter()
            .map(|line| (
                line.entry_id.as_str(),
                line.kind,
                line.front_desk,
                line.amount_cents,
                line.posted_by.as_str(),
                line.occurred_on,
            ))
            .collect::<Vec<_>>(),
        vec![
            (
                same_day.as_str(),
                AdjustmentKind::PatientAdjustment,
                true,
                2_000,
                FRONT_DESK,
                date("2026-11-10"),
            ),
            (
                fd_reversal.as_str(),
                AdjustmentKind::PatientAdjustment,
                true,
                -2_000,
                FRONT_DESK,
                date("2026-11-10"),
            ),
            (
                next_day_target.as_str(),
                AdjustmentKind::PatientAdjustment,
                true,
                1_500,
                FRONT_DESK,
                date("2026-11-10"),
            ),
            (
                om_reversal.as_str(),
                AdjustmentKind::PatientAdjustment,
                true,
                -1_500,
                MANAGER,
                date("2026-11-11"),
            ),
        ]
    );
}

#[test]
fn monthly_review_combines_write_offs_adjustments_and_fee_waivers_while_excluding_discount_plan_charges()
 {
    let mut books = staffed_books();
    insert_fee(&books.db, PLAN_SCHEDULE, CODE, Some(8_000));
    execute(
        &books.db,
        "INSERT INTO discount_plan (id, practice_id, name, fee_schedule_id) \
         VALUES (?1, ?2, 'Smile Club', ?3)",
        rusqlite::params![DISCOUNT_PLAN, PRAKARI_PRACTICE, PLAN_SCHEDULE],
    );
    execute(
        &books.db,
        "INSERT INTO discount_plan_subscription \
         (id, chart_id, discount_plan_id, effective_from) \
         VALUES (?1, ?2, ?3, '2026-01-01')",
        rusqlite::params![DISCOUNT_SUB, &books.chart_id, DISCOUNT_PLAN],
    );
    let procedure_id = complete_on(
        &books.db,
        "complete-crown",
        &books.chart_id,
        CODE,
        date("2026-11-10"),
    );
    charges::post_charge(&books.db, &req(FRONT_DESK, "charge-crown"), &procedure_id).unwrap();

    execute(
        &books.db,
        "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES ('01JA0000000000000000000201', ?1, 'fixture', 'wo', 'wo', '', '2026-11-10T18:00:00.000Z')",
        [BILLER],
    );
    let write_off_entry = journal::post_entry(
        &books.db,
        &NewEntry {
            practice_id: PRAKARI_PRACTICE,
            occurred_on: date("2026-11-10"),
            command_id: "01JA0000000000000000000201",
            lines: &[
                NewLine {
                    chart_id: Some(&books.chart_id),
                    responsible_person_id: Some(&books.person_id),
                    ..NewLine::debit(WRITE_OFF, PRAKARI_OFFICE, 3_000)
                },
                NewLine {
                    chart_id: Some(&books.chart_id),
                    responsible_person_id: Some(&books.person_id),
                    ..NewLine::credit(RECEIVABLE, PRAKARI_OFFICE, 3_000)
                },
            ],
        },
    )
    .unwrap();

    let fd_entry = adjustments::post_patient_adjustment(
        &books.db,
        &req(FRONT_DESK, "fd-mix"),
        &NewPatientAdjustment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            amount_cents: 2_000,
            reason: "Front desk courtesy",
        },
    )
    .unwrap();

    let om_entry = adjustments::post_patient_adjustment(
        &books.db,
        &req(MANAGER, "om-mix"),
        &NewPatientAdjustment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            amount_cents: 6_000,
            reason: "Manager write-off",
        },
    )
    .unwrap();

    waitlist_policy::set_practice_policies(
        &books.db,
        &req(MANAGER, "set-policy"),
        &PracticePolicies {
            late_cancel_hours: 24,
            late_cancel_fee_cents: 7_500,
            late_cancel_fee_code: "D9986".to_string(),
            long_visit_threshold_minutes: 120,
            long_visit_deposit_cents: 0,
            forbid_delete_finalized_perio: false,
        },
    )
    .unwrap();
    insert_prakari_operatory(&books.db, LATE_OPERATORY, PRAKARI_OFFICE);
    insert_prakari_provider(&books.db, LATE_PROVIDER);
    make_dentist(&books.db, LATE_PROVIDER);
    insert_prakari_provider_office(&books.db, LATE_PROVIDER, PRAKARI_OFFICE, "2020-01-01", None);
    for weekday in 0..=6 {
        insert_prakari_availability_rule(
            &books.db,
            &WeeklyRule {
                office_id: PRAKARI_OFFICE,
                operatory_id: Some(LATE_OPERATORY),
                provider_id: None,
                weekday,
                start_time: "08:00",
                end_time: "18:00",
                effective_from: "2020-01-01",
                effective_to: None,
            },
        );
        insert_prakari_availability_rule(
            &books.db,
            &WeeklyRule {
                office_id: PRAKARI_OFFICE,
                operatory_id: None,
                provider_id: Some(LATE_PROVIDER),
                weekday,
                start_time: "08:00",
                end_time: "18:00",
                effective_from: "2020-01-01",
                effective_to: None,
            },
        );
    }
    let visit = LocalRange {
        starts_local: Some("2026-11-11T09:00:00"),
        ends_local: Some("2026-11-11T10:00:00"),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    let booked = schedule::book_appointment(
        &books.db,
        &req(FRONT_DESK, "book-late"),
        &NewAppointment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            visit,
            operatory: Some(ResourceSegment {
                resource_id: LATE_OPERATORY,
                range: visit,
            }),
            dentist: Some(ResourceSegment {
                resource_id: LATE_PROVIDER,
                range: visit,
            }),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap();
    books.db.set_clock(clock_at("2026-11-11T12:00:00Z"));
    let cancelled = schedule::cancel_appointment_detail(
        &books.db,
        &req(FRONT_DESK, "cancel-late"),
        &booked.appointment_id,
        Some(CancelReason::Illness),
    )
    .unwrap();
    let fee_id = cancelled.late_cancel_fee_id.unwrap();
    let waived = waitlist_policy::waive_late_cancel_fee(
        &books.db,
        &req(MANAGER, "waive-late"),
        &fee_id,
        "Medical emergency",
    )
    .unwrap();
    let waive_entry = waived.waive_journal_entry_id.unwrap();

    assert_eq!(
        review(&books, 2026, 11),
        vec![
            AdjustmentReviewLine {
                journal_line_id: write_off_line_id(&books, &write_off_entry),
                entry_id: write_off_entry,
                kind: AdjustmentKind::ContractualWriteOff,
                front_desk: false,
                amount_cents: 3_000,
                patient_id: Some(books.patient_id.clone()),
                posted_by: BILLER.to_string(),
                office_id: PRAKARI_OFFICE.to_string(),
                occurred_on: date("2026-11-10"),
            },
            AdjustmentReviewLine {
                journal_line_id: discount_line_id(&books, &fd_entry),
                entry_id: fd_entry,
                kind: AdjustmentKind::PatientAdjustment,
                front_desk: true,
                amount_cents: 2_000,
                patient_id: Some(books.patient_id.clone()),
                posted_by: FRONT_DESK.to_string(),
                office_id: PRAKARI_OFFICE.to_string(),
                occurred_on: date("2026-11-10"),
            },
            AdjustmentReviewLine {
                journal_line_id: discount_line_id(&books, &om_entry),
                entry_id: om_entry,
                kind: AdjustmentKind::PatientAdjustment,
                front_desk: false,
                amount_cents: 6_000,
                patient_id: Some(books.patient_id.clone()),
                posted_by: MANAGER.to_string(),
                office_id: PRAKARI_OFFICE.to_string(),
                occurred_on: date("2026-11-10"),
            },
            AdjustmentReviewLine {
                journal_line_id: fee_income_line_id(&books, &waive_entry),
                entry_id: waive_entry,
                kind: AdjustmentKind::PatientAdjustment,
                front_desk: false,
                amount_cents: 7_500,
                patient_id: Some(books.patient_id.clone()),
                posted_by: MANAGER.to_string(),
                office_id: PRAKARI_OFFICE.to_string(),
                occurred_on: date("2026-11-11"),
            },
        ]
    );
}

#[test]
fn post_patient_adjustment_enforces_permissions_validation_and_period_close() {
    let books = staffed_books();
    insert_prakari_chicago_office(&books.db);
    insert_user(&books.db, CHICAGO_FD, "Chicago Front Desk");
    assign_template(&books.db, CHICAGO_FD, "fd", Some(PRAKARI_CHICAGO_OFFICE));

    for (user_id, key, patient_id, office_id) in [
        (
            DENTIST,
            "dds-real",
            books.patient_id.as_str(),
            PRAKARI_OFFICE,
        ),
        (DENTIST, "dds-unknown", "unknown-patient", "unknown-office"),
        (OWNER, "own-real", books.patient_id.as_str(), PRAKARI_OFFICE),
        (
            CHICAGO_FD,
            "chi-at-denver",
            books.patient_id.as_str(),
            PRAKARI_OFFICE,
        ),
    ] {
        let refused = adjustments::post_patient_adjustment(
            &books.db,
            &req(user_id, key),
            &NewPatientAdjustment {
                patient_id,
                office_id,
                amount_cents: 500,
                reason: "Not permitted",
            },
        );
        assert!(matches!(
            refused,
            Err(CommandError::Forbidden {
                permission: Permission::MoneyAdjust
            })
        ));
    }
    assert_eq!(
        audit_outcomes(&books, DENTIST, "post_patient_adjustment"),
        vec![("denied".to_string(), Some("money.adjust".to_string()), None); 2]
    );
    assert_eq!(
        audit_outcomes(&books, CHICAGO_FD, "post_patient_adjustment"),
        vec![("denied".to_string(), Some("money.adjust".to_string()), None)]
    );

    assert!(matches!(
        adjustments::post_patient_adjustment(
            &books.db,
            &req(FRONT_DESK, "zero"),
            &NewPatientAdjustment {
                patient_id: &books.patient_id,
                office_id: PRAKARI_OFFICE,
                amount_cents: 0,
                reason: "Zero",
            },
        ),
        Err(CommandError::Adjustment(AdjustmentError::AmountZero))
    ));
    assert!(matches!(
        adjustments::post_patient_adjustment(
            &books.db,
            &req(MANAGER, "min-overflow"),
            &NewPatientAdjustment {
                patient_id: &books.patient_id,
                office_id: PRAKARI_OFFICE,
                amount_cents: i64::MIN,
                reason: "Overflow",
            },
        ),
        Err(CommandError::Adjustment(AdjustmentError::AmountOverflow))
    ));
    assert!(matches!(
        adjustments::post_patient_adjustment(
            &books.db,
            &req(FRONT_DESK, "blank-reason"),
            &NewPatientAdjustment {
                patient_id: &books.patient_id,
                office_id: PRAKARI_OFFICE,
                amount_cents: 500,
                reason: "   ",
            },
        ),
        Err(CommandError::Adjustment(AdjustmentError::ReasonRequired))
    ));
    assert!(matches!(
        adjustments::post_patient_adjustment(
            &books.db,
            &req(MANAGER, "bad-office"),
            &NewPatientAdjustment {
                patient_id: &books.patient_id,
                office_id: "unknown-office",
                amount_cents: 500,
                reason: "Bad office",
            },
        ),
        Err(CommandError::Adjustment(AdjustmentError::UnknownOffice))
    ));
    assert!(matches!(
        adjustments::post_patient_adjustment(
            &books.db,
            &req(MANAGER, "bad-patient"),
            &NewPatientAdjustment {
                patient_id: "unknown-patient",
                office_id: PRAKARI_OFFICE,
                amount_cents: 500,
                reason: "Bad patient",
            },
        ),
        Err(CommandError::Adjustment(AdjustmentError::UnknownPatient))
    ));

    let (eie_patient, _) = new_patient(&books.db, "eie", "Wrong", "Record");
    execute(
        &books.db,
        "UPDATE patient SET record_state = 'entered_in_error' WHERE id = ?1",
        [&eie_patient],
    );
    assert!(matches!(
        adjustments::post_patient_adjustment(
            &books.db,
            &req(MANAGER, "eie-patient"),
            &NewPatientAdjustment {
                patient_id: &eie_patient,
                office_id: PRAKARI_OFFICE,
                amount_cents: 500,
                reason: "Entered in error",
            },
        ),
        Err(CommandError::Adjustment(AdjustmentError::UnknownPatient))
    ));

    journal::close_period(
        &books.db,
        &req(OWNER, "close-period"),
        PRAKARI_PRACTICE,
        date("2026-11-10"),
    )
    .unwrap();
    assert!(matches!(
        adjustments::post_patient_adjustment(
            &books.db,
            &req(FRONT_DESK, "closed-day"),
            &NewPatientAdjustment {
                patient_id: &books.patient_id,
                office_id: PRAKARI_OFFICE,
                amount_cents: 500,
                reason: "In closed period",
            },
        ),
        Err(CommandError::Journal(JournalError::PeriodClosed { .. }))
    ));
    assert_eq!(adjustment_count(&books), 0);
}
