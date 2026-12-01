use crate::common::*;
use chrono::{FixedOffset, NaiveDate, TimeZone};
use prakari::charges;
use prakari::claims::{self, ClaimAllocation, InsurerPaymentMethod, NewClaim, NewInsuranceReceipt};
use prakari::commands::CommandError;
use prakari::db::{Clock, Db};
use prakari::journal;
use prakari::patients::{self, NewPatient, NewPerson};
use prakari::payment_plans::{
    self, InstallmentKind, InstallmentStanding, NewPaymentPlan, PaymentPlanError, PlanAction,
};
use prakari::permissions::Permission;
use prakari::receipts::{self, NewPayment, Tender};

const BANK: &str = "01JA0000000000000000000121";
const UNAPPLIED_PAYER_FUNDS: &str = "01JA0000000000000000000122";
const OFFICE_MANAGER: &str = "01JA0000000000000000000161";
const HYGIENIST: &str = "01JA0000000000000000000162";
const CHICAGO_FD: &str = "01JA0000000000000000000163";
const MISSING_ID: &str = "01JA00000000000000000009ZZ";
const CARRIER: &str = "01JA0000000000000000000210";
const INSURANCE_PLAN: &str = "01JA0000000000000000000211";
const COVERAGE: &str = "01JA0000000000000000000212";

fn plan_books() -> Books {
    let books = books();
    for (id, role) in [
        (BANK, "bank"),
        (UNAPPLIED_PAYER_FUNDS, "unapplied_payer_funds"),
    ] {
        execute(
            &books.db,
            "INSERT INTO account (id, practice_id, role, name) VALUES (?1, ?2, ?3, ?3)",
            [id, PRAKARI_PRACTICE, role],
        );
    }
    insert_user_with_template(&books.db, OFFICE_MANAGER, "Office Manager", "om");
    books
}

fn denver_evening(on: &str) -> Clock {
    let day = date(on);
    let offset = FixedOffset::west_opt(7 * 3600).unwrap();
    Clock::Fixed(
        offset
            .from_local_datetime(&day.and_hms_opt(20, 0, 0).unwrap())
            .unwrap(),
    )
}

fn denver_morning(on: &str) -> Clock {
    let day = date(on);
    let offset = FixedOffset::west_opt(7 * 3600).unwrap();
    Clock::Fixed(
        offset
            .from_local_datetime(&day.and_hms_opt(10, 0, 0).unwrap())
            .unwrap(),
    )
}

fn ortho_plan(patient_id: &str) -> NewPaymentPlan<'_> {
    NewPaymentPlan {
        patient_id,
        total_cents: 580_000,
        down_cents: 100_000,
        monthly_cents: 20_000,
        monthly_count: 24,
        first_monthly_on: date("2026-12-15"),
    }
}

fn take_patient_payment(
    db: &Db,
    key: &str,
    patient_id: &str,
    tender: Tender,
    source: Option<&str>,
    amount_cents: i64,
) -> String {
    receipts::take_payment(
        db,
        &request(key, key),
        &NewPayment {
            patient_id,
            tender,
            source,
            amount_cents,
            allocations: None,
        },
    )
    .unwrap()
    .receipt_id
}

fn plan_error(outcome: Result<impl std::fmt::Debug, CommandError>) -> PaymentPlanError {
    match outcome {
        Err(CommandError::PaymentPlan(failure)) => failure,
        other => panic!("expected a payment plan refusal, got {other:?}"),
    }
}

fn audit_rows(db: &Db, action: &str) -> Vec<(String, Option<String>, Option<String>)> {
    db.conn()
        .prepare(
            "SELECT outcome, permission, patient_id FROM audit_event \
             WHERE action = ?1 ORDER BY position",
        )
        .unwrap()
        .query_map([action], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn entry_of_receipt(db: &Db, receipt_id: &str) -> String {
    db.conn()
        .query_row(
            "SELECT entry.id FROM journal_entry entry \
             JOIN receipt ON receipt.command_id = entry.command_id \
             WHERE receipt.id = ?1",
            [receipt_id],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn a_plan_of_5800_with_1000_down_and_24_of_200_stores_the_down_payment_and_24_monthly_dates() {
    let books = plan_books();
    let plan_id = payment_plans::set_up_payment_plan(
        &books.db,
        &request("ortho-plan", "ortho-plan"),
        &ortho_plan(&books.patient_id),
    )
    .unwrap();

    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM journal_entry"), 0);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM payment_plan"), 1);
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM payment_plan_installment"),
        25
    );

    let plan = payment_plans::open_plan(&books.db, &books.person_id)
        .unwrap()
        .unwrap();
    assert_eq!(plan.id, plan_id);
    assert_eq!(plan.patient_id, books.patient_id);
    assert_eq!(plan.total_cents, 580_000);
    assert_eq!(plan.paid_cents, 0);
    assert_eq!(plan.balance_cents, 580_000);
    assert_eq!(plan.started_on, date("2026-11-03"));
    assert_eq!(plan.allowed_actions, vec![PlanAction::End]);

    let actual: Vec<(i64, InstallmentKind, NaiveDate, i64)> = plan
        .installments
        .iter()
        .map(|row| (row.position, row.kind, row.due_on, row.amount_cents))
        .collect();
    let expected = vec![
        (1, InstallmentKind::Down, date("2026-11-03"), 100_000),
        (2, InstallmentKind::Monthly, date("2026-12-15"), 20_000),
        (3, InstallmentKind::Monthly, date("2027-01-15"), 20_000),
        (4, InstallmentKind::Monthly, date("2027-02-15"), 20_000),
        (5, InstallmentKind::Monthly, date("2027-03-15"), 20_000),
        (6, InstallmentKind::Monthly, date("2027-04-15"), 20_000),
        (7, InstallmentKind::Monthly, date("2027-05-15"), 20_000),
        (8, InstallmentKind::Monthly, date("2027-06-15"), 20_000),
        (9, InstallmentKind::Monthly, date("2027-07-15"), 20_000),
        (10, InstallmentKind::Monthly, date("2027-08-15"), 20_000),
        (11, InstallmentKind::Monthly, date("2027-09-15"), 20_000),
        (12, InstallmentKind::Monthly, date("2027-10-15"), 20_000),
        (13, InstallmentKind::Monthly, date("2027-11-15"), 20_000),
        (14, InstallmentKind::Monthly, date("2027-12-15"), 20_000),
        (15, InstallmentKind::Monthly, date("2028-01-15"), 20_000),
        (16, InstallmentKind::Monthly, date("2028-02-15"), 20_000),
        (17, InstallmentKind::Monthly, date("2028-03-15"), 20_000),
        (18, InstallmentKind::Monthly, date("2028-04-15"), 20_000),
        (19, InstallmentKind::Monthly, date("2028-05-15"), 20_000),
        (20, InstallmentKind::Monthly, date("2028-06-15"), 20_000),
        (21, InstallmentKind::Monthly, date("2028-07-15"), 20_000),
        (22, InstallmentKind::Monthly, date("2028-08-15"), 20_000),
        (23, InstallmentKind::Monthly, date("2028-09-15"), 20_000),
        (24, InstallmentKind::Monthly, date("2028-10-15"), 20_000),
        (25, InstallmentKind::Monthly, date("2028-11-15"), 20_000),
    ];
    assert_eq!(actual, expected);
    assert_eq!(
        audit_rows(&books.db, "set_up_payment_plan"),
        vec![("success".to_string(), None, Some(books.patient_id.clone()))]
    );

    let (second_patient, second_person) = new_patient(&books.db, "grace", "Grace", "Hopper");
    payment_plans::set_up_payment_plan(
        &books.db,
        &request("no-down-plan", "no-down-plan"),
        &NewPaymentPlan {
            patient_id: &second_patient,
            total_cents: 60_000,
            down_cents: 0,
            monthly_cents: 20_000,
            monthly_count: 3,
            first_monthly_on: date("2026-12-01"),
        },
    )
    .unwrap();
    let no_down = payment_plans::open_plan(&books.db, &second_person)
        .unwrap()
        .unwrap();
    let no_down_rows: Vec<(i64, InstallmentKind, NaiveDate, i64)> = no_down
        .installments
        .iter()
        .map(|row| (row.position, row.kind, row.due_on, row.amount_cents))
        .collect();
    assert_eq!(
        no_down_rows,
        vec![
            (1, InstallmentKind::Monthly, date("2026-12-01"), 20_000),
            (2, InstallmentKind::Monthly, date("2027-01-01"), 20_000),
            (3, InstallmentKind::Monthly, date("2027-02-01"), 20_000),
        ]
    );
}

#[test]
fn each_payment_lowers_the_plan_balance_and_fills_the_installments_in_order() {
    let books = plan_books();
    payment_plans::set_up_payment_plan(
        &books.db,
        &request("ortho-plan", "ortho-plan"),
        &ortho_plan(&books.patient_id),
    )
    .unwrap();
    let plan_rows_before = table_rows(&books.db, "payment_plan");
    let installment_rows_before = table_rows(&books.db, "payment_plan_installment");

    let initial = payment_plans::open_plan(&books.db, &books.person_id)
        .unwrap()
        .unwrap();
    assert_eq!(initial.paid_cents, 0);
    assert_eq!(initial.balance_cents, 580_000);
    assert_eq!(initial.installments[0].standing, InstallmentStanding::Due);

    take_patient_payment(
        &books.db,
        "down-pay",
        &books.patient_id,
        Tender::Card,
        None,
        100_000,
    );
    let after_down = payment_plans::open_plan(&books.db, &books.person_id)
        .unwrap()
        .unwrap();
    assert_eq!(after_down.paid_cents, 100_000);
    assert_eq!(after_down.balance_cents, 480_000);
    assert_eq!(after_down.installments[0].paid_cents, 100_000);
    assert_eq!(
        after_down.installments[0].standing,
        InstallmentStanding::Paid
    );
    assert_eq!(after_down.installments[1].paid_cents, 0);
    assert_eq!(
        after_down.installments[1].standing,
        InstallmentStanding::Due
    );
    assert_eq!(after_down.installments[2].paid_cents, 0);
    assert_eq!(
        after_down.installments[2].standing,
        InstallmentStanding::Due
    );

    take_patient_payment(
        &books.db,
        "partial-month",
        &books.patient_id,
        Tender::Cash,
        None,
        10_000,
    );
    let after_partial = payment_plans::open_plan(&books.db, &books.person_id)
        .unwrap()
        .unwrap();
    assert_eq!(after_partial.paid_cents, 110_000);
    assert_eq!(after_partial.balance_cents, 470_000);
    assert_eq!(after_partial.installments[0].paid_cents, 100_000);
    assert_eq!(
        after_partial.installments[0].standing,
        InstallmentStanding::Paid
    );
    assert_eq!(after_partial.installments[1].paid_cents, 10_000);
    assert_eq!(
        after_partial.installments[1].standing,
        InstallmentStanding::Due
    );
    assert_eq!(after_partial.installments[2].paid_cents, 0);
    assert_eq!(
        after_partial.installments[2].standing,
        InstallmentStanding::Due
    );

    take_patient_payment(
        &books.db,
        "finish-month",
        &books.patient_id,
        Tender::Check,
        None,
        10_000,
    );
    let after_month = payment_plans::open_plan(&books.db, &books.person_id)
        .unwrap()
        .unwrap();
    assert_eq!(after_month.paid_cents, 120_000);
    assert_eq!(after_month.balance_cents, 460_000);
    assert_eq!(after_month.installments[0].paid_cents, 100_000);
    assert_eq!(
        after_month.installments[0].standing,
        InstallmentStanding::Paid
    );
    assert_eq!(after_month.installments[1].paid_cents, 20_000);
    assert_eq!(
        after_month.installments[1].standing,
        InstallmentStanding::Paid
    );
    assert_eq!(after_month.installments[2].paid_cents, 0);
    assert_eq!(
        after_month.installments[2].standing,
        InstallmentStanding::Due
    );

    assert_eq!(table_rows(&books.db, "payment_plan"), plan_rows_before);
    assert_eq!(
        table_rows(&books.db, "payment_plan_installment"),
        installment_rows_before
    );

    take_patient_payment(
        &books.db,
        "overpay",
        &books.patient_id,
        Tender::Eft,
        None,
        500_000,
    );
    let capped = payment_plans::open_plan(&books.db, &books.person_id)
        .unwrap()
        .unwrap();
    assert_eq!(capped.paid_cents, 580_000);
    assert_eq!(capped.balance_cents, 0);
    assert!(
        capped
            .installments
            .iter()
            .all(|row| row.standing == InstallmentStanding::Paid
                && row.paid_cents == row.amount_cents)
    );

    let (tie_patient, tie_person) = new_patient(&books.db, "tie", "Alan", "Turing");
    payment_plans::set_up_payment_plan(
        &books.db,
        &request("tie-plan", "tie-plan"),
        &NewPaymentPlan {
            patient_id: &tie_patient,
            total_cents: 140_000,
            down_cents: 100_000,
            monthly_cents: 20_000,
            monthly_count: 2,
            first_monthly_on: date("2026-11-03"),
        },
    )
    .unwrap();
    take_patient_payment(
        &books.db,
        "tie-pay",
        &tie_patient,
        Tender::Card,
        None,
        110_000,
    );
    let tied = payment_plans::open_plan(&books.db, &tie_person)
        .unwrap()
        .unwrap();
    assert_eq!(tied.installments[0].kind, InstallmentKind::Down);
    assert_eq!(tied.installments[0].due_on, date("2026-11-03"));
    assert_eq!(tied.installments[0].paid_cents, 100_000);
    assert_eq!(tied.installments[0].standing, InstallmentStanding::Paid);
    assert_eq!(tied.installments[1].kind, InstallmentKind::Monthly);
    assert_eq!(tied.installments[1].due_on, date("2026-11-03"));
    assert_eq!(tied.installments[1].paid_cents, 10_000);
    assert_eq!(tied.installments[1].standing, InstallmentStanding::Due);
}

#[test]
fn a_payment_before_the_plan_a_reversed_payment_and_a_refund_do_not_count_toward_the_plan() {
    let mut books = plan_books();
    books.db.set_clock(denver_morning("2026-11-02"));
    take_patient_payment(
        &books.db,
        "before-plan",
        &books.patient_id,
        Tender::Card,
        None,
        30_000,
    );

    books.db.set_clock(denver_morning("2026-11-03"));
    payment_plans::set_up_payment_plan(
        &books.db,
        &request("ortho-plan", "ortho-plan"),
        &ortho_plan(&books.patient_id),
    )
    .unwrap();

    let reversed_receipt = take_patient_payment(
        &books.db,
        "reversed-pay",
        &books.patient_id,
        Tender::Check,
        None,
        40_000,
    );
    let reversed_entry = entry_of_receipt(&books.db, &reversed_receipt);
    journal::reverse_entry_today(
        &books.db,
        &request("reverse-pay", "reverse-pay"),
        &reversed_entry,
    )
    .unwrap();

    let refunded_receipt = take_patient_payment(
        &books.db,
        "partially-refunded",
        &books.patient_id,
        Tender::Card,
        None,
        50_000,
    );
    receipts::refund_receipt(
        &books.db,
        &request_by(OFFICE_MANAGER, "refund-part", "refund-part"),
        &refunded_receipt,
        5_000,
        Tender::Card,
        "overcollected copay",
    )
    .unwrap();

    let procedure_id = complete_on(
        &books.db,
        "ins-proc",
        &books.chart_id,
        CODE,
        date("2026-11-03"),
    );
    charges::post_charge(
        &books.db,
        &request("ins-charge", "ins-charge"),
        &procedure_id,
    )
    .unwrap();
    execute(
        &books.db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Delta')",
        [CARRIER, PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT INTO insurance_plan (id, practice_id, carrier_id, name, fee_schedule_id) \
         VALUES (?1, ?2, ?3, 'PPO', ?4)",
        [INSURANCE_PLAN, PRAKARI_PRACTICE, CARRIER, PLAN_SCHEDULE],
    );
    insert_fee(&books.db, PLAN_SCHEDULE, CODE, Some(PRACTICE_FEE));
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'primary', '2026-01-01')",
        [COVERAGE, &books.chart_id, INSURANCE_PLAN, &books.person_id],
    );
    file_billing_identifiers(&books.db);
    let claim_id = claims::create_claim(
        &books.db,
        &request("ins-claim", "ins-claim"),
        &NewClaim {
            chart_id: &books.chart_id,
            coverage_id: COVERAGE,
            procedure_ids: &[&procedure_id],
        },
    )
    .unwrap();
    claims::submit_claim_paper(&books.db, &request("ins-sub", "ins-sub"), &claim_id).unwrap();
    claims::post_insurance_receipt(
        &books.db,
        &request("ins-pay", "ins-pay"),
        &NewInsuranceReceipt {
            office_id: PRAKARI_OFFICE,
            carrier_id: CARRIER,
            method: InsurerPaymentMethod::Check,
            amount_cents: 8_000,
            allocations: &[ClaimAllocation {
                claim_id: &claim_id,
                procedure_id: &procedure_id,
                amount_cents: 8_000,
            }],
        },
    )
    .unwrap();

    let before_financing = payment_plans::open_plan(&books.db, &books.person_id)
        .unwrap()
        .unwrap();
    assert_eq!(before_financing.paid_cents, 45_000);
    assert_eq!(before_financing.balance_cents, 535_000);

    take_patient_payment(
        &books.db,
        "financing-pay",
        &books.patient_id,
        Tender::Financing,
        Some("CareCredit"),
        15_000,
    );
    let after_financing = payment_plans::open_plan(&books.db, &books.person_id)
        .unwrap()
        .unwrap();
    assert_eq!(after_financing.paid_cents, 60_000);
    assert_eq!(after_financing.balance_cents, 520_000);
}

#[test]
fn an_installment_is_due_on_its_date_and_missed_the_day_after() {
    let mut books = plan_books();
    payment_plans::set_up_payment_plan(
        &books.db,
        &request("ortho-plan", "ortho-plan"),
        &ortho_plan(&books.patient_id),
    )
    .unwrap();
    take_patient_payment(
        &books.db,
        "down-pay",
        &books.patient_id,
        Tender::Card,
        None,
        100_000,
    );

    books.db.set_clock(denver_evening("2026-12-15"));
    let on_due_day = payment_plans::open_plan(&books.db, &books.person_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        on_due_day.installments[0].standing,
        InstallmentStanding::Paid
    );
    assert_eq!(on_due_day.installments[1].due_on, date("2026-12-15"));
    assert_eq!(
        on_due_day.installments[1].standing,
        InstallmentStanding::Due
    );
    assert_eq!(
        on_due_day.installments[2].standing,
        InstallmentStanding::Due
    );

    books.db.set_clock(denver_morning("2026-12-16"));
    let day_after = payment_plans::open_plan(&books.db, &books.person_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        day_after.installments[0].standing,
        InstallmentStanding::Paid
    );
    assert_eq!(
        day_after.installments[1].standing,
        InstallmentStanding::Missed
    );
    assert_eq!(day_after.installments[2].standing, InstallmentStanding::Due);

    take_patient_payment(
        &books.db,
        "catch-up",
        &books.patient_id,
        Tender::Card,
        None,
        20_000,
    );
    let caught_up = payment_plans::open_plan(&books.db, &books.person_id)
        .unwrap()
        .unwrap();
    assert_eq!(caught_up.paid_cents, 120_000);
    assert_eq!(caught_up.balance_cents, 460_000);
    assert_eq!(
        caught_up.installments[1].standing,
        InstallmentStanding::Paid
    );
    assert_eq!(caught_up.installments[2].standing, InstallmentStanding::Due);
}

#[test]
fn monthly_dates_are_counted_from_the_first_date_so_the_31st_clamps_and_recovers() {
    let books = plan_books();
    payment_plans::set_up_payment_plan(
        &books.db,
        &request("jan-31", "jan-31"),
        &NewPaymentPlan {
            patient_id: &books.patient_id,
            total_cents: 100_000,
            down_cents: 0,
            monthly_cents: 20_000,
            monthly_count: 5,
            first_monthly_on: date("2027-01-31"),
        },
    )
    .unwrap();

    let plan = payment_plans::open_plan(&books.db, &books.person_id)
        .unwrap()
        .unwrap();
    let dates: Vec<NaiveDate> = plan.installments.iter().map(|row| row.due_on).collect();
    assert_eq!(
        dates,
        vec![
            date("2027-01-31"),
            date("2027-02-28"),
            date("2027-03-31"),
            date("2027-04-30"),
            date("2027-05-31"),
        ]
    );
}

#[test]
fn set_up_refuses_each_bad_plan_in_order_and_writes_only_the_failure_audit() {
    let books = plan_books();
    let today = date("2026-11-03");
    let yesterday = date("2026-11-02");
    let future = date("2026-12-15");

    type RefusalCase<'a> = (&'a str, NewPaymentPlan<'a>, fn(&PaymentPlanError) -> bool);
    let cases: Vec<RefusalCase<'_>> = vec![
        (
            "unknown-patient-beats-amount",
            NewPaymentPlan {
                patient_id: MISSING_ID,
                total_cents: 0,
                down_cents: -1,
                monthly_cents: 0,
                monthly_count: 0,
                first_monthly_on: yesterday,
            },
            |err| matches!(err, PaymentPlanError::UnknownPatient),
        ),
        (
            "zero-total-beats-no-installments",
            NewPaymentPlan {
                patient_id: &books.patient_id,
                total_cents: 0,
                down_cents: 0,
                monthly_cents: 10_000,
                monthly_count: 0,
                first_monthly_on: yesterday,
            },
            |err| matches!(err, PaymentPlanError::AmountNotPositive),
        ),
        (
            "zero-monthly-beats-no-installments",
            NewPaymentPlan {
                patient_id: &books.patient_id,
                total_cents: 10_000,
                down_cents: 0,
                monthly_cents: 0,
                monthly_count: 0,
                first_monthly_on: yesterday,
            },
            |err| matches!(err, PaymentPlanError::AmountNotPositive),
        ),
        (
            "negative-down-beats-no-installments",
            NewPaymentPlan {
                patient_id: &books.patient_id,
                total_cents: 10_000,
                down_cents: -1,
                monthly_cents: 10_000,
                monthly_count: 0,
                first_monthly_on: yesterday,
            },
            |err| matches!(err, PaymentPlanError::AmountNotPositive),
        ),
        (
            "no-installments-beats-does-not-add-up",
            NewPaymentPlan {
                patient_id: &books.patient_id,
                total_cents: 10_000,
                down_cents: 5_000,
                monthly_cents: 5_000,
                monthly_count: 0,
                first_monthly_on: yesterday,
            },
            |err| matches!(err, PaymentPlanError::NoInstallments),
        ),
        (
            "too-many-installments-beats-does-not-add-up",
            NewPaymentPlan {
                patient_id: &books.patient_id,
                total_cents: 10_000,
                down_cents: 0,
                monthly_cents: 1_000,
                monthly_count: 121,
                first_monthly_on: yesterday,
            },
            |err| matches!(err, PaymentPlanError::TooManyInstallments),
        ),
        (
            "does-not-add-up-beats-past-first-payment",
            NewPaymentPlan {
                patient_id: &books.patient_id,
                total_cents: 580_000,
                down_cents: 100_000,
                monthly_cents: 20_000,
                monthly_count: 23,
                first_monthly_on: yesterday,
            },
            |err| {
                matches!(
                    err,
                    PaymentPlanError::DoesNotAddUp {
                        total_cents: 580_000,
                        scheduled_cents: 560_000
                    }
                )
            },
        ),
        (
            "past-first-payment-alone",
            NewPaymentPlan {
                patient_id: &books.patient_id,
                total_cents: 20_000,
                down_cents: 0,
                monthly_cents: 20_000,
                monthly_count: 1,
                first_monthly_on: yesterday,
            },
            |err| matches!(err, PaymentPlanError::FirstPaymentInThePast),
        ),
    ];

    let mut expected_audits: Vec<(String, Option<String>, Option<String>)> = Vec::new();
    let commands_before = count(&books.db, "SELECT COUNT(*) FROM command");
    for (key, candidate, check) in cases {
        let refusal = plan_error(payment_plans::set_up_payment_plan(
            &books.db,
            &request(key, key),
            &candidate,
        ));
        assert!(check(&refusal), "{key}: unexpected refusal {refusal:?}");
        assert_eq!(count(&books.db, "SELECT COUNT(*) FROM payment_plan"), 0);
        assert_eq!(
            count(&books.db, "SELECT COUNT(*) FROM payment_plan_installment"),
            0
        );
        assert_eq!(
            count(&books.db, "SELECT COUNT(*) FROM command"),
            commands_before
        );
        let audited_patient = if candidate.patient_id == MISSING_ID {
            None
        } else {
            Some(books.patient_id.clone())
        };
        expected_audits.push(("failed".to_string(), None, audited_patient));
        assert_eq!(
            audit_rows(&books.db, "set_up_payment_plan"),
            expected_audits,
            "{key}"
        );
    }

    payment_plans::set_up_payment_plan(
        &books.db,
        &request("open-first", "open-first"),
        &NewPaymentPlan {
            patient_id: &books.patient_id,
            total_cents: 240_000,
            down_cents: 0,
            monthly_cents: 2_000,
            monthly_count: 120,
            first_monthly_on: today,
        },
    )
    .unwrap();
    expected_audits.push(("success".to_string(), None, Some(books.patient_id.clone())));

    let past_vs_open = plan_error(payment_plans::set_up_payment_plan(
        &books.db,
        &request("past-beats-open", "past-beats-open"),
        &NewPaymentPlan {
            patient_id: &books.patient_id,
            total_cents: 20_000,
            down_cents: 0,
            monthly_cents: 20_000,
            monthly_count: 1,
            first_monthly_on: yesterday,
        },
    ));
    assert!(matches!(
        past_vs_open,
        PaymentPlanError::FirstPaymentInThePast
    ));
    expected_audits.push(("failed".to_string(), None, Some(books.patient_id.clone())));

    let second_open = plan_error(payment_plans::set_up_payment_plan(
        &books.db,
        &request("already-open", "already-open"),
        &NewPaymentPlan {
            patient_id: &books.patient_id,
            total_cents: 20_000,
            down_cents: 0,
            monthly_cents: 20_000,
            monthly_count: 1,
            first_monthly_on: future,
        },
    ));
    assert!(matches!(second_open, PaymentPlanError::PlanAlreadyOpen));
    expected_audits.push(("failed".to_string(), None, Some(books.patient_id.clone())));

    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM payment_plan"), 1);
    assert_eq!(
        audit_rows(&books.db, "set_up_payment_plan"),
        expected_audits
    );
}

#[test]
fn a_second_open_plan_is_refused_until_the_first_is_ended() {
    let books = plan_books();
    let first_id = payment_plans::set_up_payment_plan(
        &books.db,
        &request("first-plan", "first-plan"),
        &ortho_plan(&books.patient_id),
    )
    .unwrap();

    let (dependent_patient, _) = new_patient(&books.db, "child", "Byron", "Lovelace");
    set_responsible(
        &books.db,
        "child-resp",
        &dependent_patient,
        &books.person_id,
        "2026-01-01",
    );
    let refusal = plan_error(payment_plans::set_up_payment_plan(
        &books.db,
        &request("second-plan", "second-plan"),
        &ortho_plan(&dependent_patient),
    ));
    assert!(matches!(refusal, PaymentPlanError::PlanAlreadyOpen));
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM payment_plan"), 1);

    payment_plans::end_payment_plan(
        &books.db,
        &request("end-first", "end-first"),
        &first_id,
        "renegotiated schedule",
    )
    .unwrap();
    assert_eq!(
        payment_plans::open_plan(&books.db, &books.person_id).unwrap(),
        None
    );

    let second_id = payment_plans::set_up_payment_plan(
        &books.db,
        &request("new-plan", "new-plan"),
        &NewPaymentPlan {
            patient_id: &books.patient_id,
            total_cents: 120_000,
            down_cents: 0,
            monthly_cents: 30_000,
            monthly_count: 4,
            first_monthly_on: date("2026-12-01"),
        },
    )
    .unwrap();
    assert_ne!(second_id, first_id);
    let reopened = payment_plans::open_plan(&books.db, &books.person_id)
        .unwrap()
        .unwrap();
    assert_eq!(reopened.id, second_id);
    assert_eq!(reopened.total_cents, 120_000);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM payment_plan"), 2);
}

#[test]
fn the_schema_refuses_a_second_open_plan_an_end_without_a_reason_and_any_change_to_an_installment()
{
    let books = plan_books();
    let expected_indexes = [
        (
            "payment_plan",
            "payment_plan_one_open",
            vec!["responsible_person_id"],
            true,
            true,
        ),
        (
            "payment_plan",
            "payment_plan_chart",
            vec!["chart_id"],
            false,
            false,
        ),
        (
            "payment_plan",
            "payment_plan_command",
            vec!["command_id"],
            false,
            false,
        ),
        (
            "payment_plan",
            "payment_plan_ended_by_command",
            vec!["ended_by_command_id"],
            false,
            true,
        ),
    ];
    for (table, index, expected_columns, expected_unique, expected_partial) in expected_indexes {
        let sql = format!(
            "SELECT info.name, list.\"unique\", list.partial \
             FROM pragma_index_list('{table}') AS list \
             JOIN pragma_index_info(list.name) AS info \
             WHERE list.name = ?1 ORDER BY info.seqno"
        );
        let rows: Vec<(String, i64, i64)> = books
            .db
            .conn()
            .prepare(&sql)
            .unwrap()
            .query_map([index], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let columns: Vec<&str> = rows.iter().map(|(col, _, _)| col.as_str()).collect();
        assert_eq!(columns, expected_columns, "{table}.{index}");
        assert_eq!(rows[0].1 != 0, expected_unique, "{table}.{index} unique");
        assert_eq!(rows[0].2 != 0, expected_partial, "{table}.{index} partial");
    }

    let plan_id = payment_plans::set_up_payment_plan(
        &books.db,
        &request("valid-plan", "valid-plan"),
        &ortho_plan(&books.patient_id),
    )
    .unwrap();
    let command_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT command_id FROM payment_plan WHERE id = ?1",
            [&plan_id],
            |row| row.get(0),
        )
        .unwrap();
    let (_, other_person) = new_patient(&books.db, "other", "Other", "Person");

    let second_open = books.db.conn().execute(
        "INSERT INTO payment_plan \
         (id, position, chart_id, responsible_person_id, total_cents, started_on, command_id) \
         VALUES ('01JA000000000000000000P002', 2, ?1, ?2, 10000, '2026-11-03', ?3)",
        rusqlite::params![books.chart_id, books.person_id, command_id],
    );
    assert!(second_open.is_err());

    let non_positive_total = books.db.conn().execute(
        "INSERT INTO payment_plan \
         (id, position, chart_id, responsible_person_id, total_cents, started_on, command_id) \
         VALUES ('01JA000000000000000000P003', 3, ?1, ?2, 0, '2026-11-03', ?3)",
        rusqlite::params![books.chart_id, other_person, command_id],
    );
    assert!(non_positive_total.is_err());

    let bad_position = books.db.conn().execute(
        "INSERT INTO payment_plan \
         (id, position, chart_id, responsible_person_id, total_cents, started_on, command_id) \
         VALUES ('01JA000000000000000000P004', 0, ?1, ?2, 10000, '2026-11-03', ?3)",
        rusqlite::params![books.chart_id, other_person, command_id],
    );
    assert!(bad_position.is_err());

    let end_without_reason = books.db.conn().execute(
        "UPDATE payment_plan SET ended_on = '2026-11-04', ended_by_command_id = ?1 WHERE id = ?2",
        rusqlite::params![command_id, plan_id],
    );
    assert!(end_without_reason.is_err());

    let end_with_empty_reason = books.db.conn().execute(
        "UPDATE payment_plan SET ended_on = '2026-11-04', end_reason = '', ended_by_command_id = ?1 WHERE id = ?2",
        rusqlite::params![command_id, plan_id],
    );
    assert!(end_with_empty_reason.is_err());

    let end_without_command = books.db.conn().execute(
        "UPDATE payment_plan SET ended_on = '2026-11-04', end_reason = 'done' WHERE id = ?1",
        rusqlite::params![plan_id],
    );
    assert!(end_without_command.is_err());

    let reason_without_end = books.db.conn().execute(
        "UPDATE payment_plan SET end_reason = 'done' WHERE id = ?1",
        rusqlite::params![plan_id],
    );
    assert!(reason_without_end.is_err());

    let standalone_plan_id = "01JA000000000000000000P005";
    books
        .db
        .conn()
        .execute(
            "INSERT INTO payment_plan \
             (id, position, chart_id, responsible_person_id, total_cents, started_on, command_id) \
             VALUES (?1, 5, ?2, ?3, 10000, '2026-11-03', ?4)",
            rusqlite::params![standalone_plan_id, books.chart_id, other_person, command_id],
        )
        .unwrap();
    let delete_plan = books
        .db
        .conn()
        .execute(
            "DELETE FROM payment_plan WHERE id = ?1",
            [standalone_plan_id],
        )
        .unwrap_err();
    assert!(
        delete_plan
            .to_string()
            .contains("payment plan cannot be deleted"),
        "unexpected delete error: {delete_plan}"
    );

    let bad_installment_kind = books.db.conn().execute(
        "INSERT INTO payment_plan_installment (payment_plan_id, position, kind, due_on, amount_cents) \
         VALUES (?1, 99, 'weekly', '2027-01-01', 1000)",
        [&plan_id],
    );
    assert!(bad_installment_kind.is_err());

    let non_positive_installment = books.db.conn().execute(
        "INSERT INTO payment_plan_installment (payment_plan_id, position, kind, due_on, amount_cents) \
         VALUES (?1, 99, 'monthly', '2027-01-01', 0)",
        [&plan_id],
    );
    assert!(non_positive_installment.is_err());

    let bad_installment_position = books.db.conn().execute(
        "INSERT INTO payment_plan_installment (payment_plan_id, position, kind, due_on, amount_cents) \
         VALUES (?1, 0, 'monthly', '2027-01-01', 1000)",
        [&plan_id],
    );
    assert!(bad_installment_position.is_err());

    let update_installment = books
        .db
        .conn()
        .execute(
            "UPDATE payment_plan_installment SET amount_cents = 15000 WHERE payment_plan_id = ?1 AND position = 1",
            [&plan_id],
        )
        .unwrap_err();
    assert!(
        update_installment
            .to_string()
            .contains("payment plan installment is immutable"),
        "unexpected update error: {update_installment}"
    );

    let delete_installment = books
        .db
        .conn()
        .execute(
            "DELETE FROM payment_plan_installment WHERE payment_plan_id = ?1 AND position = 1",
            [&plan_id],
        )
        .unwrap_err();
    assert!(
        delete_installment
            .to_string()
            .contains("payment plan installment is immutable"),
        "unexpected delete error: {delete_installment}"
    );
}

#[test]
fn ending_a_plan_stores_the_day_the_reason_and_the_command_and_offers_no_further_action() {
    let mut books = plan_books();
    let plan_id = payment_plans::set_up_payment_plan(
        &books.db,
        &request("ortho-plan", "ortho-plan"),
        &ortho_plan(&books.patient_id),
    )
    .unwrap();

    let open = payment_plans::open_plan(&books.db, &books.person_id)
        .unwrap()
        .unwrap();
    assert_eq!(open.allowed_actions, vec![PlanAction::End]);

    let unknown = plan_error(payment_plans::end_payment_plan(
        &books.db,
        &request("end-unknown", "end-unknown"),
        MISSING_ID,
        "   ",
    ));
    assert!(matches!(unknown, PaymentPlanError::UnknownPlan));

    let blank = plan_error(payment_plans::end_payment_plan(
        &books.db,
        &request("end-blank", "end-blank"),
        &plan_id,
        "   \t ",
    ));
    assert!(matches!(blank, PaymentPlanError::ReasonRequired));

    books.db.set_clock(denver_evening("2026-12-01"));
    payment_plans::end_payment_plan(
        &books.db,
        &request("end-ok", "end-ok"),
        &plan_id,
        "  paid in full early  ",
    )
    .unwrap();

    let (ended_on, end_reason, ended_by_command_id): (String, String, String) = books
        .db
        .conn()
        .query_row(
            "SELECT ended_on, end_reason, ended_by_command_id FROM payment_plan WHERE id = ?1",
            [&plan_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(ended_on, "2026-12-01");
    assert_eq!(end_reason, "paid in full early");
    let end_command_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM command WHERE operation = 'end_payment_plan' AND idempotency_key = 'end-ok'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(ended_by_command_id, end_command_id);

    assert_eq!(
        payment_plans::open_plan(&books.db, &books.person_id).unwrap(),
        None
    );

    let already_ended = plan_error(payment_plans::end_payment_plan(
        &books.db,
        &request("end-again", "end-again"),
        &plan_id,
        "   ",
    ));
    assert!(matches!(already_ended, PaymentPlanError::PlanAlreadyEnded));

    assert_eq!(
        audit_rows(&books.db, "end_payment_plan"),
        vec![
            ("failed".to_string(), None, None),
            ("failed".to_string(), None, Some(books.patient_id.clone())),
            ("success".to_string(), None, Some(books.patient_id.clone())),
            ("failed".to_string(), None, Some(books.patient_id.clone())),
        ]
    );
}

#[test]
fn a_plan_set_up_for_a_child_is_paid_down_by_a_payment_on_the_responsible_parents_ledger() {
    let books = plan_books();
    let (father_patient, father_person) = new_patient(&books.db, "father", "Arthur", "Dent");
    let (child_patient, child_person) = new_patient(&books.db, "child", "Random", "Dent");
    set_responsible(
        &books.db,
        "child-father",
        &child_patient,
        &father_person,
        "2026-01-01",
    );

    let plan_id = payment_plans::set_up_payment_plan(
        &books.db,
        &request("child-plan", "child-plan"),
        &ortho_plan(&child_patient),
    )
    .unwrap();

    take_patient_payment(
        &books.db,
        "father-down",
        &father_patient,
        Tender::Card,
        None,
        100_000,
    );
    take_patient_payment(
        &books.db,
        "father-month-1",
        &father_patient,
        Tender::Check,
        None,
        20_000,
    );

    assert_eq!(
        payment_plans::open_plan(&books.db, &child_person).unwrap(),
        None
    );
    let plan = payment_plans::open_plan(&books.db, &father_person)
        .unwrap()
        .unwrap();
    assert_eq!(plan.id, plan_id);
    assert_eq!(plan.patient_id, child_patient);
    assert_eq!(plan.paid_cents, 120_000);
    assert_eq!(plan.balance_cents, 460_000);
    assert_eq!(plan.installments[0].standing, InstallmentStanding::Paid);
    assert_eq!(plan.installments[1].standing, InstallmentStanding::Paid);
    assert_eq!(plan.installments[2].standing, InstallmentStanding::Due);
}

#[test]
fn set_up_and_end_need_money_receive_at_the_home_office_and_a_denied_caller_writes_one_denied_row()
{
    let books = plan_books();
    insert_prakari_chicago_office(&books.db);
    insert_user_with_template(&books.db, HYGIENIST, "Hygienist", "hyg");
    insert_user(&books.db, CHICAGO_FD, "Chicago Desk");
    assign_template(&books.db, CHICAGO_FD, "fd", Some(PRAKARI_CHICAGO_OFFICE));

    let chicago_person = patients::create_person(
        &books.db,
        &request("chi-person", "chi-person"),
        &NewPerson {
            first_name: "Mae",
            last_name: "Jemison",
            birth_date: None,
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap();
    let chicago_patient = patients::create_patient(
        &books.db,
        &request("chi-patient", "chi-patient"),
        &NewPatient {
            person_id: &chicago_person,
            practice_id: PRAKARI_PRACTICE,
            home_office_id: PRAKARI_CHICAGO_OFFICE,
        },
    )
    .unwrap();

    let hyg_set_up = payment_plans::set_up_payment_plan(
        &books.db,
        &request_by(HYGIENIST, "hyg-set-up", "hyg-set-up"),
        &ortho_plan(&books.patient_id),
    );
    assert!(matches!(
        hyg_set_up,
        Err(CommandError::Forbidden {
            permission: Permission::MoneyReceive
        })
    ));
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM payment_plan"), 0);

    let wrong_office_set_up = payment_plans::set_up_payment_plan(
        &books.db,
        &request_by(CHICAGO_FD, "chi-denver-set-up", "chi-denver-set-up"),
        &ortho_plan(&books.patient_id),
    );
    assert!(matches!(
        wrong_office_set_up,
        Err(CommandError::Forbidden {
            permission: Permission::MoneyReceive
        })
    ));
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM payment_plan"), 0);

    let denver_plan_id = payment_plans::set_up_payment_plan(
        &books.db,
        &request("denver-plan", "denver-plan"),
        &ortho_plan(&books.patient_id),
    )
    .unwrap();
    let chicago_plan_id = payment_plans::set_up_payment_plan(
        &books.db,
        &request_by(CHICAGO_FD, "chi-plan", "chi-plan"),
        &ortho_plan(&chicago_patient),
    )
    .unwrap();

    let hyg_end = payment_plans::end_payment_plan(
        &books.db,
        &request_by(HYGIENIST, "hyg-end", "hyg-end"),
        &denver_plan_id,
        "cannot end",
    );
    assert!(matches!(
        hyg_end,
        Err(CommandError::Forbidden {
            permission: Permission::MoneyReceive
        })
    ));

    let wrong_office_end = payment_plans::end_payment_plan(
        &books.db,
        &request_by(CHICAGO_FD, "chi-denver-end", "chi-denver-end"),
        &denver_plan_id,
        "wrong office",
    );
    assert!(matches!(
        wrong_office_end,
        Err(CommandError::Forbidden {
            permission: Permission::MoneyReceive
        })
    ));
    assert!(
        payment_plans::open_plan(&books.db, &books.person_id)
            .unwrap()
            .is_some()
    );

    payment_plans::end_payment_plan(
        &books.db,
        &request_by(CHICAGO_FD, "chi-end-ok", "chi-end-ok"),
        &chicago_plan_id,
        "ended at home office",
    )
    .unwrap();
    assert_eq!(
        payment_plans::open_plan(&books.db, &chicago_person).unwrap(),
        None
    );

    let denied_set_ups: Vec<(String, String, Option<String>)> = books
        .db
        .conn()
        .prepare(
            "SELECT user_id, permission, patient_id FROM audit_event \
             WHERE action = 'set_up_payment_plan' AND outcome = 'denied' ORDER BY position",
        )
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        denied_set_ups,
        vec![
            (
                HYGIENIST.to_string(),
                "money.receive".to_string(),
                Some(books.patient_id.clone())
            ),
            (
                CHICAGO_FD.to_string(),
                "money.receive".to_string(),
                Some(books.patient_id.clone())
            ),
        ]
    );

    let denied_ends: Vec<(String, String, Option<String>)> = books
        .db
        .conn()
        .prepare(
            "SELECT user_id, permission, patient_id FROM audit_event \
             WHERE action = 'end_payment_plan' AND outcome = 'denied' ORDER BY position",
        )
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        denied_ends,
        vec![
            (
                HYGIENIST.to_string(),
                "money.receive".to_string(),
                Some(books.patient_id.clone())
            ),
            (
                CHICAGO_FD.to_string(),
                "money.receive".to_string(),
                Some(books.patient_id.clone())
            ),
        ]
    );
}

#[test]
fn replaying_set_up_and_end_with_the_same_idempotency_key_writes_nothing_more() {
    let books = plan_books();
    let first = payment_plans::set_up_payment_plan(
        &books.db,
        &request("replay-set-up", "hash-a"),
        &ortho_plan(&books.patient_id),
    )
    .unwrap();
    let replayed = payment_plans::set_up_payment_plan(
        &books.db,
        &request("replay-set-up", "hash-a"),
        &ortho_plan(&books.patient_id),
    )
    .unwrap();
    assert_eq!(replayed, first);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM payment_plan"), 1);
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM payment_plan_installment"),
        25
    );
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM command WHERE operation = 'set_up_payment_plan'"
        ),
        1
    );
    assert_eq!(
        audit_rows(&books.db, "set_up_payment_plan"),
        vec![("success".to_string(), None, Some(books.patient_id.clone()))]
    );

    let mismatch = payment_plans::set_up_payment_plan(
        &books.db,
        &request("replay-set-up", "hash-b"),
        &ortho_plan(&books.patient_id),
    );
    assert!(matches!(
        mismatch,
        Err(CommandError::IdempotencyKeyReused { .. })
    ));

    payment_plans::end_payment_plan(
        &books.db,
        &request("replay-end", "end-hash-a"),
        &first,
        "finished",
    )
    .unwrap();
    payment_plans::end_payment_plan(
        &books.db,
        &request("replay-end", "end-hash-a"),
        &first,
        "finished",
    )
    .unwrap();
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM command WHERE operation = 'end_payment_plan'"
        ),
        1
    );
    assert_eq!(
        audit_rows(&books.db, "end_payment_plan"),
        vec![("success".to_string(), None, Some(books.patient_id.clone()))]
    );

    let end_mismatch = payment_plans::end_payment_plan(
        &books.db,
        &request("replay-end", "end-hash-b"),
        &first,
        "different",
    );
    assert!(matches!(
        end_mismatch,
        Err(CommandError::IdempotencyKeyReused { .. })
    ));
}

#[test]
fn patient_ledger_includes_open_plan_updates_on_payment_and_clears_on_end() {
    let mut books = plan_books();
    books.db.set_clock(denver_morning("2026-11-15"));

    let before = receipts::patient_ledger(&books.db, &READER, &books.patient_id).unwrap();
    assert_eq!(before.payment_plan, None);

    let plan_id = payment_plans::set_up_payment_plan(
        &books.db,
        &request("ledger-plan-1", "ledger-plan-1"),
        &ortho_plan(&books.patient_id),
    )
    .unwrap();

    let opened = receipts::patient_ledger(&books.db, &READER, &books.patient_id).unwrap();
    let plan = opened.payment_plan.expect("ledger should show open plan");
    assert_eq!(plan.id, plan_id);
    assert_eq!(plan.total_cents, 580_000);
    assert_eq!(plan.paid_cents, 0);
    assert_eq!(plan.balance_cents, 580_000);
    assert_eq!(plan.started_on, date("2026-11-15"));
    assert_eq!(plan.allowed_actions, vec![PlanAction::End]);
    let scheduled = [
        ("2026-11-15", InstallmentKind::Down, 100_000),
        ("2026-12-15", InstallmentKind::Monthly, 20_000),
        ("2027-01-15", InstallmentKind::Monthly, 20_000),
        ("2027-02-15", InstallmentKind::Monthly, 20_000),
        ("2027-03-15", InstallmentKind::Monthly, 20_000),
        ("2027-04-15", InstallmentKind::Monthly, 20_000),
        ("2027-05-15", InstallmentKind::Monthly, 20_000),
        ("2027-06-15", InstallmentKind::Monthly, 20_000),
        ("2027-07-15", InstallmentKind::Monthly, 20_000),
        ("2027-08-15", InstallmentKind::Monthly, 20_000),
        ("2027-09-15", InstallmentKind::Monthly, 20_000),
        ("2027-10-15", InstallmentKind::Monthly, 20_000),
        ("2027-11-15", InstallmentKind::Monthly, 20_000),
        ("2027-12-15", InstallmentKind::Monthly, 20_000),
        ("2028-01-15", InstallmentKind::Monthly, 20_000),
        ("2028-02-15", InstallmentKind::Monthly, 20_000),
        ("2028-03-15", InstallmentKind::Monthly, 20_000),
        ("2028-04-15", InstallmentKind::Monthly, 20_000),
        ("2028-05-15", InstallmentKind::Monthly, 20_000),
        ("2028-06-15", InstallmentKind::Monthly, 20_000),
        ("2028-07-15", InstallmentKind::Monthly, 20_000),
        ("2028-08-15", InstallmentKind::Monthly, 20_000),
        ("2028-09-15", InstallmentKind::Monthly, 20_000),
        ("2028-10-15", InstallmentKind::Monthly, 20_000),
        ("2028-11-15", InstallmentKind::Monthly, 20_000),
    ];
    assert_eq!(
        plan.installments
            .iter()
            .map(|row| (
                row.position,
                row.kind,
                row.due_on,
                row.amount_cents,
                row.paid_cents,
                row.standing
            ))
            .collect::<Vec<_>>(),
        scheduled
            .iter()
            .enumerate()
            .map(|(index, (due_on, kind, amount_cents))| (
                index as i64 + 1,
                *kind,
                date(due_on),
                *amount_cents,
                0,
                InstallmentStanding::Due
            ))
            .collect::<Vec<_>>()
    );

    take_patient_payment(
        &books.db,
        "ledger-plan-down",
        &books.patient_id,
        Tender::Card,
        None,
        100_000,
    );
    let after_down = receipts::patient_ledger(&books.db, &READER, &books.patient_id).unwrap();
    let plan = after_down.payment_plan.expect("plan remains open");
    assert_eq!(plan.paid_cents, 100_000);
    assert_eq!(plan.balance_cents, 480_000);
    assert_eq!(plan.installments[0].standing, InstallmentStanding::Paid);
    assert_eq!(plan.installments[1].standing, InstallmentStanding::Due);

    let child_person = patients::create_person(
        &books.db,
        &request("child-person", "child-person"),
        &NewPerson {
            first_name: "Leo",
            last_name: "Rivera",
            birth_date: Some(date("2015-05-05")),
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap();
    let child_patient = patients::create_patient(
        &books.db,
        &request("child-patient", "child-patient"),
        &NewPatient {
            person_id: &child_person,
            practice_id: PRAKARI_PRACTICE,
            home_office_id: PRAKARI_OFFICE,
        },
    )
    .unwrap();
    set_responsible(
        &books.db,
        "child-resp",
        &child_patient,
        &books.person_id,
        "2026-01-01",
    );

    let child_ledger = receipts::patient_ledger(&books.db, &READER, &child_patient).unwrap();
    assert_eq!(
        child_ledger.payment_plan.as_ref().map(|p| p.id.as_str()),
        Some(plan_id.as_str())
    );

    payment_plans::end_payment_plan(
        &books.db,
        &request("ledger-plan-end", "ledger-plan-end"),
        &plan_id,
        "Completed",
    )
    .unwrap();
    let after_end = receipts::patient_ledger(&books.db, &READER, &books.patient_id).unwrap();
    assert_eq!(after_end.payment_plan, None);
}
