use chrono::{DateTime, FixedOffset, TimeZone};
use prakari::charges;
use prakari::claims::{self, ClaimAllocation, InsurerPaymentMethod, NewClaim, NewInsuranceReceipt};
use prakari::clinical::{self, CompletedProcedure};
use prakari::commands::{CommandError, Reader};
use prakari::dates::date_text;
use prakari::db::Clock;
use prakari::journal::{self, JournalError};
use prakari::local_time;
use prakari::permissions::Permission;
use prakari::receipts::{self, NewReceipt};
use prakari::reports::catalog::{self, REPORTS};
use prakari::reports::model::{
    Cell, Column, ColumnKind, DefaultPeriod, Definition, Period, PeriodName, Report, ReportError,
    ReportGroup, ReportRequest, Row,
};

use crate::common::*;

const REPORT_NAME: &str = "unapplied_payments";
const NORTH: &str = PRAKARI_OFFICE;
const SOUTH: &str = PRAKARI_CHICAGO_OFFICE;
const BANK: &str = "01JA0000000000000000000121";
const UNAPPLIED_PAYER_FUNDS: &str = "01JA0000000000000000000122";
const DELTA: &str = "01JA0000000000000000000210";
const DELTA_PLAN: &str = "01JA0000000000000000000211";
const DELTA_COVERAGE: &str = "01JA0000000000000000000212";
const AETNA: &str = "01JA0000000000000000000213";
const AETNA_PLAN: &str = "01JA0000000000000000000214";
const AETNA_COVERAGE: &str = "01JA0000000000000000000215";
const CIGNA: &str = "01JA0000000000000000000216";
const CIGNA_PLAN: &str = "01JA0000000000000000000217";
const CIGNA_COVERAGE: &str = "01JA0000000000000000000218";
const NORTH_ONLY: &str = "01JA0000000000000000000291";
const FINANCIAL_ONLY: &str = "01JA0000000000000000000292";
const PRODUCTION_ONLY: &str = "01JA0000000000000000000293";
const AMOUNT_BASIS: &str = "the payment as keyed from the remittance";
const MATCHED_BASIS: &str = "applied to claim lines";
const UNAPPLIED_BASIS: &str = "received less matched";
const MATCHED_STATUS: &str = "Matched";
const UNAPPLIED_STATUS: &str =
    "Unapplied: the payment is larger than the claim lines posted with it";
const RECEIVED_DEF: &str = "The carrier payment as keyed from the remittance, selected by the office-local date of its journal entry. A receipt whose entry was reversed is left out, and a patient receipt is left out.";
const MATCHED_DEF: &str =
    "The sum of the receipt's allocations applied to claim lines that are not reversed.";
const UNAPPLIED_DEF: &str = "Received less matched, held in the Unapplied payer funds account. When above zero the status reads \"Unapplied: the payment is larger than the claim lines posted with it\", or, when any of the receipt's allocations was un-posted from a claim (whether or not all of the unapplied amount came from that), \"Unapplied: un-posted from a claim: \" and the reasons.";
const TOTAL_DEF: &str = "Received equals matched plus unapplied, and equals the payer money posted to the bank and undeposited accounts in the period";

fn denver(year: i32, month: u32, day: u32, hour: u32) -> DateTime<FixedOffset> {
    FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(year, month, day, hour, 0, 0)
        .unwrap()
}

fn payment_books() -> Books {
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
    for (id, name) in [(DELTA, "Delta"), (AETNA, "Aetna"), (CIGNA, "Cigna")] {
        execute(
            &books.db,
            "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, ?3)",
            [id, PRAKARI_PRACTICE, name],
        );
    }
    for (id, carrier_id, name) in [
        (DELTA_PLAN, DELTA, "Delta PPO"),
        (AETNA_PLAN, AETNA, "Aetna PPO"),
        (CIGNA_PLAN, CIGNA, "Cigna PPO"),
    ] {
        execute(
            &books.db,
            "INSERT INTO insurance_plan (id, practice_id, carrier_id, name) VALUES (?1, ?2, ?3, ?4)",
            [id, PRAKARI_PRACTICE, carrier_id, name],
        );
    }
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
    books
}

fn add_patient_with_coverage(
    books: &Books,
    key: &str,
    first: &str,
    last: &str,
    coverage_id: &str,
    plan_id: &str,
) -> String {
    let (patient_id, person_id) = new_patient(&books.db, key, first, last);
    let chart_id = office_chart(&books.db, &patient_id);
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, member_id, ordinal, effective_from) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'MEM-2002', 'primary', '2020-01-01')",
        [coverage_id, &chart_id, plan_id, &person_id],
    );
    chart_id
}

fn limited_reader(books: &Books, user_id: &str, permission: Permission, office: Option<&str>) {
    insert_user(&books.db, user_id, "Limited");
    create_role(&books.db, user_id, "Limited", &[permission]);
    assign_role(&books.db, user_id, user_id, office);
}

fn charge_at(
    books: &Books,
    key: &str,
    chart_id: &str,
    office_id: &str,
    fee: i64,
    on: &str,
) -> String {
    set_practice_fee(&books.db, fee);
    let procedure_id = clinical::complete_procedure(
        &books.db,
        &request(&format!("{key}-complete"), "hash"),
        &CompletedProcedure {
            chart_id,
            procedure_code_id: CODE,
            service_date: date(on),
            provider_id: PRAKARI_PROVIDER,
            office_id,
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
    procedure_id
}

fn claim_for(
    books: &Books,
    key: &str,
    chart_id: &str,
    coverage_id: &str,
    procedure_ids: &[&str],
) -> String {
    let claim_id = claims::create_claim(
        &books.db,
        &request(&format!("{key}-claim"), "hash"),
        &NewClaim {
            chart_id,
            coverage_id,
            procedure_ids,
        },
    )
    .unwrap();
    claims::submit_claim_paper(
        &books.db,
        &request(&format!("{key}-submit"), "hash"),
        &claim_id,
    )
    .unwrap();
    claim_id
}

fn post_carrier(
    books: &Books,
    key: &str,
    office_id: &str,
    carrier_id: &str,
    method: InsurerPaymentMethod,
    amount_cents: i64,
    allocations: &[ClaimAllocation],
) -> String {
    claims::post_insurance_receipt(
        &books.db,
        &request(key, "hash"),
        &NewInsuranceReceipt {
            office_id,
            carrier_id,
            method,
            amount_cents,
            allocations,
        },
    )
    .unwrap()
}

fn run_report(books: &Books, reader: &Reader, request: &ReportRequest) -> Report {
    catalog::run_report(&books.db, reader, REPORT_NAME, request).unwrap()
}

fn cents(cell: &Cell) -> i64 {
    match cell {
        Cell::Number(value) => *value,
        other => panic!("expected a figure, got {other:?}"),
    }
}

fn text(cell: &Cell) -> &str {
    match cell {
        Cell::Text(value) => value,
        other => panic!("expected text, got {other:?}"),
    }
}

fn keys(report: &Report) -> Vec<&str> {
    report.rows.iter().map(|row| row.key.as_str()).collect()
}

fn row_keyed<'a>(report: &'a Report, key: &str) -> &'a Row {
    report
        .rows
        .iter()
        .find(|row| row.key == key)
        .unwrap_or_else(|| panic!("no row {key}"))
}

fn column(key: &str, label: &str, kind: ColumnKind, basis: Option<&str>) -> Column {
    Column {
        key: key.to_string(),
        label: label.to_string(),
        kind,
        basis: basis.map(str::to_string),
        phi: false,
    }
}

fn expected_columns() -> Vec<Column> {
    vec![
        column("carrier", "Carrier", ColumnKind::Text, None),
        column("received", "Received", ColumnKind::Date, None),
        column("tender", "Tender", ColumnKind::Text, None),
        column("amount", "Received", ColumnKind::Money, Some(AMOUNT_BASIS)),
        column(
            "matched",
            "Matched to claims",
            ColumnKind::Money,
            Some(MATCHED_BASIS),
        ),
        column("claims", "Claims", ColumnKind::Count, None),
        column(
            "unapplied",
            "Unapplied",
            ColumnKind::Money,
            Some(UNAPPLIED_BASIS),
        ),
        column("status", "Status", ColumnKind::Text, None),
    ]
}

fn expected_definitions() -> Vec<Definition> {
    vec![
        Definition {
            term: "Received".to_string(),
            text: RECEIVED_DEF.to_string(),
        },
        Definition {
            term: "Matched to claims".to_string(),
            text: MATCHED_DEF.to_string(),
        },
        Definition {
            term: "Unapplied".to_string(),
            text: UNAPPLIED_DEF.to_string(),
        },
        Definition {
            term: "Total".to_string(),
            text: TOTAL_DEF.to_string(),
        },
    ]
}

fn totals_of(amount: i64, matched: i64, unapplied: i64) -> Vec<Cell> {
    vec![
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
        Cell::Number(amount),
        Cell::Number(matched),
        Cell::Empty,
        Cell::Number(unapplied),
        Cell::Empty,
    ]
}

struct ThreeReceipts {
    delta_full: String,
    aetna_full: String,
    cigna_partial: String,
    delta_day: String,
    aetna_day: String,
    cigna_day: String,
}

fn seed_three_receipts(books: &mut Books) -> ThreeReceipts {
    let aetna_chart = add_patient_with_coverage(
        books,
        "aetna-pat",
        "Grace",
        "Hopper",
        AETNA_COVERAGE,
        AETNA_PLAN,
    );
    let cigna_chart = add_patient_with_coverage(
        books,
        "cigna-pat",
        "Alan",
        "Turing",
        CIGNA_COVERAGE,
        CIGNA_PLAN,
    );

    books.db.set_clock(Clock::Fixed(denver(2026, 11, 5, 20)));
    let delta_day = date_text(local_time::local_today(&books.db, NORTH).unwrap());
    assert_ne!(delta_day, date_text(books.db.now_utc().date()));
    let delta_p1 = charge_at(
        books,
        "delta-p1",
        &books.chart_id,
        NORTH,
        50_000,
        "2026-11-05",
    );
    let delta_p2 = charge_at(
        books,
        "delta-p2",
        &books.chart_id,
        NORTH,
        23_250,
        "2026-11-05",
    );
    let delta_claim = claim_for(
        books,
        "delta-c1",
        &books.chart_id,
        DELTA_COVERAGE,
        &[&delta_p1, &delta_p2],
    );
    let delta_full = post_carrier(
        books,
        "delta-receipt",
        NORTH,
        DELTA,
        InsurerPaymentMethod::Eft,
        73_250,
        &[
            ClaimAllocation {
                claim_id: &delta_claim,
                procedure_id: &delta_p1,
                amount_cents: 50_000,
            },
            ClaimAllocation {
                claim_id: &delta_claim,
                procedure_id: &delta_p2,
                amount_cents: 23_250,
            },
        ],
    );

    books.db.set_clock(Clock::Fixed(denver(2026, 11, 10, 12)));
    let aetna_day = date_text(local_time::local_today(&books.db, NORTH).unwrap());
    let aetna_p1 = charge_at(books, "aetna-p1", &aetna_chart, NORTH, 19_000, "2026-11-10");
    let aetna_p2 = charge_at(books, "aetna-p2", &aetna_chart, NORTH, 22_000, "2026-11-10");
    let aetna_c1 = claim_for(
        books,
        "aetna-c1",
        &aetna_chart,
        AETNA_COVERAGE,
        &[&aetna_p1],
    );
    let aetna_c2 = claim_for(
        books,
        "aetna-c2",
        &aetna_chart,
        AETNA_COVERAGE,
        &[&aetna_p2],
    );
    let aetna_full = post_carrier(
        books,
        "aetna-receipt",
        NORTH,
        AETNA,
        InsurerPaymentMethod::Check,
        41_000,
        &[
            ClaimAllocation {
                claim_id: &aetna_c1,
                procedure_id: &aetna_p1,
                amount_cents: 19_000,
            },
            ClaimAllocation {
                claim_id: &aetna_c2,
                procedure_id: &aetna_p2,
                amount_cents: 22_000,
            },
        ],
    );

    books.db.set_clock(Clock::Fixed(denver(2026, 11, 14, 15)));
    let cigna_day = date_text(local_time::local_today(&books.db, NORTH).unwrap());
    let cigna_p1 = charge_at(books, "cigna-p1", &cigna_chart, NORTH, 38_000, "2026-11-14");
    let cigna_c1 = claim_for(
        books,
        "cigna-c1",
        &cigna_chart,
        CIGNA_COVERAGE,
        &[&cigna_p1],
    );
    let cigna_partial = post_carrier(
        books,
        "cigna-receipt",
        NORTH,
        CIGNA,
        InsurerPaymentMethod::Check,
        50_000,
        &[ClaimAllocation {
            claim_id: &cigna_c1,
            procedure_id: &cigna_p1,
            amount_cents: 38_000,
        }],
    );

    ThreeReceipts {
        delta_full,
        aetna_full,
        cigna_partial,
        delta_day,
        aetna_day,
        cigna_day,
    }
}

#[test]
fn three_payer_payments_two_matched_and_one_with_120_unapplied_and_its_reason() {
    let mut books = payment_books();
    let seeded = seed_three_receipts(&mut books);
    let report = run_report(&books, &READER, &ReportRequest::default());

    assert_eq!(report.name, REPORT_NAME);
    assert_eq!(report.title, "Payer payments");
    assert_eq!(report.generated_at, books.db.now_utc());
    assert_eq!(
        report.period,
        Some(Period {
            from: date("2026-11-01"),
            to: date("2026-11-30"),
            label: "Nov 1 to Nov 30, 2026".to_string(),
        })
    );
    assert_eq!(report.office_id, None);
    assert_eq!(report.filters, Vec::new());
    assert_eq!(report.totals_drill, None);
    assert!(!report.drilled);
    assert_eq!(report.columns, expected_columns());
    assert_eq!(report.definitions, expected_definitions());
    assert_eq!(
        keys(&report),
        vec![
            seeded.cigna_partial.as_str(),
            seeded.delta_full.as_str(),
            seeded.aetna_full.as_str(),
        ]
    );

    let partial = &report.rows[0];
    assert_eq!(partial.patient_id, None);
    assert_eq!(partial.drill, None);
    assert_eq!(text(&partial.cells[0]), "Cigna");
    assert_eq!(text(&partial.cells[1]), seeded.cigna_day);
    assert_eq!(text(&partial.cells[2]), "check");
    assert_eq!(cents(&partial.cells[3]), 50_000);
    assert_eq!(cents(&partial.cells[4]), 38_000);
    assert_eq!(cents(&partial.cells[5]), 1);
    assert_eq!(cents(&partial.cells[6]), 12_000);
    assert_eq!(text(&partial.cells[7]), UNAPPLIED_STATUS);

    let delta = &report.rows[1];
    assert_eq!(delta.patient_id, None);
    assert_eq!(delta.drill, None);
    assert_eq!(text(&delta.cells[0]), "Delta");
    assert_eq!(text(&delta.cells[1]), seeded.delta_day);
    assert_eq!(text(&delta.cells[2]), "eft");
    assert_eq!(cents(&delta.cells[3]), 73_250);
    assert_eq!(cents(&delta.cells[4]), 73_250);
    assert_eq!(cents(&delta.cells[5]), 1);
    assert_eq!(cents(&delta.cells[6]), 0);
    assert_eq!(text(&delta.cells[7]), MATCHED_STATUS);

    let aetna = &report.rows[2];
    assert_eq!(aetna.patient_id, None);
    assert_eq!(aetna.drill, None);
    assert_eq!(text(&aetna.cells[0]), "Aetna");
    assert_eq!(text(&aetna.cells[1]), seeded.aetna_day);
    assert_eq!(text(&aetna.cells[2]), "check");
    assert_eq!(cents(&aetna.cells[3]), 41_000);
    assert_eq!(cents(&aetna.cells[4]), 41_000);
    assert_eq!(cents(&aetna.cells[5]), 2);
    assert_eq!(cents(&aetna.cells[6]), 0);
    assert_eq!(text(&aetna.cells[7]), MATCHED_STATUS);

    assert_eq!(report.totals, Some(totals_of(164_250, 152_250, 12_000)));
}

#[test]
fn received_equals_matched_plus_unapplied_and_the_money_posted_to_the_bank_side_accounts() {
    let mut books = payment_books();
    books.db.set_clock(Clock::Fixed(denver(2026, 10, 20, 12)));
    post_carrier(
        &books,
        "october-carrier",
        NORTH,
        DELTA,
        InsurerPaymentMethod::Eft,
        29_500,
        &[],
    );
    let _seeded = seed_three_receipts(&mut books);
    receipts::post_receipt(
        &books.db,
        &request("patient-pay", "hash"),
        &NewReceipt {
            office_id: NORTH,
            payer_person_id: &books.person_id,
            method: "check",
            source: None,
            amount_cents: 13_400,
            allocations: &[],
        },
    )
    .unwrap();

    let report = run_report(&books, &READER, &ReportRequest::default());
    let totals = report.totals.as_ref().expect("totals");
    let received_total = cents(&totals[3]);
    let matched_total = cents(&totals[4]);
    let unapplied_total = cents(&totals[6]);

    assert_eq!(received_total, 164_250);
    assert_eq!(matched_total, 152_250);
    assert_eq!(unapplied_total, 12_000);
    assert_eq!(received_total, matched_total + unapplied_total);

    let period_receipts_sum: i64 = books
        .db
        .conn()
        .query_row(
            "SELECT COALESCE(SUM(receipt.amount_cents), 0) \
             FROM receipt \
             JOIN journal_entry entry ON entry.command_id = receipt.command_id \
             WHERE receipt.payer_kind = 'carrier' \
               AND entry.occurred_on BETWEEN '2026-11-01' AND '2026-11-30'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(received_total, period_receipts_sum);

    let bank_side_debits: i64 = books
        .db
        .conn()
        .query_row(
            "SELECT COALESCE(SUM(line.debit_cents), 0) \
             FROM journal_line line \
             JOIN journal_entry entry ON entry.id = line.entry_id \
             JOIN command ON command.id = entry.command_id \
             JOIN account ON account.id = line.account_id \
             WHERE command.operation = 'post_insurance_receipt' \
               AND account.role IN ('bank', 'undeposited_funds') \
               AND entry.occurred_on BETWEEN '2026-11-01' AND '2026-11-30'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(received_total, bank_side_debits);
}

#[test]
fn the_unapplied_total_equals_the_unapplied_payer_funds_account_movement() {
    let mut books = payment_books();
    books.db.set_clock(Clock::Fixed(denver(2026, 10, 28, 12)));
    post_carrier(
        &books,
        "october-unapplied",
        NORTH,
        DELTA,
        InsurerPaymentMethod::Check,
        17_000,
        &[],
    );
    let seeded = seed_three_receipts(&mut books);
    books.db.set_clock(Clock::Fixed(denver(2026, 11, 18, 12)));
    let zero_claims = post_carrier(
        &books,
        "fully-unapplied",
        NORTH,
        AETNA,
        InsurerPaymentMethod::Eft,
        15_000,
        &[],
    );

    let report = run_report(&books, &READER, &ReportRequest::default());
    assert_eq!(
        keys(&report),
        vec![
            zero_claims.as_str(),
            seeded.cigna_partial.as_str(),
            seeded.delta_full.as_str(),
            seeded.aetna_full.as_str(),
        ]
    );
    let orphan = row_keyed(&report, &zero_claims);
    assert_eq!(cents(&orphan.cells[3]), 15_000);
    assert_eq!(cents(&orphan.cells[4]), 0);
    assert_eq!(cents(&orphan.cells[5]), 0);
    assert_eq!(cents(&orphan.cells[6]), 15_000);
    assert_eq!(text(&orphan.cells[7]), UNAPPLIED_STATUS);

    let unapplied_total = cents(&report.totals.as_ref().expect("totals")[6]);
    let period_net_credit: i64 = books
        .db
        .conn()
        .query_row(
            "SELECT COALESCE(SUM(line.credit_cents) - SUM(line.debit_cents), 0) \
             FROM journal_line line \
             JOIN journal_entry entry ON entry.id = line.entry_id \
             JOIN account ON account.id = line.account_id \
             WHERE account.role = 'unapplied_payer_funds' \
               AND entry.occurred_on BETWEEN '2026-11-01' AND '2026-11-30'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let all_time_net_credit: i64 = books
        .db
        .conn()
        .query_row(
            "SELECT COALESCE(SUM(line.credit_cents) - SUM(line.debit_cents), 0) \
             FROM journal_line line \
             JOIN account ON account.id = line.account_id \
             WHERE account.role = 'unapplied_payer_funds'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(unapplied_total, 27_000);
    assert_eq!(unapplied_total, period_net_credit);
    assert_eq!(all_time_net_credit, 44_000);
}

#[test]
fn a_patient_payment_with_credit_is_not_a_payer_payment() {
    let mut books = payment_books();
    books.db.set_clock(Clock::Fixed(denver(2026, 11, 12, 12)));
    let proc_id = charge_at(&books, "p1", &books.chart_id, NORTH, 38_000, "2026-11-12");
    let claim_id = claim_for(&books, "c1", &books.chart_id, DELTA_COVERAGE, &[&proc_id]);
    let carrier_receipt = post_carrier(
        &books,
        "carrier-pay",
        NORTH,
        DELTA,
        InsurerPaymentMethod::Check,
        50_000,
        &[ClaimAllocation {
            claim_id: &claim_id,
            procedure_id: &proc_id,
            amount_cents: 38_000,
        }],
    );
    let patient_receipt = receipts::post_receipt(
        &books.db,
        &request("patient-credit", "hash"),
        &NewReceipt {
            office_id: NORTH,
            payer_person_id: &books.person_id,
            method: "card",
            source: None,
            amount_cents: 8_000,
            allocations: &[],
        },
    )
    .unwrap();

    let report = run_report(&books, &READER, &ReportRequest::default());
    assert_eq!(keys(&report), vec![carrier_receipt.as_str()]);
    assert!(!keys(&report).contains(&patient_receipt.as_str()));
    assert_eq!(report.totals, Some(totals_of(50_000, 38_000, 12_000)));
}

#[test]
fn a_payment_dated_last_month_is_outside_the_period() {
    let mut books = payment_books();
    books.db.set_clock(Clock::Fixed(denver(2026, 10, 31, 22)));
    assert_eq!(
        date_text(local_time::local_today(&books.db, NORTH).unwrap()),
        "2026-10-31"
    );
    assert_eq!(date_text(books.db.now_utc().date()), "2026-11-01");
    let last_month = post_carrier(
        &books,
        "oct-end",
        NORTH,
        DELTA,
        InsurerPaymentMethod::Check,
        24_000,
        &[],
    );

    books.db.set_clock(Clock::Fixed(denver(2026, 11, 1, 9)));
    let first_day = post_carrier(
        &books,
        "nov-start",
        NORTH,
        AETNA,
        InsurerPaymentMethod::Eft,
        31_000,
        &[],
    );

    books.db.set_clock(Clock::Fixed(denver(2026, 11, 30, 22)));
    assert_eq!(
        date_text(local_time::local_today(&books.db, NORTH).unwrap()),
        "2026-11-30"
    );
    assert_eq!(date_text(books.db.now_utc().date()), "2026-12-01");
    let last_day = post_carrier(
        &books,
        "nov-end",
        NORTH,
        CIGNA,
        InsurerPaymentMethod::Check,
        19_000,
        &[],
    );

    books.db.set_clock(Clock::Fixed(denver(2026, 12, 1, 9)));
    let next_month = post_carrier(
        &books,
        "dec-start",
        NORTH,
        DELTA,
        InsurerPaymentMethod::Eft,
        42_000,
        &[],
    );

    books.db.set_clock(Clock::Fixed(denver(2026, 11, 15, 12)));
    let this_month = run_report(&books, &READER, &ReportRequest::default());
    assert_eq!(
        keys(&this_month),
        vec![first_day.as_str(), last_day.as_str()]
    );
    assert_eq!(this_month.totals, Some(totals_of(50_000, 0, 50_000)));
    assert!(!keys(&this_month).contains(&last_month.as_str()));
    assert!(!keys(&this_month).contains(&next_month.as_str()));

    let october = run_report(
        &books,
        &READER,
        &ReportRequest {
            period: Some(PeriodName::LastMonth),
            ..ReportRequest::default()
        },
    );
    assert_eq!(keys(&october), vec![last_month.as_str()]);
    assert_eq!(october.totals, Some(totals_of(24_000, 0, 24_000)));

    let custom = run_report(
        &books,
        &READER,
        &ReportRequest {
            from: Some(date("2026-11-30")),
            to: Some(date("2026-12-01")),
            ..ReportRequest::default()
        },
    );
    assert_eq!(keys(&custom), vec![next_month.as_str(), last_day.as_str()]);
    assert_eq!(custom.totals, Some(totals_of(61_000, 0, 61_000)));

    assert!(matches!(
        catalog::run_report(
            &books.db,
            &READER,
            REPORT_NAME,
            &ReportRequest {
                from: Some(date("2026-11-01")),
                ..ReportRequest::default()
            }
        ),
        Err(ReportError::MissingDate("to"))
    ));
    assert!(matches!(
        catalog::run_report(
            &books.db,
            &READER,
            REPORT_NAME,
            &ReportRequest {
                to: Some(date("2026-11-30")),
                ..ReportRequest::default()
            }
        ),
        Err(ReportError::MissingDate("from"))
    ));
    assert!(matches!(
        catalog::run_report(
            &books.db,
            &READER,
            REPORT_NAME,
            &ReportRequest {
                from: Some(date("2026-11-20")),
                to: Some(date("2026-11-10")),
                ..ReportRequest::default()
            }
        ),
        Err(ReportError::InvalidDate)
    ));
}

#[test]
fn a_payment_at_an_office_the_reader_lacks_is_left_out() {
    let mut books = payment_books();
    books.db.set_clock(Clock::Fixed(denver(2026, 11, 12, 12)));
    let north_proc = charge_at(&books, "n-p", &books.chart_id, NORTH, 30_000, "2026-11-12");
    let north_claim = claim_for(
        &books,
        "n-c",
        &books.chart_id,
        DELTA_COVERAGE,
        &[&north_proc],
    );
    let north_receipt = post_carrier(
        &books,
        "north-pay",
        NORTH,
        DELTA,
        InsurerPaymentMethod::Eft,
        42_000,
        &[ClaimAllocation {
            claim_id: &north_claim,
            procedure_id: &north_proc,
            amount_cents: 30_000,
        }],
    );
    let south_receipt = post_carrier(
        &books,
        "south-pay",
        SOUTH,
        AETNA,
        InsurerPaymentMethod::Check,
        25_000,
        &[],
    );

    limited_reader(&books, NORTH_ONLY, Permission::ReportFinancial, Some(NORTH));
    let north_only = Reader {
        user_id: NORTH_ONLY,
    };
    let restricted = run_report(&books, &north_only, &ReportRequest::default());
    assert_eq!(keys(&restricted), vec![north_receipt.as_str()]);
    assert!(!keys(&restricted).contains(&south_receipt.as_str()));
    assert_eq!(restricted.totals, Some(totals_of(42_000, 30_000, 12_000)));

    let forbidden_office = run_report(
        &books,
        &north_only,
        &ReportRequest {
            office_id: Some(SOUTH.to_string()),
            ..ReportRequest::default()
        },
    );
    assert_eq!(forbidden_office.rows, Vec::new());
    assert_eq!(forbidden_office.totals, Some(totals_of(0, 0, 0)));

    let all_offices = run_report(&books, &READER, &ReportRequest::default());
    assert_eq!(
        keys(&all_offices),
        vec![south_receipt.as_str(), north_receipt.as_str()]
    );
    assert_eq!(all_offices.totals, Some(totals_of(67_000, 30_000, 37_000)));

    let south_only = run_report(
        &books,
        &READER,
        &ReportRequest {
            office_id: Some(SOUTH.to_string()),
            ..ReportRequest::default()
        },
    );
    assert_eq!(south_only.office_id.as_deref(), Some(SOUTH));
    assert_eq!(keys(&south_only), vec![south_receipt.as_str()]);
    assert_eq!(south_only.totals, Some(totals_of(25_000, 0, 25_000)));
}

#[test]
fn the_report_is_hidden_without_report_financial() {
    let books = payment_books();
    limited_reader(&books, FINANCIAL_ONLY, Permission::ReportFinancial, None);
    limited_reader(&books, PRODUCTION_ONLY, Permission::ReportProduction, None);

    let financial = Reader {
        user_id: FINANCIAL_ONLY,
    };
    let production = Reader {
        user_id: PRODUCTION_ONLY,
    };

    let definition = REPORTS
        .iter()
        .find(|def| def.name == REPORT_NAME)
        .expect("catalog definition");
    assert_eq!(definition.key, 'm');
    assert_eq!(definition.title, "Payer payments");
    assert_eq!(definition.group, ReportGroup::Money);
    assert_eq!(definition.permission, Permission::ReportFinancial);
    assert_eq!(definition.default_period, DefaultPeriod::ThisMonth);
    assert!(definition.filters.is_empty());
    assert!(definition.group_by.is_empty());

    let financial_names: Vec<&str> = catalog::index(&books.db, &financial)
        .unwrap()
        .into_iter()
        .map(|def| def.name)
        .collect();
    assert!(financial_names.contains(&REPORT_NAME));

    let production_names: Vec<&str> = catalog::index(&books.db, &production)
        .unwrap()
        .into_iter()
        .map(|def| def.name)
        .collect();
    assert!(!production_names.contains(&REPORT_NAME));

    let before_denied: i64 = count(
        &books.db,
        "SELECT COUNT(*) FROM audit_event WHERE outcome = 'denied'",
    );
    assert!(matches!(
        catalog::run_report(
            &books.db,
            &production,
            REPORT_NAME,
            &ReportRequest::default()
        ),
        Err(ReportError::NotFound)
    ));
    let (denied_count, denied_permission): (i64, String) = books
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*), MAX(permission) FROM audit_event \
             WHERE user_id = ?1 AND action = ?2 AND outcome = 'denied'",
            [PRODUCTION_ONLY, REPORT_NAME],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(denied_count, 1);
    assert_eq!(denied_permission, Permission::ReportFinancial.as_str());
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM audit_event WHERE outcome = 'denied'",
        ),
        before_denied + 1
    );

    assert!(matches!(
        catalog::run_report(
            &books.db,
            &financial,
            REPORT_NAME,
            &ReportRequest {
                carrier_id: Some(DELTA.to_string()),
                ..ReportRequest::default()
            }
        ),
        Err(ReportError::Invalid("carrier_id"))
    ));
}

#[test]
fn rows_order_by_unapplied_descending_then_received_date_then_receipt_id() {
    let mut books = payment_books();
    books.db.set_clock(Clock::Fixed(denver(2026, 11, 18, 12)));
    let later_tie = post_carrier(
        &books,
        "later-tie",
        NORTH,
        DELTA,
        InsurerPaymentMethod::Check,
        10_000,
        &[],
    );

    books.db.set_clock(Clock::Fixed(denver(2026, 11, 8, 12)));
    let same_day_first_posted = post_carrier(
        &books,
        "same-day-1",
        NORTH,
        AETNA,
        InsurerPaymentMethod::Check,
        10_000,
        &[],
    );
    let same_day_second_posted = post_carrier(
        &books,
        "same-day-2",
        NORTH,
        CIGNA,
        InsurerPaymentMethod::Eft,
        10_000,
        &[],
    );
    assert!(same_day_second_posted < same_day_first_posted);

    books.db.set_clock(Clock::Fixed(denver(2026, 11, 22, 12)));
    let largest = post_carrier(
        &books,
        "largest",
        NORTH,
        DELTA,
        InsurerPaymentMethod::Eft,
        25_000,
        &[],
    );

    let report = run_report(&books, &READER, &ReportRequest::default());
    assert_eq!(
        keys(&report),
        vec![
            largest.as_str(),
            same_day_second_posted.as_str(),
            same_day_first_posted.as_str(),
            later_tie.as_str(),
        ]
    );
}

#[test]
fn a_voided_carrier_receipt_is_left_out() {
    let mut books = payment_books();
    books.db.set_clock(Clock::Fixed(denver(2026, 11, 12, 12)));
    let proc_id = charge_at(
        &books,
        "void-p",
        &books.chart_id,
        NORTH,
        40_000,
        "2026-11-12",
    );
    let claim_id = claim_for(
        &books,
        "void-c",
        &books.chart_id,
        DELTA_COVERAGE,
        &[&proc_id],
    );
    let standing = post_carrier(
        &books,
        "standing",
        NORTH,
        DELTA,
        InsurerPaymentMethod::Eft,
        40_000,
        &[ClaimAllocation {
            claim_id: &claim_id,
            procedure_id: &proc_id,
            amount_cents: 40_000,
        }],
    );
    let voided = post_carrier(
        &books,
        "voided",
        NORTH,
        AETNA,
        InsurerPaymentMethod::Check,
        15_000,
        &[],
    );
    let voided_entry_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT entry.id FROM receipt \
             JOIN journal_entry entry ON entry.command_id = receipt.command_id \
             WHERE receipt.id = ?1",
            [&voided],
            |row| row.get(0),
        )
        .unwrap();
    assert!(matches!(
        journal::reverse_entry(
            &books.db,
            &request("cannot-reverse-carrier", "hash"),
            &voided_entry_id,
            date("2026-11-12"),
        ),
        Err(CommandError::Journal(
            JournalError::ClaimEntryBelongsToClaims
        ))
    ));
    execute(
        &books.db,
        "UPDATE journal_entry SET state = 'reversed' WHERE id = ?1",
        [&voided_entry_id],
    );

    let report = run_report(&books, &READER, &ReportRequest::default());
    assert_eq!(keys(&report), vec![standing.as_str()]);
    assert!(!keys(&report).contains(&voided.as_str()));
    assert_eq!(report.totals, Some(totals_of(40_000, 40_000, 0)));
}
