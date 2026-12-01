use chrono::{DateTime, FixedOffset, TimeZone};
use prakari::charges;
use prakari::chart_summary;
use prakari::claims::{
    self, ClaimError, EobLine, EobPayment, EobPosted, InsurerPaymentMethod, NewClaim, NewEob,
    NewRecoupment,
};
use prakari::clinical::{self, CompletedProcedure};
use prakari::commands::{CommandError, Reader};
use prakari::day_sheet;
use prakari::db::Clock;
use prakari::permissions::Permission;
use prakari::plans::{self, PlanTarget, PlanVersion, PlannedItem};
use prakari::receipts::{self, LedgerRowKind};
use prakari::reports::model::{Cell, ReportRequest};
use prakari::reports::{self, ReportScope, catalog};

use crate::common::*;

const BANK: &str = "01JA0000000000000000000121";
const UNAPPLIED_PAYER_FUNDS: &str = "01JA0000000000000000000122";
const DELTA: &str = "01JA0000000000000000000210";
const DELTA_PLAN: &str = "01JA0000000000000000000211";
const DELTA_COVERAGE: &str = "01JA0000000000000000000212";
const AETNA: &str = "01JA0000000000000000000213";
const AETNA_PLAN: &str = "01JA0000000000000000000214";
const AETNA_COVERAGE: &str = "01JA0000000000000000000215";
const NORTH_ONLY: &str = "01JA0000000000000000000291";
const MISSING_RECEIPT: &str = "01JA00000000000000000009ZZ";
const FEE: i64 = 180_000;
const WRITE_OFF: i64 = 33_500;
const PAID: i64 = 73_250;
const PATIENT: i64 = 73_250;

struct Person {
    patient_id: String,
    procedure_id: String,
    claim_id: String,
}

struct World {
    books: Books,
    wrong: Person,
    right: Person,
    other: Person,
    aetna: Person,
}

fn denver(day: u32) -> DateTime<FixedOffset> {
    FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(2026, 11, day, 12, 0, 0)
        .unwrap()
}

fn reader() -> Reader<'static> {
    Reader {
        user_id: PRAKARI_ACTOR,
    }
}

fn billed(books: &Books, key: &str, patient_id: &str, chart_id: &str, coverage_id: &str) -> Person {
    let procedure_id = clinical::complete_procedure(
        &books.db,
        &request(&format!("{key}-complete"), "hash"),
        &CompletedProcedure {
            chart_id,
            procedure_code_id: CODE,
            service_date: date("2026-11-03"),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: whole_mouth(),
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id;
    charges::post_charge(
        &books.db,
        &request(&format!("{key}-charge"), "hash"),
        &procedure_id,
    )
    .unwrap();
    let claim_id = claims::create_claim(
        &books.db,
        &request(&format!("{key}-claim"), "hash"),
        &NewClaim {
            chart_id,
            coverage_id,
            procedure_ids: &[&procedure_id],
        },
    )
    .unwrap();
    claims::submit_claim_paper(
        &books.db,
        &request(&format!("{key}-submit"), "hash"),
        &claim_id,
    )
    .unwrap();
    Person {
        patient_id: patient_id.to_string(),
        procedure_id,
        claim_id,
    }
}

fn added(books: &Books, key: &str, first: &str, last: &str, coverage: (&str, &str)) -> Person {
    let (patient_id, person_id) = new_patient(&books.db, key, first, last);
    let chart_id = office_chart(&books.db, &patient_id);
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, member_id, ordinal, effective_from) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'MEM-2002', 'primary', '2020-01-01')",
        [coverage.0, &chart_id, coverage.1, &person_id],
    );
    billed(books, key, &patient_id, &chart_id, coverage.0)
}

fn world() -> World {
    let books = books();
    execute(
        &books.db,
        "UPDATE practice SET billing_npi = '1234567890', tax_id = '84-1234567' WHERE id = ?1",
        [PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "UPDATE provider SET npi = '1987654321' WHERE id = ?1",
        [PRAKARI_PROVIDER],
    );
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
    insert_prakari_chicago_office(&books.db);
    for (id, name, plan_id, plan) in [
        (DELTA, "Delta", DELTA_PLAN, "Delta PPO"),
        (AETNA, "Aetna", AETNA_PLAN, "Aetna PPO"),
    ] {
        execute(
            &books.db,
            "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, ?3)",
            [id, PRAKARI_PRACTICE, name],
        );
        execute(
            &books.db,
            "INSERT INTO insurance_plan (id, practice_id, carrier_id, name) VALUES (?1, ?2, ?3, ?4)",
            [plan_id, PRAKARI_PRACTICE, id, plan],
        );
    }
    set_practice_fee(&books.db, FEE);
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, member_id, ordinal, effective_from) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'MEM-1001', 'primary', '2020-01-01')",
        [
            DELTA_COVERAGE,
            &books.chart_id,
            DELTA_PLAN,
            &books.person_id,
        ],
    );
    books.db.replace_clock(Clock::Fixed(denver(19)));
    let wrong = billed(
        &books,
        "wrong",
        &books.patient_id,
        &books.chart_id,
        DELTA_COVERAGE,
    );
    let right = added(
        &books,
        "right",
        "Grace",
        "Hopper",
        ("01JA0000000000000000000230", DELTA_PLAN),
    );
    let other = added(
        &books,
        "other",
        "Alan",
        "Turing",
        ("01JA0000000000000000000231", DELTA_PLAN),
    );
    let aetna = added(
        &books,
        "aetna",
        "Ada",
        "Lovelace",
        (AETNA_COVERAGE, AETNA_PLAN),
    );
    World {
        books,
        wrong,
        right,
        other,
        aetna,
    }
}

#[derive(Clone, Copy)]
struct Amounts {
    write_off: i64,
    paid: i64,
    patient: i64,
}

const FULL: Amounts = Amounts {
    write_off: WRITE_OFF,
    paid: PAID,
    patient: PATIENT,
};

fn partly(paid: i64) -> Amounts {
    Amounts {
        write_off: 0,
        paid,
        patient: 0,
    }
}

fn eob(
    world: &World,
    key: &str,
    person: &Person,
    payment: EobPayment,
    amounts: Amounts,
) -> Result<EobPosted, CommandError> {
    post_eob_as(world, PRAKARI_ACTOR, key, person, payment, amounts)
}

fn post_eob_as(
    world: &World,
    user_id: &str,
    key: &str,
    person: &Person,
    payment: EobPayment,
    amounts: Amounts,
) -> Result<EobPosted, CommandError> {
    let open = FEE - amounts.write_off - amounts.paid - amounts.patient;
    claims::post_eob(
        &world.books.db,
        &request_by(user_id, key, key),
        &NewEob {
            claim_id: &person.claim_id,
            office_id: PRAKARI_OFFICE,
            payment,
            lines: &[EobLine {
                procedure_id: &person.procedure_id,
                allowed_cents: FEE - amounts.write_off,
                write_off_cents: amounts.write_off,
                insurer_cents: amounts.paid,
                patient_cents: amounts.patient,
                open_cents: open,
                reason_codes: &[],
            }],
        },
    )
}

fn paid_by_check(world: &World, key: &str, person: &Person) -> String {
    eob(
        world,
        key,
        person,
        EobPayment::NewReceipt(InsurerPaymentMethod::Check),
        FULL,
    )
    .unwrap()
    .receipt_id
    .unwrap()
}

fn unpost(world: &World, person: &Person) {
    claims::unpost_carrier_payment(
        &world.books.db,
        &request(&format!("unpost-{}", person.claim_id), "hash"),
        &person.claim_id,
        "Posted to the wrong patient",
    )
    .unwrap();
}

type FiveParts = (i64, i64, i64, i64, i64, i64);

fn five_parts(world: &World, person: &Person) -> FiveParts {
    let ledger = receipts::patient_ledger(&world.books.db, &reader(), &person.patient_id).unwrap();
    (
        ledger.balance_cents,
        ledger.patient_due_cents,
        ledger.insurance_estimate_cents,
        ledger.write_off_estimate_cents,
        ledger.insurance_pending_cents,
        ledger.write_off_pending_cents,
    )
}

fn ledger_kinds(world: &World, person: &Person) -> Vec<(LedgerRowKind, i64)> {
    receipts::patient_ledger(&world.books.db, &reader(), &person.patient_id)
        .unwrap()
        .rows
        .iter()
        .map(|row| (row.kind, row.amount_cents))
        .collect()
}

fn claim_status(world: &World, person: &Person) -> String {
    world
        .books
        .db
        .conn()
        .query_row(
            "SELECT status FROM claim WHERE id = ?1",
            [&person.claim_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn undeposited(world: &World, day: u32) -> i64 {
    world.books.db.replace_clock(Clock::Fixed(denver(day)));
    day_sheet::day_sheet(
        &world.books.db,
        &reader(),
        PRAKARI_OFFICE,
        Some(date(&format!("2026-11-{day}"))),
    )
    .unwrap()
    .undeposited_cents
}

fn collected_through(world: &World, day: u32) -> i64 {
    reports::collections(
        &world.books.db,
        &reader(),
        &ReportScope {
            practice_id: PRAKARI_PRACTICE,
            as_of: date(&format!("2026-11-{day}")),
            office_id: Some(PRAKARI_OFFICE),
        },
    )
    .unwrap()
    .total_cents
}

fn account_balance(world: &World, role: &str) -> i64 {
    world
        .books
        .db
        .conn()
        .query_row(
            "SELECT COALESCE(SUM(line.debit_cents) - SUM(line.credit_cents), 0) \
             FROM journal_line line JOIN account ON account.id = line.account_id \
             WHERE account.role = ?1",
            [role],
            |row| row.get(0),
        )
        .unwrap()
}

fn aging_total(world: &World) -> i64 {
    let report = catalog::run_report(
        &world.books.db,
        &reader(),
        "ar_aging",
        &ReportRequest::default(),
    )
    .unwrap();
    match report.totals.unwrap().last() {
        Some(Cell::Number(total)) => *total,
        other => panic!("unexpected aging total {other:?}"),
    }
}

fn recoupable(world: &World, person: &Person) -> i64 {
    claims::patient_claims(&world.books.db, &reader(), &person.patient_id)
        .unwrap()
        .claims
        .iter()
        .find(|claim| claim.claim_id == person.claim_id)
        .unwrap()
        .lines
        .iter()
        .map(|line| line.recoupable_cents)
        .sum()
}

fn receipt_remainders(world: &World) -> Vec<(String, i64)> {
    world
        .books
        .db
        .conn()
        .prepare(
            "SELECT receipt.id, receipt.amount_cents - COALESCE((SELECT SUM(amount_cents) \
             FROM allocation WHERE receipt_id = receipt.id AND reversed_by_command_id IS NULL), 0) \
             FROM receipt ORDER BY receipt.id",
        )
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn assert_books(world: &World) {
    assert_eq!(unbalanced_entries(&world.books.db), 0);
    assert_eq!(
        account_balance(world, "accounts_receivable"),
        aging_total(world)
    );
    let held: i64 = receipt_remainders(world)
        .iter()
        .map(|(_, cents)| cents)
        .sum();
    assert_eq!(account_balance(world, "unapplied_payer_funds"), -held);
}

fn receipt_count(world: &World) -> i64 {
    count(&world.books.db, "SELECT COUNT(*) FROM receipt")
}

#[test]
fn reposting_from_the_held_payment_counts_the_cash_once_and_leaves_the_right_patient_as_if_posted_correctly_the_first_time()
 {
    let world = world();
    world.books.db.replace_clock(Clock::Fixed(denver(20)));
    let receipt_id = paid_by_check(&world, "wrong-eob", &world.wrong);
    assert_eq!(undeposited(&world, 20), PAID);
    assert_eq!(collected_through(&world, 20), PAID);

    world.books.db.replace_clock(Clock::Fixed(denver(21)));
    unpost(&world, &world.wrong);
    assert_eq!(collected_through(&world, 21), 0);
    assert_eq!(account_balance(&world, "unapplied_payer_funds"), -PAID);

    world.books.db.replace_clock(Clock::Fixed(denver(23)));
    let posted = eob(
        &world,
        "right-eob",
        &world.right,
        EobPayment::HeldReceipt(&receipt_id),
        FULL,
    )
    .unwrap();
    assert_eq!(posted.receipt_id.as_deref(), Some(receipt_id.as_str()));
    assert_eq!(posted.paid_cents, PAID);
    let replayed = eob(
        &world,
        "right-eob",
        &world.right,
        EobPayment::HeldReceipt(&receipt_id),
        FULL,
    )
    .unwrap();
    assert_eq!(replayed, posted);

    assert_eq!(receipt_count(&world), 1);
    assert_eq!(undeposited(&world, 23), PAID);
    assert_eq!(account_balance(&world, "unapplied_payer_funds"), 0);
    assert_eq!(collected_through(&world, 23), PAID);
    assert_eq!(claim_status(&world, &world.right), "closed");
    assert_eq!(unbalanced_entries(&world.books.db), 0);
    assert_eq!(
        account_balance(&world, "accounts_receivable"),
        aging_total(&world)
    );
    assert_eq!(
        five_parts(&world, &world.wrong),
        (FEE - WRITE_OFF, FEE - WRITE_OFF, 0, 0, 0, 0)
    );

    let correct = self::world();
    correct.books.db.replace_clock(Clock::Fixed(denver(23)));
    paid_by_check(&correct, "right-eob", &correct.right);
    assert_eq!(
        five_parts(&correct, &correct.right),
        (PATIENT, PATIENT, 0, 0, 0, 0)
    );
    assert_eq!(
        five_parts(&world, &world.right),
        five_parts(&correct, &correct.right)
    );
    assert_eq!(
        ledger_kinds(&world, &world.right),
        ledger_kinds(&correct, &correct.right)
    );
    assert_eq!(undeposited(&world, 23), undeposited(&correct, 23));
    assert_eq!(receipt_count(&world), receipt_count(&correct));
    assert_eq!(recoupable(&world, &world.right), PAID);
    assert_eq!(
        recoupable(&world, &world.right),
        recoupable(&correct, &correct.right)
    );

    unpost(&world, &world.right);
    assert_eq!(recoupable(&world, &world.right), 0);
    assert_eq!(receipt_remainders(&world), [(receipt_id.clone(), PAID)]);
    assert_eq!(account_balance(&world, "unapplied_payer_funds"), -PAID);
    assert_eq!(
        five_parts(&world, &world.right),
        (FEE - WRITE_OFF, FEE - WRITE_OFF, 0, 0, 0, 0)
    );
    assert_books(&world);

    eob(
        &world,
        "other-eob",
        &world.other,
        EobPayment::HeldReceipt(&receipt_id),
        FULL,
    )
    .unwrap();
    assert_eq!(recoupable(&world, &world.other), PAID);
    assert_books(&world);
    claims::post_recoupment(
        &world.books.db,
        &request("takeback", "hash"),
        &NewRecoupment {
            claim_id: &world.other.claim_id,
            procedure_id: &world.other.procedure_id,
            amount_cents: 10_000,
            method: InsurerPaymentMethod::Check,
            reason_code: None,
            reason: "Takeback",
        },
    )
    .unwrap();
    assert_eq!(recoupable(&world, &world.other), PAID - 10_000);
    assert_eq!(receipt_remainders(&world), [(receipt_id, 0)]);
    assert_books(&world);
}

#[test]
fn a_held_payment_of_another_payer_and_an_unknown_one_cannot_be_drawn() {
    let world = world();
    let receipt_id = paid_by_check(&world, "wrong-eob", &world.wrong);
    unpost(&world, &world.wrong);

    let another_payer = eob(
        &world,
        "aetna",
        &world.aetna,
        EobPayment::HeldReceipt(&receipt_id),
        partly(1_000),
    );
    assert!(
        matches!(
            another_payer,
            Err(CommandError::Claim(ClaimError::HeldPaymentOfAnotherPayer))
        ),
        "{another_payer:?}"
    );
    let unknown = eob(
        &world,
        "unknown",
        &world.right,
        EobPayment::HeldReceipt(MISSING_RECEIPT),
        partly(1_000),
    );
    assert!(
        matches!(
            unknown,
            Err(CommandError::Claim(ClaimError::UnknownHeldPayment))
        ),
        "{unknown:?}"
    );
}

#[test]
fn a_held_payment_at_an_office_the_reader_may_not_post_at_answers_as_an_unknown_payment() {
    let world = world();
    let south = eob(
        &world,
        "wrong-at-south",
        &world.wrong,
        EobPayment::NewReceipt(InsurerPaymentMethod::Check),
        FULL,
    );
    south.unwrap();
    execute(
        &world.books.db,
        "UPDATE receipt SET office_id = ?1",
        [PRAKARI_CHICAGO_OFFICE],
    );
    unpost(&world, &world.wrong);
    let receipt_id: String = world
        .books
        .db
        .conn()
        .query_row("SELECT id FROM receipt", [], |row| row.get(0))
        .unwrap();

    insert_user(&world.books.db, NORTH_ONLY, "North only");
    create_role(
        &world.books.db,
        NORTH_ONLY,
        "North only",
        &[
            Permission::ClaimAdjudicate,
            Permission::ClaimPostPayment,
            Permission::ClaimView,
        ],
    );
    assign_role(
        &world.books.db,
        NORTH_ONLY,
        NORTH_ONLY,
        Some(PRAKARI_OFFICE),
    );

    let out_of_reach = post_eob_as(
        &world,
        NORTH_ONLY,
        "out-of-reach",
        &world.right,
        EobPayment::HeldReceipt(&receipt_id),
        partly(1_000),
    );
    let unknown = post_eob_as(
        &world,
        NORTH_ONLY,
        "unknown-id",
        &world.right,
        EobPayment::HeldReceipt(MISSING_RECEIPT),
        partly(1_000),
    );
    assert_eq!(format!("{out_of_reach:?}"), format!("{unknown:?}"));
    assert!(
        matches!(
            out_of_reach,
            Err(CommandError::Claim(ClaimError::UnknownHeldPayment))
        ),
        "{out_of_reach:?}"
    );
}

#[test]
fn the_re_post_from_a_held_payment_is_audited_against_the_right_patient() {
    let world = world();
    let receipt_id = paid_by_check(&world, "wrong-eob", &world.wrong);
    unpost(&world, &world.wrong);
    eob(
        &world,
        "right-eob",
        &world.right,
        EobPayment::HeldReceipt(&receipt_id),
        FULL,
    )
    .unwrap();

    let audited: Vec<Option<String>> = world
        .books
        .db
        .conn()
        .prepare("SELECT patient_id FROM audit_event WHERE action = 'apply_carrier_payment'")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(audited, [Some(world.right.patient_id.clone())]);
}

fn plan_a_crown(world: &World, person: &Person) {
    plans::save_plan_version(
        &world.books.db,
        &request(&format!("plan-{}", person.patient_id), "hash"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &office_chart(&world.books.db, &person.patient_id),
            },
            label: "Crown",
            items: &[PlannedItem {
                procedure_code_id: CODE,
                phase: 1,
                target: None,
                material: None,
                alloy: None,
            }],
        },
    )
    .unwrap();
}

fn insurer_estimate_of_the_planned_crown(world: &World, person: &Person) -> i64 {
    let chart_id = office_chart(&world.books.db, &person.patient_id);
    chart_summary::chart_summary(&world.books.db, &reader(), &chart_id)
        .unwrap()
        .plan
        .unwrap()
        .items[0]
        .estimate
        .unwrap()
        .insurer_cents
}

const COVERED_FEE_AT_80_PERCENT: i64 = 144_000;
const ANNUAL_MAX: i64 = 150_000;
const LEFT_AFTER_THE_PAYMENT: i64 = ANNUAL_MAX - PAID;

fn insurer_estimates(world: &World) -> [i64; 3] {
    [&world.wrong, &world.right, &world.other]
        .map(|person| insurer_estimate_of_the_planned_crown(world, person))
}

#[test]
fn an_unposted_payment_gives_the_annual_maximum_back_and_a_redraw_takes_it_from_the_claim_it_lands_on()
 {
    let world = world();
    execute(
        &world.books.db,
        "UPDATE insurance_plan SET deductible_kind = 'amount', deductible_cents = 0, \
         coinsurance_kind = 'percent', coinsurance_percent = 80, \
         annual_max_kind = 'amount', annual_max_cents = ?1 WHERE id = ?2",
        rusqlite::params![ANNUAL_MAX, DELTA_PLAN],
    );
    for person in [&world.wrong, &world.right, &world.other] {
        plan_a_crown(&world, person);
    }
    assert_eq!(insurer_estimates(&world), [COVERED_FEE_AT_80_PERCENT; 3]);

    world.books.db.replace_clock(Clock::Fixed(denver(20)));
    let receipt_id = paid_by_check(&world, "wrong-eob", &world.wrong);
    assert_eq!(
        insurer_estimates(&world),
        [
            LEFT_AFTER_THE_PAYMENT,
            COVERED_FEE_AT_80_PERCENT,
            COVERED_FEE_AT_80_PERCENT
        ]
    );

    world.books.db.replace_clock(Clock::Fixed(denver(21)));
    unpost(&world, &world.wrong);
    assert_eq!(insurer_estimates(&world), [COVERED_FEE_AT_80_PERCENT; 3]);

    world.books.db.replace_clock(Clock::Fixed(denver(23)));
    eob(
        &world,
        "right-eob",
        &world.right,
        EobPayment::HeldReceipt(&receipt_id),
        FULL,
    )
    .unwrap();
    assert_eq!(
        insurer_estimates(&world),
        [
            COVERED_FEE_AT_80_PERCENT,
            LEFT_AFTER_THE_PAYMENT,
            COVERED_FEE_AT_80_PERCENT
        ]
    );

    world.books.db.replace_clock(Clock::Fixed(denver(24)));
    unpost(&world, &world.right);
    assert_eq!(insurer_estimates(&world), [COVERED_FEE_AT_80_PERCENT; 3]);

    world.books.db.replace_clock(Clock::Fixed(denver(25)));
    eob(
        &world,
        "other-eob",
        &world.other,
        EobPayment::HeldReceipt(&receipt_id),
        FULL,
    )
    .unwrap();
    assert_eq!(
        insurer_estimates(&world),
        [
            COVERED_FEE_AT_80_PERCENT,
            COVERED_FEE_AT_80_PERCENT,
            LEFT_AFTER_THE_PAYMENT
        ]
    );

    world.books.db.replace_clock(Clock::Fixed(denver(26)));
    unpost(&world, &world.other);
    assert_eq!(insurer_estimates(&world), [COVERED_FEE_AT_80_PERCENT; 3]);
}
