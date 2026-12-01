use crate::common::*;
use chrono::{FixedOffset, TimeZone};
use prakari::charges::{self, ChargeError};
use prakari::claims;
use prakari::commands::{CommandError, Reader};
use prakari::db::{Clock, Db};
use prakari::journal;
use prakari::membership::{
    self, MembershipAction, MembershipError, MembershipPlanSummary, MembershipTerm,
};
use prakari::patients::{self, NewPatient, NewPerson, NewResponsibleParty};
use prakari::permissions::Permission;
use prakari::receipts::{self, NewPayment, Tender};
use prakari::registration::{self, CoverageOrdinal, NewCoverage, SubscriberRelationship};
use prakari::reports::catalog;
use prakari::reports::model::{Cell, ReportRequest};
use rusqlite::ErrorCode;

const SMILE_CLUB_PLAN: &str = "01JA0000000000000000000M01";
const SMILE_CLUB_SCHEDULE: &str = "01JA0000000000000000000M02";
const MEMB_CODE: &str = "01JA0000000000000000000M10";
const PROPHY_CODE: &str = "01JA0000000000000000000M11";
const EXAM_CODE: &str = "01JA0000000000000000000M12";
const BITEWINGS_CODE: &str = "01JA0000000000000000000M13";
const LIMITED_EXAM_CODE: &str = "01JA0000000000000000000M14";
const CROWN_CODE: &str = "01JA0000000000000000000M15";
const ODD_UP_CODE: &str = "01JA0000000000000000000M16";
const ODD_DOWN_CODE: &str = "01JA0000000000000000000M17";
const MEMB_FEE_CENTS: i64 = 34_900;
const ENROL_DAY: &str = "2026-11-24";

fn denver_noon(day: &str) -> Clock {
    let noon = date(day).and_hms_opt(12, 0, 0).unwrap();
    Clock::Fixed(
        FixedOffset::west_opt(7 * 3600)
            .unwrap()
            .from_local_datetime(&noon)
            .unwrap(),
    )
}

fn add_code(db: &Db, id: &str, code: &str, treatment_area: Option<&str>, standard_fee: i64) {
    execute(
        db,
        "INSERT INTO procedurecode (id, practice_id, code, treatment_area) \
         VALUES (?1, ?2, ?3, ?4)",
        rusqlite::params![id, PRAKARI_PRACTICE, code, treatment_area],
    );
    execute(
        db,
        "INSERT INTO procedurecode_revision (procedure_code_id, edition, effective_from, description) \
         VALUES (?1, 2026, '2026-01-01', ?2)",
        [id, code],
    );
    insert_fee(db, PRACTICE_SCHEDULE, id, Some(standard_fee));
}

fn setup_smile_club(day: &str) -> Books {
    let mut books = books();
    books.db.set_clock(denver_noon(day));
    execute(
        &books.db,
        "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, 'Smile Club')",
        [SMILE_CLUB_SCHEDULE, PRAKARI_PRACTICE],
    );
    add_code(&books.db, MEMB_CODE, "MEMB", Some("none"), MEMB_FEE_CENTS);
    add_code(&books.db, PROPHY_CODE, "D1110", Some("mouth"), 12_000);
    add_code(&books.db, EXAM_CODE, "D0120", None, 6_500);
    add_code(&books.db, BITEWINGS_CODE, "D0274", None, 8_000);
    add_code(&books.db, LIMITED_EXAM_CODE, "D0140", None, 9_000);
    add_code(&books.db, CROWN_CODE, "D2740", Some("tooth"), 145_000);
    for (code_id, plan_fee) in [
        (PROPHY_CODE, 0),
        (EXAM_CODE, 0),
        (BITEWINGS_CODE, 0),
        (LIMITED_EXAM_CODE, 4_000),
    ] {
        insert_fee(&books.db, SMILE_CLUB_SCHEDULE, code_id, Some(plan_fee));
    }
    execute(
        &books.db,
        "INSERT INTO discount_plan \
         (id, practice_id, name, fee_schedule_id, discount_percent, fee_procedure_code_id, fee_provider_id) \
         VALUES (?1, ?2, 'Smile Club', ?3, 20, ?4, ?5)",
        rusqlite::params![
            SMILE_CLUB_PLAN,
            PRAKARI_PRACTICE,
            SMILE_CLUB_SCHEDULE,
            MEMB_CODE,
            PRAKARI_PROVIDER,
        ],
    );
    books
}

fn add_second_patient(db: &Db, key: &str) -> (String, String) {
    let person_id = patients::create_person(
        db,
        &request(&format!("{key}-person"), &format!("{key}-person")),
        &NewPerson {
            first_name: "Elena",
            last_name: "Rivera",
            birth_date: Some(date("1988-05-12")),
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap();
    let patient_id = patients::create_patient(
        db,
        &request(&format!("{key}-patient"), &format!("{key}-patient")),
        &NewPatient {
            practice_id: PRAKARI_PRACTICE,
            person_id: &person_id,
            home_office_id: PRAKARI_OFFICE,
        },
    )
    .unwrap();
    patients::set_responsible_party(
        db,
        &request(&format!("{key}-rp"), &format!("{key}-rp")),
        &NewResponsibleParty {
            patient_id: &patient_id,
            person_id: &person_id,
            effective_from: date("2026-01-01"),
        },
    )
    .unwrap();
    let chart_id: String = db
        .conn()
        .query_row(
            "SELECT id FROM chart WHERE patient_id = ?1 AND role = 'office'",
            [&patient_id],
            |row| row.get(0),
        )
        .unwrap();
    (patient_id, chart_id)
}

fn reader() -> Reader<'static> {
    Reader {
        user_id: PRAKARI_ACTOR,
    }
}

fn account_totals(db: &Db, entry_id: &str, account_id: &str) -> (i64, i64) {
    db.conn()
        .query_row(
            "SELECT COALESCE(SUM(debit_cents), 0), COALESCE(SUM(credit_cents), 0) \
             FROM journal_line WHERE entry_id = ?1 AND account_id = ?2",
            [entry_id, account_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
}

fn entry_id_for_procedure(db: &Db, procedure_id: &str) -> String {
    db.conn()
        .query_row(
            "SELECT entry_id FROM journal_line WHERE procedure_id = ?1 ORDER BY id LIMIT 1",
            [procedure_id],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn a_member_prophy_exam_and_bitewings_charge_nothing_a_limited_exam_takes_the_plan_fee_and_a_crown_takes_20_percent()
 {
    let books = setup_smile_club(ENROL_DAY);
    let enrolled = membership::enrol_membership(
        &books.db,
        &request("enrol-worked", "enrol-worked"),
        &books.patient_id,
        SMILE_CLUB_PLAN,
        PRAKARI_OFFICE,
    )
    .unwrap();
    assert_eq!(enrolled.fee_cents, MEMB_FEE_CENTS);
    receipts::take_payment(
        &books.db,
        &request("pay-memb", "pay-memb"),
        &NewPayment {
            patient_id: &books.patient_id,
            tender: Tender::Card,
            source: None,
            amount_cents: MEMB_FEE_CENTS,
            allocations: None,
        },
    )
    .unwrap();

    let worked = [
        ("prophy", PROPHY_CODE, 12_000, 12_000, 0),
        ("exam", EXAM_CODE, 6_500, 6_500, 0),
        ("bitewings", BITEWINGS_CODE, 8_000, 8_000, 0),
        ("limited", LIMITED_EXAM_CODE, 9_000, 5_000, 4_000),
        ("crown", CROWN_CODE, 145_000, 29_000, 116_000),
    ];
    for (label, code_id, expected_fee, expected_discount, expected_owes) in worked {
        let procedure_id = complete_on(
            &books.db,
            &format!("complete-{label}"),
            &books.chart_id,
            code_id,
            date(ENROL_DAY),
        );
        let entry_id = charges::post_charge(
            &books.db,
            &request(&format!("charge-{label}"), &format!("charge-{label}")),
            &procedure_id,
        )
        .unwrap();
        assert_eq!(
            account_totals(&books.db, &entry_id, PRODUCTION),
            (0, expected_fee),
            "{label} production"
        );
        assert_eq!(
            account_totals(&books.db, &entry_id, DISCOUNT),
            (expected_discount, 0),
            "{label} discount"
        );
        let standing = journal::standing_money_on_procedure(&books.db, &procedure_id).unwrap();
        assert_eq!(standing.receivable_cents, expected_owes, "{label} owes");
    }

    let report = catalog::run_report(
        &books.db,
        &reader(),
        "production",
        &ReportRequest {
            from: Some(date(ENROL_DAY)),
            to: Some(date(ENROL_DAY)),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    let totals = report.totals.as_ref().unwrap();
    assert_eq!(
        totals,
        &vec![
            Cell::Empty,
            Cell::Number(215_400),
            Cell::Number(60_500),
            Cell::Number(154_900),
        ]
    );

    let ledger = receipts::patient_ledger(&books.db, &reader(), &books.patient_id).unwrap();
    assert_eq!(ledger.balance_cents, 120_000);
    let claims_card = claims::patient_claims(&books.db, &reader(), &books.patient_id).unwrap();
    assert_eq!(claims_card.coverages, vec![]);
    assert_eq!(claims_card.claims, vec![]);
}

#[test]
fn percent_discount_rounds_half_to_even_and_respects_annual_max() {
    let books = setup_smile_club(ENROL_DAY);
    add_code(&books.db, ODD_UP_CODE, "D9001", None, 3_335);
    add_code(&books.db, ODD_DOWN_CODE, "D9002", None, 3_325);
    execute(
        &books.db,
        "UPDATE discount_plan SET discount_percent = 10, annual_max_cents = 600 WHERE id = ?1",
        [SMILE_CLUB_PLAN],
    );
    membership::enrol_membership(
        &books.db,
        &request("enrol-round", "enrol-round"),
        &books.patient_id,
        SMILE_CLUB_PLAN,
        PRAKARI_OFFICE,
    )
    .unwrap();

    let up_proc = complete_on(
        &books.db,
        "complete-up",
        &books.chart_id,
        ODD_UP_CODE,
        date(ENROL_DAY),
    );
    let up_entry =
        charges::post_charge(&books.db, &request("charge-up", "charge-up"), &up_proc).unwrap();
    assert_eq!(account_totals(&books.db, &up_entry, DISCOUNT), (334, 0));

    let down_proc = complete_on(
        &books.db,
        "complete-down",
        &books.chart_id,
        ODD_DOWN_CODE,
        date(ENROL_DAY),
    );
    let down_entry = charges::post_charge(
        &books.db,
        &request("charge-down", "charge-down"),
        &down_proc,
    )
    .unwrap();
    assert_eq!(account_totals(&books.db, &down_entry, DISCOUNT), (266, 0));

    let (second_patient, second_chart) = add_second_patient(&books.db, "second-even");
    execute(
        &books.db,
        "UPDATE discount_plan SET annual_max_cents = NULL WHERE id = ?1",
        [SMILE_CLUB_PLAN],
    );
    membership::enrol_membership(
        &books.db,
        &request("enrol-second", "enrol-second"),
        &second_patient,
        SMILE_CLUB_PLAN,
        PRAKARI_OFFICE,
    )
    .unwrap();
    let even_proc = complete_on(
        &books.db,
        "complete-even",
        &second_chart,
        ODD_DOWN_CODE,
        date(ENROL_DAY),
    );
    let even_entry = charges::post_charge(
        &books.db,
        &request("charge-even", "charge-even"),
        &even_proc,
    )
    .unwrap();
    assert_eq!(account_totals(&books.db, &even_entry, DISCOUNT), (332, 0));
}

#[test]
fn enrolling_charges_349_00_as_production_never_discounts_it_and_reads_paid_after_payment_with_renewal_2027_11_24()
 {
    let books = setup_smile_club(ENROL_DAY);
    let before = membership::patient_membership(&books.db, &reader(), &books.patient_id).unwrap();
    assert_eq!(
        before.plans,
        vec![MembershipPlanSummary {
            id: SMILE_CLUB_PLAN.to_string(),
            name: "Smile Club".to_string(),
            fee_cents: Some(MEMB_FEE_CENTS),
            discount_percent: 20,
        }]
    );
    assert_eq!(before.term, None);
    assert_eq!(before.allowed_actions, vec![MembershipAction::Enrol]);

    let enrolled = membership::enrol_membership(
        &books.db,
        &request("enrol-1", "enrol-1"),
        &books.patient_id,
        SMILE_CLUB_PLAN,
        PRAKARI_OFFICE,
    )
    .unwrap();
    assert_eq!(enrolled.plan, "Smile Club");
    assert_eq!(enrolled.from, date("2026-11-24"));
    assert_eq!(enrolled.to, date("2027-11-24"));
    assert_eq!(enrolled.fee_cents, MEMB_FEE_CENTS);

    let replayed = membership::enrol_membership(
        &books.db,
        &request("enrol-1", "enrol-1"),
        &books.patient_id,
        SMILE_CLUB_PLAN,
        PRAKARI_OFFICE,
    )
    .unwrap();
    assert_eq!(replayed, enrolled);
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM discount_plan_subscription"),
        1
    );

    let entry_id = entry_id_for_procedure(&books.db, &enrolled.fee_procedure_id);
    assert_eq!(
        account_totals(&books.db, &entry_id, RECEIVABLE),
        (MEMB_FEE_CENTS, 0)
    );
    assert_eq!(
        account_totals(&books.db, &entry_id, PRODUCTION),
        (0, MEMB_FEE_CENTS)
    );
    assert_eq!(account_totals(&books.db, &entry_id, DISCOUNT), (0, 0));
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM audit_event WHERE action = 'enrol_membership' AND outcome = 'success'"
        ),
        1
    );

    let unpaid = membership::patient_membership(&books.db, &reader(), &books.patient_id).unwrap();
    assert_eq!(
        unpaid.term,
        Some(MembershipTerm {
            plan: "Smile Club".to_string(),
            from: date("2026-11-24"),
            to: Some(date("2027-11-24")),
            fee_open_cents: MEMB_FEE_CENTS,
            charged: true,
        })
    );
    assert_eq!(unpaid.allowed_actions, vec![MembershipAction::Renew]);

    receipts::take_payment(
        &books.db,
        &request("pay-enrol", "pay-enrol"),
        &NewPayment {
            patient_id: &books.patient_id,
            tender: Tender::Card,
            source: None,
            amount_cents: MEMB_FEE_CENTS,
            allocations: None,
        },
    )
    .unwrap();
    let paid = membership::patient_membership(&books.db, &reader(), &books.patient_id).unwrap();
    assert_eq!(
        paid.term,
        Some(MembershipTerm {
            plan: "Smile Club".to_string(),
            from: date("2026-11-24"),
            to: Some(date("2027-11-24")),
            fee_open_cents: 0,
            charged: true,
        })
    );
    assert_eq!(paid.allowed_actions, vec![MembershipAction::Renew]);
}

#[test]
fn renewing_early_starts_on_the_old_end_and_after_a_lapse_on_today() {
    let mut books = setup_smile_club(ENROL_DAY);
    let (lapsed_patient, lapsed_chart) = add_second_patient(&books.db, "lapsed");

    membership::enrol_membership(
        &books.db,
        &request("enrol-early-1", "enrol-early-1"),
        &books.patient_id,
        SMILE_CLUB_PLAN,
        PRAKARI_OFFICE,
    )
    .unwrap();
    membership::enrol_membership(
        &books.db,
        &request("enrol-lapse-1", "enrol-lapse-1"),
        &lapsed_patient,
        SMILE_CLUB_PLAN,
        PRAKARI_OFFICE,
    )
    .unwrap();

    books.db.set_clock(denver_noon("2027-10-01"));
    let renewed_early = membership::enrol_membership(
        &books.db,
        &request("renew-early", "renew-early"),
        &books.patient_id,
        SMILE_CLUB_PLAN,
        PRAKARI_OFFICE,
    )
    .unwrap();
    assert_eq!(renewed_early.from, date("2027-11-24"));
    assert_eq!(renewed_early.to, date("2028-11-24"));
    let early_entry = entry_id_for_procedure(&books.db, &renewed_early.fee_procedure_id);
    assert_eq!(account_totals(&books.db, &early_entry, DISCOUNT), (0, 0));
    assert_eq!(
        journal::standing_money_on_procedure(&books.db, &renewed_early.fee_procedure_id)
            .unwrap()
            .receivable_cents,
        MEMB_FEE_CENTS
    );

    let after_early =
        membership::patient_membership(&books.db, &reader(), &books.patient_id).unwrap();
    assert_eq!(after_early.allowed_actions, vec![]);
    let second_early = membership::enrol_membership(
        &books.db,
        &request("renew-early-twice", "renew-early-twice"),
        &books.patient_id,
        SMILE_CLUB_PLAN,
        PRAKARI_OFFICE,
    );
    assert!(matches!(
        second_early,
        Err(CommandError::Membership(MembershipError::AlreadyRenewed {
            through: Some(through)
        })) if through == date("2028-11-24")
    ));

    books.db.set_clock(denver_noon("2028-01-15"));
    let lapsed_prophy = complete_on(
        &books.db,
        "lapsed-prophy",
        &lapsed_chart,
        PROPHY_CODE,
        date("2028-01-15"),
    );
    let lapsed_charge = charges::post_charge(
        &books.db,
        &request("lapsed-charge", "lapsed-charge"),
        &lapsed_prophy,
    )
    .unwrap();
    assert_eq!(account_totals(&books.db, &lapsed_charge, DISCOUNT), (0, 0));

    let renewed_after_lapse = membership::enrol_membership(
        &books.db,
        &request("renew-lapsed", "renew-lapsed"),
        &lapsed_patient,
        SMILE_CLUB_PLAN,
        PRAKARI_OFFICE,
    )
    .unwrap();
    assert_eq!(renewed_after_lapse.from, date("2028-01-15"));
    assert_eq!(renewed_after_lapse.to, date("2029-01-15"));
}

#[test]
fn coverage_in_force_is_refused_and_charges_nothing() {
    let books = setup_smile_club(ENROL_DAY);
    let carrier_id = "01JA0000000000000000000M50";
    let insurance_plan_id = "01JA0000000000000000000M51";
    execute(
        &books.db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Delta')",
        [carrier_id, PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT INTO insurance_plan (id, practice_id, carrier_id, name) VALUES (?1, ?2, ?3, 'PPO')",
        [insurance_plan_id, PRAKARI_PRACTICE, carrier_id],
    );
    registration::add_coverage(
        &books.db,
        &request("add-cov", "add-cov"),
        &NewCoverage {
            patient_id: &books.patient_id,
            insurance_plan_id,
            subscriber_person_id: &books.person_id,
            subscriber_relationship: SubscriberRelationship::SelfSubscriber,
            member_id: Some("M-1"),
            group_number: None,
            ordinal: CoverageOrdinal::Primary,
            effective_from: date("2026-01-01"),
            demote_existing_primary: false,
        },
    )
    .unwrap();

    let read = membership::patient_membership(&books.db, &reader(), &books.patient_id).unwrap();
    assert_eq!(read.allowed_actions, vec![]);

    let refused = membership::enrol_membership(
        &books.db,
        &request("enrol-insured", "enrol-insured"),
        &books.patient_id,
        SMILE_CLUB_PLAN,
        PRAKARI_OFFICE,
    );
    assert!(matches!(
        refused,
        Err(CommandError::Membership(MembershipError::CoverageInForce))
    ));
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM discount_plan_subscription"),
        0
    );
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM procedure"), 0);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM journal_entry"), 0);

    let (uninsured_patient, _) = add_second_patient(&books.db, "no-fee");
    execute(
        &books.db,
        "DELETE FROM fee WHERE procedure_code_id = ?1",
        [MEMB_CODE],
    );
    let no_fee = membership::enrol_membership(
        &books.db,
        &request("enrol-no-fee", "enrol-no-fee"),
        &uninsured_patient,
        SMILE_CLUB_PLAN,
        PRAKARI_OFFICE,
    );
    assert!(matches!(
        no_fee,
        Err(CommandError::Membership(MembershipError::NoFee { plan_name }))
            if plan_name == "Smile Club"
    ));
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM discount_plan_subscription"),
        0
    );
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM procedure"), 0);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM journal_entry"), 0);

    insert_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        MEMB_CODE,
        Some(MEMB_FEE_CENTS),
    );
    execute(
        &books.db,
        "UPDATE responsible_party SET effective_to = '2026-06-01' WHERE patient_id = ?1",
        [&uninsured_patient],
    );
    let no_rp = membership::enrol_membership(
        &books.db,
        &request("enrol-no-rp", "enrol-no-rp"),
        &uninsured_patient,
        SMILE_CLUB_PLAN,
        PRAKARI_OFFICE,
    );
    assert!(matches!(
        no_rp,
        Err(CommandError::Charge(ChargeError::NoOpenResponsibleParty))
    ));
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM discount_plan_subscription"),
        0
    );
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM procedure"), 0);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM journal_entry"), 0);
}

#[test]
fn money_charge_at_another_office_is_refused_with_one_denied_row() {
    let books = setup_smile_club(ENROL_DAY);
    insert_prakari_chicago_office(&books.db);
    let user_id = "01JA0000000000000000000M60";
    let role_id = "01JA0000000000000000000M61";
    execute(
        &books.db,
        "INSERT INTO user (id, name) VALUES (?1, 'Denver Desk')",
        [user_id],
    );
    execute(
        &books.db,
        "INSERT INTO role (id, name) VALUES (?1, 'Denver Charge')",
        [role_id],
    );
    for permission in ["money.charge", "patient.view"] {
        execute(
            &books.db,
            "INSERT INTO role_permission (role_id, permission) VALUES (?1, ?2)",
            [role_id, permission],
        );
    }
    execute(
        &books.db,
        "INSERT INTO user_role (id, user_id, role_id, office_id, effective_from) \
         VALUES ('01JA0000000000000000000M62', ?1, ?2, ?3, '2026-01-01')",
        [user_id, role_id, PRAKARI_OFFICE],
    );

    let chicago = membership::enrol_membership(
        &books.db,
        &prakari::commands::CommandRequest {
            user_id,
            idempotency_key: "enrol-chicago",
            request_hash: "enrol-chicago",
        },
        &books.patient_id,
        SMILE_CLUB_PLAN,
        PRAKARI_CHICAGO_OFFICE,
    );
    assert!(matches!(
        chicago,
        Err(CommandError::Forbidden {
            permission: Permission::MoneyCharge
        })
    ));
    let denied: Vec<(String, String, Option<String>)> = books
        .db
        .conn()
        .prepare(
            "SELECT action, outcome, permission FROM audit_event \
             WHERE user_id = ?1 ORDER BY position",
        )
        .unwrap()
        .query_map([user_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        denied,
        vec![(
            "enrol_membership".to_string(),
            "denied".to_string(),
            Some("money.charge".to_string()),
        )]
    );
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM discount_plan_subscription"),
        0
    );

    let denver = membership::enrol_membership(
        &books.db,
        &prakari::commands::CommandRequest {
            user_id,
            idempotency_key: "enrol-denver",
            request_hash: "enrol-denver",
        },
        &books.patient_id,
        SMILE_CLUB_PLAN,
        PRAKARI_OFFICE,
    );
    assert!(denver.is_ok());
}

#[test]
fn discount_plan_percent_and_paired_fee_columns_are_enforced_and_foreign_key_indexes_exist() {
    let books = setup_smile_club(ENROL_DAY);
    for bad_percent in [-1_i64, 101_i64] {
        let error = books
            .db
            .conn()
            .execute(
                "INSERT INTO discount_plan (id, practice_id, name, fee_schedule_id, discount_percent) \
                 VALUES (?1, ?2, 'Bad Percent', ?3, ?4)",
                rusqlite::params![
                    format!("01JA0000000000000000000M8{bad_percent}"),
                    PRAKARI_PRACTICE,
                    SMILE_CLUB_SCHEDULE,
                    bad_percent,
                ],
            )
            .unwrap_err();
        assert_eq!(
            error.sqlite_error_code(),
            Some(ErrorCode::ConstraintViolation)
        );
    }

    let code_only = books
        .db
        .conn()
        .execute(
            "INSERT INTO discount_plan (id, practice_id, name, fee_schedule_id, fee_procedure_code_id, fee_provider_id) \
             VALUES ('01JA0000000000000000000M81', ?1, 'Code Only', ?2, ?3, NULL)",
            rusqlite::params![PRAKARI_PRACTICE, SMILE_CLUB_SCHEDULE, MEMB_CODE],
        )
        .unwrap_err();
    assert_eq!(
        code_only.sqlite_error_code(),
        Some(ErrorCode::ConstraintViolation)
    );

    let provider_only = books
        .db
        .conn()
        .execute(
            "INSERT INTO discount_plan (id, practice_id, name, fee_schedule_id, fee_procedure_code_id, fee_provider_id) \
             VALUES ('01JA0000000000000000000M82', ?1, 'Provider Only', ?2, NULL, ?3)",
            rusqlite::params![PRAKARI_PRACTICE, SMILE_CLUB_SCHEDULE, PRAKARI_PROVIDER],
        )
        .unwrap_err();
    assert_eq!(
        provider_only.sqlite_error_code(),
        Some(ErrorCode::ConstraintViolation)
    );

    books
        .db
        .conn()
        .execute(
            "INSERT INTO discount_plan (id, practice_id, name, fee_schedule_id, discount_percent) \
             VALUES ('01JA0000000000000000000M83', ?1, 'Zero Percent', ?2, 0)",
            rusqlite::params![PRAKARI_PRACTICE, SMILE_CLUB_SCHEDULE],
        )
        .unwrap();
    books
        .db
        .conn()
        .execute(
            "INSERT INTO discount_plan (id, practice_id, name, fee_schedule_id, discount_percent) \
             VALUES ('01JA0000000000000000000M84', ?1, 'Full Percent', ?2, 100)",
            rusqlite::params![PRAKARI_PRACTICE, SMILE_CLUB_SCHEDULE],
        )
        .unwrap();

    for (index_name, expected_table, expected_columns) in [
        (
            "discount_plan_fee_procedure_code",
            "discount_plan",
            vec!["fee_procedure_code_id".to_string()],
        ),
        (
            "discount_plan_fee_provider",
            "discount_plan",
            vec!["fee_provider_id".to_string()],
        ),
        (
            "discount_plan_subscription_fee_procedure",
            "discount_plan_subscription",
            vec!["fee_procedure_id".to_string()],
        ),
    ] {
        let table: String = books
            .db
            .conn()
            .query_row(
                "SELECT tbl_name FROM sqlite_master WHERE type = 'index' AND name = ?1",
                [index_name],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(table, expected_table, "{index_name}");
        let columns: Vec<String> = books
            .db
            .conn()
            .prepare(&format!(
                "SELECT name FROM pragma_index_info('{index_name}') ORDER BY seqno"
            ))
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(columns, expected_columns, "{index_name}");
    }
}
