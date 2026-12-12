use crate::common::*;
use chrono::{FixedOffset, TimeZone};
use prakari::charges;
use prakari::chart_summary;
use prakari::claims::{self, EobLine, EobPayment, InsurerPaymentMethod, NewClaim, NewEob};
use prakari::clinical::{self, CompletedProcedure};
use prakari::commands::Reader;
use prakari::db::Clock;
use prakari::imports::{self, HistoricalLine, HistoricalLines};
use prakari::journal;
use prakari::outreach::{self, OutreachReason};
use prakari::permissions::Permission;
use prakari::receipts::{self, NewAllocation, NewReceipt, Tender};
use prakari::reports::catalog;
use prakari::reports::model::{Cell, Column, ColumnKind, Report, ReportError, ReportRequest, Row};

const NORTH: &str = PRAKARI_OFFICE;
const SOUTH: &str = PRAKARI_CHICAGO_OFFICE;
const DELTA: &str = "01JA0000000000000000000210";
const DELTA_PLAN: &str = "01JA0000000000000000000211";
const DELTA_SCHEDULE: &str = "01JA0000000000000000000212";
const AETNA: &str = "01JA0000000000000000000213";
const AETNA_PLAN: &str = "01JA0000000000000000000214";
const AETNA_SCHEDULE: &str = "01JA0000000000000000000215";
const NORTH_ONLY: &str = "01JA0000000000000000000291";
const PRODUCTION_ONLY: &str = "01JA0000000000000000000292";
const TODAY_YEAR: i32 = 2026;
const TODAY_MONTH: u32 = 11;
const TODAY_DAY: u32 = 15;

fn denver_noon(year: i32, month: u32, day: u32) -> chrono::DateTime<FixedOffset> {
    FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(year, month, day, 12, 0, 0)
        .unwrap()
}

fn utc_instant(
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
) -> chrono::DateTime<FixedOffset> {
    FixedOffset::east_opt(0)
        .unwrap()
        .with_ymd_and_hms(year, month, day, hour, minute, second)
        .unwrap()
}

fn set_today(books: &mut Books) {
    books.db.set_clock(Clock::Fixed(denver_noon(
        TODAY_YEAR,
        TODAY_MONTH,
        TODAY_DAY,
    )));
}

fn set_day(books: &mut Books, year: i32, month: u32, day: u32) {
    books
        .db
        .set_clock(Clock::Fixed(denver_noon(year, month, day)));
}

fn aging_books() -> Books {
    let mut books = books();
    set_today(&mut books);
    file_billing_identifiers(&books.db);
    books
}

fn add_carrier_and_plan(
    books: &Books,
    carrier_id: &str,
    carrier_name: &str,
    plan_id: &str,
    plan_name: &str,
    schedule_id: &str,
) {
    execute(
        &books.db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, ?3)",
        [carrier_id, PRAKARI_PRACTICE, carrier_name],
    );
    execute(
        &books.db,
        "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, ?3)",
        [schedule_id, PRAKARI_PRACTICE, plan_name],
    );
    execute(
        &books.db,
        "INSERT INTO insurance_plan (id, practice_id, carrier_id, name, allowed_fee_schedule_id) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        [
            plan_id,
            PRAKARI_PRACTICE,
            carrier_id,
            plan_name,
            schedule_id,
        ],
    );
}

fn add_coverage(
    books: &Books,
    coverage_id: &str,
    chart_id: &str,
    plan_id: &str,
    person_id: &str,
    ordinal: &str,
) {
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, \
          member_id, ordinal, effective_from) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'MEM-1001', ?5, '2020-01-01')",
        [coverage_id, chart_id, plan_id, person_id, ordinal],
    );
}

fn add_patient(books: &Books, key: &str, first: &str, last: &str) -> (String, String, String) {
    let (patient_id, person_id) = new_patient(&books.db, key, first, last);
    let chart_id = office_chart(&books.db, &patient_id);
    (patient_id, person_id, chart_id)
}

fn add_code_with_fee(books: &Books, code_id: &str, code: &str, fee_cents: i64) {
    insert_code(&books.db, code_id, code);
    insert_fee(&books.db, PRACTICE_SCHEDULE, code_id, Some(fee_cents));
}

fn charge_procedure(
    books: &Books,
    key: &str,
    chart_id: &str,
    code_id: &str,
    office_id: &str,
    service_on: &str,
) -> (String, String) {
    let procedure_id = clinical::complete_procedure(
        &books.db,
        &request(&format!("{key}-complete"), "hash"),
        &CompletedProcedure {
            chart_id,
            procedure_code_id: code_id,
            service_date: date(service_on),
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
    let entry_id = charges::post_charge(
        &books.db,
        &request(&format!("{key}-charge"), "hash"),
        &procedure_id,
    )
    .unwrap();
    (procedure_id, entry_id)
}

fn submit_claim(
    books: &Books,
    key: &str,
    chart_id: &str,
    coverage_id: &str,
    procedure_id: &str,
) -> String {
    let claim_id = claims::create_claim(
        &books.db,
        &request(&format!("{key}-create"), "hash"),
        &NewClaim {
            chart_id,
            coverage_id,
            procedure_ids: &[procedure_id],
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

fn run_aging(books: &Books, request: &ReportRequest) -> Report {
    catalog::run_report(&books.db, &READER, "ar_aging", request).unwrap()
}

fn definition_text<'a>(report: &'a Report, term: &str) -> &'a str {
    report
        .definitions
        .iter()
        .find(|definition| definition.term == term)
        .map(|definition| definition.text.as_str())
        .unwrap_or_else(|| panic!("missing definition {term}"))
}

fn bucket_row(key: &str, label: &str, patient: i64, insurance: i64, write_off: i64) -> Row {
    Row {
        key: key.to_string(),
        cells: vec![
            Cell::Text(label.to_string()),
            Cell::Number(patient),
            Cell::Number(insurance),
            Cell::Number(write_off),
            Cell::Number(patient + insurance + write_off),
        ],
        drill: Some(key.to_string()),
        patient_id: None,
    }
}

fn totals_cells(patient: i64, insurance: i64, write_off: i64) -> Vec<Cell> {
    vec![
        Cell::Empty,
        Cell::Number(patient),
        Cell::Number(insurance),
        Cell::Number(write_off),
        Cell::Number(patient + insurance + write_off),
    ]
}

fn gl_ar_cents(books: &Books, office_ids: &[&str]) -> i64 {
    let placeholders = (1..=office_ids.len())
        .map(|index| format!("?{index}"))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "SELECT COALESCE(SUM(line.debit_cents) - SUM(line.credit_cents), 0) \
         FROM journal_line line \
         JOIN account ON account.id = line.account_id AND account.role = 'accounts_receivable' \
         JOIN chart ON chart.id = line.chart_id AND chart.role = 'office' \
         WHERE line.responsible_person_id IS NOT NULL \
           AND line.office_id IN ({placeholders})"
    );
    books
        .db
        .conn()
        .query_row(
            &sql,
            rusqlite::params_from_iter(office_ids.iter().copied()),
            |row| row.get(0),
        )
        .unwrap()
}

fn limited_reader(books: &Books, user_id: &str, permission: Permission, office: Option<&str>) {
    let role_id = format!("role-{user_id}");
    insert_user(&books.db, user_id, "Limited reader");
    create_role(&books.db, &role_id, &role_id, &[permission]);
    assign_role(&books.db, user_id, &role_id, office);
}

#[test]
fn a_patient_balance_75_days_old_and_a_claim_40_days_old_sit_in_separate_columns_and_buckets() {
    let mut books = aging_books();
    add_carrier_and_plan(
        &books,
        DELTA,
        "Delta",
        DELTA_PLAN,
        "Delta PPO",
        DELTA_SCHEDULE,
    );
    let patient_code = "01JA0000000000000000000301";
    let insurance_code = "01JA0000000000000000000302";
    add_code_with_fee(&books, patient_code, "D2391", 48_000);
    add_code_with_fee(&books, insurance_code, "D2740", 120_000);
    insert_fee(&books.db, DELTA_SCHEDULE, insurance_code, Some(120_000));

    let (_, insured_person, insured_chart) =
        add_patient(&books, "insured-patient", "Nora", "Vance");
    add_coverage(
        &books,
        "01JA0000000000000000000311",
        &insured_chart,
        DELTA_PLAN,
        &insured_person,
        "primary",
    );

    set_day(&mut books, 2026, 9, 1);
    charge_procedure(
        &books,
        "patient-75d",
        &books.chart_id,
        patient_code,
        NORTH,
        "2026-09-01",
    );
    let (insured_proc, _) = charge_procedure(
        &books,
        "insured-75d",
        &insured_chart,
        insurance_code,
        NORTH,
        "2026-09-01",
    );

    set_day(&mut books, 2026, 10, 6);
    submit_claim(
        &books,
        "claim-40d",
        &insured_chart,
        "01JA0000000000000000000311",
        &insured_proc,
    );

    set_today(&mut books);
    let report = run_aging(&books, &ReportRequest::default());

    assert_eq!(report.name, "ar_aging");
    assert_eq!(report.title, "AR aging");
    assert_eq!(report.period, None);
    assert_eq!(report.office_id, None);
    assert_eq!(report.filters, Vec::new());
    assert_eq!(report.totals_drill, Some("all".to_string()));
    assert!(!report.drilled);
    assert_eq!(
        report.columns,
        vec![
            Column {
                key: "bucket".to_string(),
                label: "Age".to_string(),
                kind: ColumnKind::Text,
                basis: None,
                phi: false,
            },
            Column {
                key: "patient".to_string(),
                label: "Patient".to_string(),
                kind: ColumnKind::Money,
                basis: Some(
                    "what patients owe, net of what payers are expected to pay, aged from the service date"
                        .to_string(),
                ),
                phi: false,
            },
            Column {
                key: "insurance".to_string(),
                label: "Insurance".to_string(),
                kind: ColumnKind::Money,
                basis: Some(
                    "what payers still owe on open claims, aged from the claim's submission, plus the insurer's estimate on charges not yet submitted, aged from the service date"
                        .to_string(),
                ),
                phi: false,
            },
            Column {
                key: "write_off".to_string(),
                label: "Write-off pending".to_string(),
                kind: ColumnKind::Money,
                basis: Some(
                    "expected contractual write-offs, held until the last payer pays or estimated before submission, aged from the service date"
                        .to_string(),
                ),
                phi: false,
            },
            Column {
                key: "total".to_string(),
                label: "Total".to_string(),
                kind: ColumnKind::Money,
                basis: Some("the receivable account".to_string()),
                phi: false,
            },
        ]
    );
    assert_eq!(
        report.rows,
        vec![
            bucket_row("0-30", "0-30 days", 0, 0, 0),
            bucket_row("31-60", "31-60 days", 0, 120_000, 0),
            bucket_row("61-90", "61-90 days", 48_000, 0, 0),
            bucket_row("90+", "90+ days", 0, 0, 0),
        ]
    );
    assert_eq!(report.totals, Some(totals_cells(48_000, 120_000, 0)));
}

#[test]
fn bucket_edges_30_31_60_61_90_and_91_days() {
    let mut books = aging_books();
    add_carrier_and_plan(
        &books,
        DELTA,
        "Delta",
        DELTA_PLAN,
        "Delta PPO",
        DELTA_SCHEDULE,
    );
    let cases = [
        ("01JA0000000000000000000321", "D1001", 11_100, "2026-10-16"),
        ("01JA0000000000000000000322", "D1002", 22_200, "2026-10-15"),
        ("01JA0000000000000000000323", "D1003", 33_300, "2026-09-16"),
        ("01JA0000000000000000000324", "D1004", 44_400, "2026-09-15"),
        ("01JA0000000000000000000325", "D1005", 55_500, "2026-08-17"),
        ("01JA0000000000000000000326", "D1006", 66_600, "2026-08-16"),
    ];
    for (index, (code_id, code, fee, on)) in cases.iter().enumerate() {
        add_code_with_fee(&books, code_id, code, *fee);
        charge_procedure(
            &books,
            &format!("edge-{index}"),
            &books.chart_id,
            code_id,
            NORTH,
            on,
        );
    }

    let claim_code = "01JA0000000000000000000327";
    add_code_with_fee(&books, claim_code, "D1007", 77_700);
    insert_fee(&books.db, DELTA_SCHEDULE, claim_code, Some(77_700));
    let (_, person_id, chart_id) = add_patient(&books, "utc-boundary", "Caleb", "Stone");
    add_coverage(
        &books,
        "01JA0000000000000000000328",
        &chart_id,
        DELTA_PLAN,
        &person_id,
        "primary",
    );
    let (claim_proc, _) = charge_procedure(
        &books,
        "claim-utc-edge",
        &chart_id,
        claim_code,
        NORTH,
        "2026-08-20",
    );
    books
        .db
        .set_clock(Clock::Fixed(utc_instant(2026, 10, 16, 2, 0, 0)));
    submit_claim(
        &books,
        "claim-utc-submit",
        &chart_id,
        "01JA0000000000000000000328",
        &claim_proc,
    );

    set_today(&mut books);
    let report = run_aging(&books, &ReportRequest::default());

    assert_eq!(
        report.rows,
        vec![
            bucket_row("0-30", "0-30 days", 11_100, 0, 0),
            bucket_row("31-60", "31-60 days", 22_200 + 33_300, 77_700, 0),
            bucket_row("61-90", "61-90 days", 44_400 + 55_500, 0, 0),
            bucket_row("90+", "90+ days", 66_600, 0, 0),
        ]
    );
    assert_eq!(report.totals, Some(totals_cells(233_100, 77_700, 0)));
}

#[test]
fn the_total_equals_the_accounts_receivable_account_with_a_held_write_off_an_unassigned_line_and_an_overpaid_procedure()
 {
    let mut books = aging_books();
    add_carrier_and_plan(
        &books,
        DELTA,
        "Delta",
        DELTA_PLAN,
        "Delta PPO",
        DELTA_SCHEDULE,
    );
    add_carrier_and_plan(
        &books,
        AETNA,
        "Aetna",
        AETNA_PLAN,
        "Aetna PPO",
        AETNA_SCHEDULE,
    );

    let crown_code = "01JA0000000000000000000331";
    let overpaid_code = "01JA0000000000000000000332";
    add_code_with_fee(&books, crown_code, "D2740", 145_000);
    insert_fee(&books.db, DELTA_SCHEDULE, crown_code, Some(118_000));
    insert_fee(&books.db, AETNA_SCHEDULE, crown_code, Some(118_000));
    add_code_with_fee(&books, overpaid_code, "D2391", 50_000);

    add_coverage(
        &books,
        "01JA0000000000000000000333",
        &books.chart_id,
        DELTA_PLAN,
        &books.person_id,
        "primary",
    );
    add_coverage(
        &books,
        "01JA0000000000000000000334",
        &books.chart_id,
        AETNA_PLAN,
        &books.person_id,
        "secondary",
    );

    set_day(&mut books, 2026, 9, 1);
    let (crown_proc, _) = charge_procedure(
        &books,
        "cob-crown",
        &books.chart_id,
        crown_code,
        NORTH,
        "2026-09-01",
    );
    set_day(&mut books, 2026, 9, 10);
    let primary_claim = submit_claim(
        &books,
        "cob-primary",
        &books.chart_id,
        "01JA0000000000000000000333",
        &crown_proc,
    );
    set_day(&mut books, 2026, 9, 25);
    claims::post_eob(
        &books.db,
        &request("cob-primary-eob", "hash"),
        &NewEob {
            claim_id: &primary_claim,
            office_id: NORTH,
            payment: EobPayment::NewReceipt(InsurerPaymentMethod::Check),
            lines: &[EobLine {
                procedure_id: &crown_proc,
                allowed_cents: 118_000,
                write_off_cents: 27_000,
                insurer_cents: 59_000,
                patient_cents: 59_000,
                open_cents: 0,
                reason_codes: &[],
            }],
        },
    )
    .unwrap();
    let follow_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM claim WHERE follows_claim_id = ?1",
            [&primary_claim],
            |row| row.get(0),
        )
        .unwrap();
    set_day(&mut books, 2026, 10, 26);
    claims::submit_claim_paper(&books.db, &request("cob-follow-submit", "hash"), &follow_id)
        .unwrap();

    let (_, _, unassigned_chart) = add_patient(&books, "unassigned-patient", "Elena", "Reyes");
    set_day(&mut books, 2026, 8, 5);
    imports::import_historical_lines(
        &books.db,
        &request("historical-lines", "hash"),
        &HistoricalLines {
            chart_id: &unassigned_chart,
            source: "legacy",
            cutoff_on: date("2026-08-04"),
            lines: &[
                HistoricalLine {
                    external_id: "hist-1",
                    occurred_on: date("2026-08-01"),
                    debit_cents: 80_000,
                    credit_cents: 0,
                    kind: None,
                    provider_id: None,
                },
                HistoricalLine {
                    external_id: "hist-2",
                    occurred_on: date("2026-08-04"),
                    debit_cents: 0,
                    credit_cents: 15_000,
                    kind: None,
                    provider_id: None,
                },
            ],
        },
    )
    .unwrap();

    let (_, overpaid_person, overpaid_chart) =
        add_patient(&books, "overpaid-patient", "Marcus", "Lin");
    set_day(&mut books, 2026, 11, 5);
    let (overpaid_proc, charge_entry) = charge_procedure(
        &books,
        "overpaid-proc",
        &overpaid_chart,
        overpaid_code,
        NORTH,
        "2026-11-05",
    );
    receipts::post_receipt(
        &books.db,
        &request("overpaid-payment", "hash"),
        &NewReceipt {
            office_id: NORTH,
            payer_person_id: &overpaid_person,
            method: Tender::Card.as_str(),
            source: None,
            amount_cents: 20_000,
            allocations: &[NewAllocation {
                procedure_id: &overpaid_proc,
                amount_cents: 20_000,
            }],
        },
    )
    .unwrap();
    journal::reverse_entry(
        &books.db,
        &request("reverse-overpaid-charge", "hash"),
        &charge_entry,
        date("2026-11-05"),
    )
    .unwrap();

    set_today(&mut books);
    let report = run_aging(&books, &ReportRequest::default());

    assert_eq!(
        report.rows,
        vec![
            bucket_row("0-30", "0-30 days", -20_000, 59_000, 0),
            bucket_row("31-60", "31-60 days", 0, 0, 0),
            bucket_row("61-90", "61-90 days", 0, 0, 27_000),
            bucket_row("90+", "90+ days", 65_000, 0, 0),
        ]
    );
    let expected_total = 45_000 + 59_000 + 27_000;
    assert_eq!(report.totals, Some(totals_cells(45_000, 59_000, 27_000)));
    assert_eq!(gl_ar_cents(&books, &[NORTH]), expected_total);
    assert_eq!(
        definition_text(&report, "Total"),
        "Equals the balance of the accounts receivable account at the offices you may see"
    );
}

#[test]
fn the_parts_per_person_equal_the_ledger_split() {
    let mut books = aging_books();
    add_carrier_and_plan(
        &books,
        DELTA,
        "Delta",
        DELTA_PLAN,
        "Delta PPO",
        DELTA_SCHEDULE,
    );
    add_carrier_and_plan(
        &books,
        AETNA,
        "Aetna",
        AETNA_PLAN,
        "Aetna PPO",
        AETNA_SCHEDULE,
    );

    let crown_code = "01JA0000000000000000000341";
    let filling_code = "01JA0000000000000000000342";
    let partial_code = "01JA0000000000000000000343";
    add_code_with_fee(&books, crown_code, "D2740", 145_000);
    insert_fee(&books.db, DELTA_SCHEDULE, crown_code, Some(118_000));
    insert_fee(&books.db, AETNA_SCHEDULE, crown_code, Some(118_000));
    add_code_with_fee(&books, filling_code, "D2392", 31_000);
    add_code_with_fee(&books, partial_code, "D2750", 100_000);
    insert_fee(&books.db, DELTA_SCHEDULE, partial_code, Some(100_000));

    add_coverage(
        &books,
        "01JA0000000000000000000344",
        &books.chart_id,
        DELTA_PLAN,
        &books.person_id,
        "primary",
    );
    add_coverage(
        &books,
        "01JA0000000000000000000345",
        &books.chart_id,
        AETNA_PLAN,
        &books.person_id,
        "secondary",
    );
    let (crown_proc, _) = charge_procedure(
        &books,
        "p1-crown",
        &books.chart_id,
        crown_code,
        NORTH,
        "2026-09-10",
    );
    charge_procedure(
        &books,
        "p1-filling",
        &books.chart_id,
        filling_code,
        NORTH,
        "2026-10-01",
    );
    let p1_claim = submit_claim(
        &books,
        "p1-primary",
        &books.chart_id,
        "01JA0000000000000000000344",
        &crown_proc,
    );
    claims::post_eob(
        &books.db,
        &request("p1-primary-eob", "hash"),
        &NewEob {
            claim_id: &p1_claim,
            office_id: NORTH,
            payment: EobPayment::NewReceipt(InsurerPaymentMethod::Check),
            lines: &[EobLine {
                procedure_id: &crown_proc,
                allowed_cents: 118_000,
                write_off_cents: 27_000,
                insurer_cents: 59_000,
                patient_cents: 59_000,
                open_cents: 0,
                reason_codes: &[],
            }],
        },
    )
    .unwrap();

    let (p2_patient, p2_person, p2_chart) = add_patient(&books, "p2", "Dana", "Solis");
    add_coverage(
        &books,
        "01JA0000000000000000000346",
        &p2_chart,
        DELTA_PLAN,
        &p2_person,
        "primary",
    );
    let (p2_proc, _) = charge_procedure(
        &books,
        "p2-proc",
        &p2_chart,
        partial_code,
        NORTH,
        "2026-10-05",
    );
    let p2_claim = submit_claim(
        &books,
        "p2-claim",
        &p2_chart,
        "01JA0000000000000000000346",
        &p2_proc,
    );
    claims::post_eob(
        &books.db,
        &request("p2-eob", "hash"),
        &NewEob {
            claim_id: &p2_claim,
            office_id: NORTH,
            payment: EobPayment::NewReceipt(InsurerPaymentMethod::Check),
            lines: &[EobLine {
                procedure_id: &p2_proc,
                allowed_cents: 100_000,
                write_off_cents: 0,
                insurer_cents: 40_000,
                patient_cents: 35_000,
                open_cents: 25_000,
                reason_codes: &[],
            }],
        },
    )
    .unwrap();

    let (p3_patient, p3_person, p3_chart) = add_patient(&books, "p3", "Owen", "Kerr");
    set_day(&mut books, 2026, 8, 10);
    imports::import_historical_lines(
        &books.db,
        &request("p3-hist", "hash"),
        &HistoricalLines {
            chart_id: &p3_chart,
            source: "legacy",
            cutoff_on: date("2026-08-05"),
            lines: &[HistoricalLine {
                external_id: "p3-line-1",
                occurred_on: date("2026-08-05"),
                debit_cents: 42_000,
                credit_cents: 0,
                kind: None,
                provider_id: None,
            }],
        },
    )
    .unwrap();
    set_today(&mut books);
    let (p3_proc, p3_charge) = charge_procedure(
        &books,
        "p3-over",
        &p3_chart,
        filling_code,
        NORTH,
        "2026-11-10",
    );
    receipts::post_receipt(
        &books.db,
        &request("p3-pay", "hash"),
        &NewReceipt {
            office_id: NORTH,
            payer_person_id: &p3_person,
            method: Tender::Cash.as_str(),
            source: None,
            amount_cents: 12_000,
            allocations: &[NewAllocation {
                procedure_id: &p3_proc,
                amount_cents: 12_000,
            }],
        },
    )
    .unwrap();
    journal::reverse_entry(
        &books.db,
        &request("p3-rev", "hash"),
        &p3_charge,
        date("2026-11-15"),
    )
    .unwrap();

    let mut patient_sum = 0;
    let mut insurance_sum = 0;
    let mut write_off_sum = 0;
    let mut balance_sum = 0;
    for (patient_id, chart_id) in [
        (books.patient_id.as_str(), books.chart_id.as_str()),
        (p2_patient.as_str(), p2_chart.as_str()),
        (p3_patient.as_str(), p3_chart.as_str()),
    ] {
        let ledger = receipts::patient_ledger(&books.db, &READER, patient_id).unwrap();
        let summary = chart_summary::chart_summary(&books.db, &READER, chart_id).unwrap();
        let money = summary.money.unwrap();
        assert_eq!(money.balance_cents, ledger.balance_cents);
        assert_eq!(money.patient_due_cents, ledger.patient_due_cents);
        assert_eq!(
            money.insurance_pending_cents,
            ledger.insurance_pending_cents
        );
        assert_eq!(
            money.write_off_pending_cents,
            ledger.write_off_pending_cents
        );
        patient_sum += money.patient_due_cents;
        insurance_sum += money.insurance_pending_cents;
        write_off_sum += money.write_off_pending_cents;
        balance_sum += money.balance_cents;
    }

    assert_eq!(
        (patient_sum, insurance_sum, write_off_sum, balance_sum),
        (96_000, 84_000, 27_000, 207_000)
    );
    let report = run_aging(&books, &ReportRequest::default());
    assert_eq!(
        report.totals,
        Some(totals_cells(patient_sum, insurance_sum, write_off_sum))
    );
}

#[test]
fn days_in_ar_states_the_figure_and_the_method() {
    let mut books = aging_books();
    let old_code = "01JA0000000000000000000351";
    let window_start_code = "01JA0000000000000000000352";
    let recent_code = "01JA0000000000000000000353";
    add_code_with_fee(&books, old_code, "D9001", 10_000_000);
    add_code_with_fee(&books, window_start_code, "D9002", 20_000_000);
    add_code_with_fee(&books, recent_code, "D9003", 32_682_927);

    set_day(&mut books, 2026, 8, 17);
    let (old_proc, _) = charge_procedure(
        &books,
        "outside-90d",
        &books.chart_id,
        old_code,
        NORTH,
        "2026-08-17",
    );
    receipts::post_receipt(
        &books.db,
        &request("pay-old", "hash"),
        &NewReceipt {
            office_id: NORTH,
            payer_person_id: &books.person_id,
            method: Tender::Check.as_str(),
            source: None,
            amount_cents: 10_000_000,
            allocations: &[NewAllocation {
                procedure_id: &old_proc,
                amount_cents: 10_000_000,
            }],
        },
    )
    .unwrap();

    set_day(&mut books, 2026, 8, 18);
    let (start_proc, _) = charge_procedure(
        &books,
        "inside-89d",
        &books.chart_id,
        window_start_code,
        NORTH,
        "2026-08-18",
    );
    set_day(&mut books, 2026, 11, 1);
    let (recent_proc, _) = charge_procedure(
        &books,
        "inside-recent",
        &books.chart_id,
        recent_code,
        NORTH,
        "2026-11-01",
    );
    receipts::post_receipt(
        &books.db,
        &request("pay-down", "hash"),
        &NewReceipt {
            office_id: NORTH,
            payer_person_id: &books.person_id,
            method: Tender::Card.as_str(),
            source: None,
            amount_cents: 28_682_927,
            allocations: &[
                NewAllocation {
                    procedure_id: &start_proc,
                    amount_cents: 20_000_000,
                },
                NewAllocation {
                    procedure_id: &recent_proc,
                    amount_cents: 8_682_927,
                },
            ],
        },
    )
    .unwrap();

    set_today(&mut books);
    let report = run_aging(&books, &ReportRequest::default());

    assert_eq!(report.totals, Some(totals_cells(24_000_000, 0, 0)));
    assert_eq!(
        definition_text(&report, "Days in AR"),
        "41 days. Total receivable 240,000.00 divided by gross production of the last 90 days 526,829.27, times 90."
    );
}

#[test]
fn no_production_says_not_available() {
    let mut books = aging_books();
    let old_code = "01JA0000000000000000000361";
    add_code_with_fee(&books, old_code, "D9010", 45_000);
    set_day(&mut books, 2026, 8, 16);
    charge_procedure(
        &books,
        "only-old",
        &books.chart_id,
        old_code,
        NORTH,
        "2026-08-16",
    );

    set_today(&mut books);
    let report = run_aging(&books, &ReportRequest::default());

    assert_eq!(report.totals, Some(totals_cells(45_000, 0, 0)));
    assert_eq!(
        definition_text(&report, "Days in AR"),
        "Not available: no production in the last 90 days."
    );
}

#[test]
fn receivables_at_an_office_the_reader_lacks_are_left_out() {
    let mut books = aging_books();
    insert_prakari_chicago_office(&books.db);
    let north_code = "01JA0000000000000000000371";
    let south_code = "01JA0000000000000000000372";
    add_code_with_fee(&books, north_code, "D9021", 30_000);
    add_code_with_fee(&books, south_code, "D9022", 70_000);

    set_day(&mut books, 2026, 10, 1);
    charge_procedure(
        &books,
        "north-charge",
        &books.chart_id,
        north_code,
        NORTH,
        "2026-10-01",
    );
    set_day(&mut books, 2026, 9, 1);
    charge_procedure(
        &books,
        "south-charge",
        &books.chart_id,
        south_code,
        SOUTH,
        "2026-09-01",
    );
    set_today(&mut books);

    limited_reader(&books, NORTH_ONLY, Permission::ReportFinancial, Some(NORTH));
    let north_reader = Reader {
        user_id: NORTH_ONLY,
    };

    let north_report = catalog::run_report(
        &books.db,
        &north_reader,
        "ar_aging",
        &ReportRequest::default(),
    )
    .unwrap();
    assert_eq!(
        north_report.rows,
        vec![
            bucket_row("0-30", "0-30 days", 0, 0, 0),
            bucket_row("31-60", "31-60 days", 30_000, 0, 0),
            bucket_row("61-90", "61-90 days", 0, 0, 0),
            bucket_row("90+", "90+ days", 0, 0, 0),
        ]
    );
    assert_eq!(north_report.totals, Some(totals_cells(30_000, 0, 0)));
    assert_eq!(
        definition_text(&north_report, "Days in AR"),
        "90 days. Total receivable 300.00 divided by gross production of the last 90 days 300.00, times 90."
    );
    assert_eq!(gl_ar_cents(&books, &[NORTH]), 30_000);

    let south_filtered = run_aging(
        &books,
        &ReportRequest {
            office_id: Some(SOUTH.to_string()),
            ..ReportRequest::default()
        },
    );
    assert_eq!(
        south_filtered.rows,
        vec![
            bucket_row("0-30", "0-30 days", 0, 0, 0),
            bucket_row("31-60", "31-60 days", 0, 0, 0),
            bucket_row("61-90", "61-90 days", 70_000, 0, 0),
            bucket_row("90+", "90+ days", 0, 0, 0),
        ]
    );
    assert_eq!(south_filtered.totals, Some(totals_cells(70_000, 0, 0)));
    assert_eq!(gl_ar_cents(&books, &[SOUTH]), 70_000);

    let unheld_filter = catalog::run_report(
        &books.db,
        &north_reader,
        "ar_aging",
        &ReportRequest {
            office_id: Some(SOUTH.to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert_eq!(unheld_filter.totals, Some(totals_cells(0, 0, 0)));
    assert_eq!(
        definition_text(&unheld_filter, "Days in AR"),
        "Not available: no production in the last 90 days."
    );
}

#[test]
fn the_report_is_hidden_without_report_financial() {
    let books = aging_books();
    limited_reader(&books, PRODUCTION_ONLY, Permission::ReportProduction, None);
    let reader = Reader {
        user_id: PRODUCTION_ONLY,
    };

    let listed = catalog::index(&books.db, &reader).unwrap();
    assert!(listed.iter().all(|def| def.name != "ar_aging"));

    let before = count(&books.db, "SELECT COUNT(*) FROM audit_event");
    let outcome = catalog::run_report(&books.db, &reader, "ar_aging", &ReportRequest::default());
    assert!(matches!(outcome, Err(ReportError::NotFound)));
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM audit_event"),
        before + 1
    );
    let last: (String, String, Option<String>) = books
        .db
        .conn()
        .query_row(
            "SELECT action, outcome, permission FROM audit_event ORDER BY position DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        last,
        (
            "ar_aging".to_string(),
            "denied".to_string(),
            Some("report.financial".to_string()),
        )
    );
}

fn audited_patients(books: &Books, action: &str) -> Vec<(String, String)> {
    let mut statement = books
        .db
        .conn()
        .prepare(
            "SELECT patient_id, target_id FROM audit_event \
             WHERE action = ?1 AND patient_id IS NOT NULL ORDER BY patient_id",
        )
        .unwrap();
    statement
        .query_map([action], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

#[test]
fn a_statements_read_audits_each_patient_behind_its_rows_once_even_when_the_row_has_no_patient_and_another_report_audits_only_its_own_rows()
 {
    let mut books = aging_books();
    let guarantor_code = "01JA0000000000000000000301";
    let dependent_code = "01JA0000000000000000000302";
    let former_code = "01JA0000000000000000000303";
    add_code_with_fee(&books, guarantor_code, "D2391", 21_000);
    add_code_with_fee(&books, dependent_code, "D2392", 12_000);
    add_code_with_fee(&books, former_code, "D2740", 30_000);
    let (guarantor, guarantor_person, guarantor_chart) =
        add_patient(&books, "guarantor", "Gus", "Hopper");
    let (dependent, _, dependent_chart) = add_patient(&books, "dependent", "Dee", "Hopper");
    set_responsible(
        &books.db,
        "dependent-to-guarantor",
        &dependent,
        &guarantor_person,
        "2020-02-01",
    );
    let olga = new_person(&books.db, "olga", "Olga");
    let (former, former_person, former_chart) = add_patient(&books, "former", "Mo", "Hopper");
    set_responsible(&books.db, "former-to-olga", &former, &olga, "2020-02-01");

    set_day(&mut books, 2026, 9, 1);
    for (key, chart, code) in [
        ("guarantor-charge", &guarantor_chart, guarantor_code),
        ("dependent-charge", &dependent_chart, dependent_code),
        ("former-charge", &former_chart, former_code),
    ] {
        charge_procedure(&books, key, chart, code, NORTH, "2026-09-01");
    }
    set_day(&mut books, 2026, 9, 2);
    set_responsible(
        &books.db,
        "former-to-self",
        &former,
        &former_person,
        "2026-09-02",
    );
    set_today(&mut books);

    let statements = catalog::run_report(
        &books.db,
        &READER,
        "ar_aging",
        &ReportRequest {
            group_by: Some("statements".to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    let mut listed: Vec<(&str, Option<&str>, &Cell)> = statements
        .rows
        .iter()
        .map(|row| (row.key.as_str(), row.patient_id.as_deref(), &row.cells[1]))
        .collect();
    listed.sort_by_key(|(key, _, _)| *key);
    let mut expected_rows = vec![
        (olga.as_str(), None, &Cell::Number(30_000)),
        (
            guarantor.as_str(),
            Some(guarantor.as_str()),
            &Cell::Number(33_000),
        ),
    ];
    expected_rows.sort_by_key(|(key, _, _)| *key);
    assert_eq!(listed, expected_rows);
    let mut expected = vec![
        (guarantor.clone(), guarantor.clone()),
        (dependent.clone(), dependent.clone()),
        (former.clone(), former.clone()),
    ];
    expected.sort();
    assert_eq!(audited_patients(&books, "ar_aging"), expected);

    outreach::set_outreach_stop(
        &books.db,
        &request("guarantor-stop", "guarantor-stop"),
        &guarantor,
        Some(OutreachReason::DoNotContact),
    )
    .unwrap();
    let stopped = catalog::run_report(
        &books.db,
        &READER,
        "recall_outreach",
        &ReportRequest {
            group_by: Some("stopped".to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert_eq!(
        stopped
            .rows
            .iter()
            .map(|row| row.key.as_str())
            .collect::<Vec<_>>(),
        vec![guarantor.as_str()]
    );
    assert_eq!(
        audited_patients(&books, "recall_outreach"),
        vec![(guarantor.clone(), guarantor.clone())]
    );
}

#[test]
fn bucket_and_all_drills_tie_to_summary_audit_shown_patients_and_reject_invalid_tokens() {
    let mut books = aging_books();
    add_carrier_and_plan(
        &books,
        DELTA,
        "Delta",
        DELTA_PLAN,
        "Delta PPO",
        DELTA_SCHEDULE,
    );
    let patient_code = "01JA0000000000000000000301";
    let insurance_code = "01JA0000000000000000000302";
    add_code_with_fee(&books, patient_code, "D2391", 48_000);
    add_code_with_fee(&books, insurance_code, "D2740", 120_000);
    insert_fee(&books.db, DELTA_SCHEDULE, insurance_code, Some(120_000));

    let (insured_patient_id, insured_person, insured_chart) =
        add_patient(&books, "insured-patient", "Nora", "Vance");
    add_coverage(
        &books,
        "01JA0000000000000000000311",
        &insured_chart,
        DELTA_PLAN,
        &insured_person,
        "primary",
    );

    // Recent self-pay patient in 0-30 bucket.
    set_day(&mut books, 2026, 11, 1);
    charge_procedure(
        &books,
        "patient-14d",
        &books.chart_id,
        patient_code,
        NORTH,
        "2026-11-01",
    );

    // 75-day service date in 61-90; 40-day submitted claim in 31-60.
    set_day(&mut books, 2026, 9, 1);
    let (insured_proc, _) = charge_procedure(
        &books,
        "insured-75d",
        &insured_chart,
        insurance_code,
        NORTH,
        "2026-09-01",
    );
    set_day(&mut books, 2026, 10, 6);
    submit_claim(
        &books,
        "claim-40d",
        &insured_chart,
        "01JA0000000000000000000311",
        &insured_proc,
    );

    set_today(&mut books);
    let summary = run_aging(&books, &ReportRequest::default());
    assert_eq!(summary.totals_drill, Some("all".to_string()));
    assert_eq!(audited_patients(&books, "ar_aging"), Vec::new());

    // Drilling just "0-30" audits only the patient shown in 0-30 (no blanket account audit).
    let zero_thirty = run_aging(
        &books,
        &ReportRequest {
            drill: Some("0-30".to_string()),
            ..ReportRequest::default()
        },
    );
    assert_eq!(zero_thirty.rows.len(), 1);
    assert_eq!(
        audited_patients(&books, "ar_aging")
            .into_iter()
            .map(|(pid, _)| pid)
            .collect::<Vec<_>>(),
        vec![books.patient_id.clone()]
    );

    for row in &summary.rows {
        let token = row.drill.clone().unwrap();
        let drill = run_aging(
            &books,
            &ReportRequest {
                drill: Some(token),
                ..ReportRequest::default()
            },
        );
        assert!(drill.drilled);
        assert_eq!(drill.totals_drill, None);
        assert!(drill.columns[0].phi);
        assert_eq!(
            drill
                .columns
                .iter()
                .map(|c| c.key.as_str())
                .collect::<Vec<_>>(),
            vec![
                "patient",
                "aged_from",
                "claim",
                "patient_balance",
                "insurance",
                "write_off",
                "total",
            ]
        );
        assert!(drill.rows.iter().all(|r| r.patient_id.is_some()));
        let mut sum_pat = 0i64;
        let mut sum_ins = 0i64;
        let mut sum_wo = 0i64;
        for r in &drill.rows {
            if let (Cell::Number(p), Cell::Number(i), Cell::Number(w), Cell::Number(t)) =
                (&r.cells[3], &r.cells[4], &r.cells[5], &r.cells[6])
            {
                assert_eq!(*p + *i + *w, *t);
                sum_pat += *p;
                sum_ins += *i;
                sum_wo += *w;
            } else {
                panic!("unexpected cell types in ar_aging drill");
            }
        }
        assert_eq!(
            drill.totals.unwrap(),
            vec![
                Cell::Empty,
                Cell::Empty,
                Cell::Empty,
                Cell::Number(sum_pat),
                Cell::Number(sum_ins),
                Cell::Number(sum_wo),
                Cell::Number(sum_pat + sum_ins + sum_wo),
            ]
        );
        assert_eq!(
            vec![
                Cell::Number(sum_pat),
                Cell::Number(sum_ins),
                Cell::Number(sum_wo),
                Cell::Number(sum_pat + sum_ins + sum_wo),
            ],
            row.cells[1..5]
        );
    }

    let mut expected_audited = vec![insured_patient_id.clone(), books.patient_id.clone()];
    expected_audited.sort();
    expected_audited.dedup();
    let mut actual_audited: Vec<String> = audited_patients(&books, "ar_aging")
        .into_iter()
        .map(|(pid, _)| pid)
        .collect();
    actual_audited.sort();
    actual_audited.dedup();
    assert_eq!(actual_audited, expected_audited);

    // Drilling "all" totals ties to summary totals.
    let all_drill = run_aging(
        &books,
        &ReportRequest {
            drill: Some("all".to_string()),
            ..ReportRequest::default()
        },
    );
    assert!(all_drill.drilled);
    assert_eq!(all_drill.rows.len(), 2);
    assert_eq!(
        &all_drill.totals.unwrap()[3..7],
        &summary.totals.unwrap()[1..5]
    );

    // Invalid drill tokens and drilling on statements view are refused.
    assert!(matches!(
        catalog::run_report(
            &books.db,
            &READER,
            "ar_aging",
            &ReportRequest {
                drill: Some("bad".to_string()),
                ..ReportRequest::default()
            },
        ),
        Err(ReportError::Invalid("drill"))
    ));
    assert!(matches!(
        catalog::run_report(
            &books.db,
            &READER,
            "ar_aging",
            &ReportRequest {
                group_by: Some("statements".to_string()),
                drill: Some("all".to_string()),
                ..ReportRequest::default()
            },
        ),
        Err(ReportError::Invalid("drill"))
    ));
}

#[test]
fn patient_and_insurance_share_definitions_report_overall_and_per_bucket_percentages() {
    let mut books = aging_books();
    // Empty book reports not available for shares.
    let empty = run_aging(&books, &ReportRequest::default());
    assert_eq!(
        definition_text(&empty, "Patient %"),
        "Not available: total receivable is zero or negative."
    );
    assert_eq!(
        definition_text(&empty, "Insurance %"),
        "Not available: total receivable is zero or negative."
    );

    add_carrier_and_plan(
        &books,
        DELTA,
        "Delta",
        DELTA_PLAN,
        "Delta PPO",
        DELTA_SCHEDULE,
    );
    let patient_code = "01JA0000000000000000000381";
    let insurance_code = "01JA0000000000000000000382";
    // Non-divisible split: Patient 48_000 (61-90), Insurance 120_000 (31-60) -> Total 168_000.
    // 48_000 / 168_000 = 28.5714...% -> 2857 bp -> 28.6%; 120_000 / 168_000 = 71.4285...% -> 7143 bp -> 71.4%.
    add_code_with_fee(&books, patient_code, "D2391", 48_000);
    add_code_with_fee(&books, insurance_code, "D2740", 120_000);
    insert_fee(&books.db, DELTA_SCHEDULE, insurance_code, Some(120_000));

    let (_, insured_person, insured_chart) = add_patient(&books, "share-insured", "Nora", "Vance");
    add_coverage(
        &books,
        "01JA0000000000000000000383",
        &insured_chart,
        DELTA_PLAN,
        &insured_person,
        "primary",
    );

    set_day(&mut books, 2026, 9, 1);
    charge_procedure(
        &books,
        "share-pat",
        &books.chart_id,
        patient_code,
        NORTH,
        "2026-09-01",
    );
    let (insured_proc, _) = charge_procedure(
        &books,
        "share-ins",
        &insured_chart,
        insurance_code,
        NORTH,
        "2026-09-01",
    );
    set_day(&mut books, 2026, 10, 6);
    submit_claim(
        &books,
        "share-claim",
        &insured_chart,
        "01JA0000000000000000000383",
        &insured_proc,
    );

    set_today(&mut books);
    let report = run_aging(&books, &ReportRequest::default());
    assert_eq!(
        definition_text(&report, "Patient %"),
        "28.6% overall (0-30: —, 31-60: 0.0%, 61-90: 100.0%, 90+: —). Patient share of total receivable."
    );
    assert_eq!(
        definition_text(&report, "Insurance %"),
        "71.4% overall (0-30: —, 31-60: 100.0%, 61-90: 0.0%, 90+: —). Insurance share of total receivable."
    );
}

#[test]
fn gross_debit_ar_vs_credits_and_unapplied_funds_is_live_and_office_scoped() {
    let mut books = aging_books();
    insert_prakari_chicago_office(&books.db);
    execute(
        &books.db,
        "INSERT OR IGNORE INTO account (id, practice_id, role, name) \
         VALUES ('01JA000000000000000000AR01', ?1, 'bank', 'Operating Bank')",
        [PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT OR IGNORE INTO account (id, practice_id, role, name) \
         VALUES ('01JA000000000000000000AR02', ?1, 'unapplied_payer_funds', 'Unapplied Payer Funds')",
        [PRAKARI_PRACTICE],
    );
    add_carrier_and_plan(
        &books,
        DELTA,
        "Delta",
        DELTA_PLAN,
        "Delta PPO",
        DELTA_SCHEDULE,
    );
    let code_a = "01JA0000000000000000000391";
    let code_b = "01JA0000000000000000000392";
    add_code_with_fee(&books, code_a, "D2391", 50_000);
    add_code_with_fee(&books, code_b, "D2740", 80_000);

    // North: $500 open AR + $200 overpaid reversed charge (AR credit offset) + $150 patient credit + $300 unapplied payer funds.
    set_day(&mut books, 2026, 11, 1);
    charge_procedure(
        &books,
        "n-open",
        &books.chart_id,
        code_a,
        NORTH,
        "2026-11-01",
    );
    let (_, over_person, over_chart) = add_patient(&books, "n-over", "Marcus", "Lin");
    let (over_proc, over_entry) = charge_procedure(
        &books,
        "n-over-proc",
        &over_chart,
        code_a,
        NORTH,
        "2026-11-01",
    );
    receipts::post_receipt(
        &books.db,
        &request("n-over-pay", "hash"),
        &NewReceipt {
            office_id: NORTH,
            payer_person_id: &over_person,
            method: Tender::Card.as_str(),
            source: None,
            amount_cents: 35_000,
            allocations: &[NewAllocation {
                procedure_id: &over_proc,
                amount_cents: 20_000,
            }],
        },
    )
    .unwrap();
    journal::reverse_entry(
        &books.db,
        &request("n-over-rev", "hash"),
        &over_entry,
        date("2026-11-01"),
    )
    .unwrap();
    claims::post_insurance_receipt(
        &books.db,
        &request("n-unapp-ins", "hash"),
        &claims::NewInsuranceReceipt {
            office_id: NORTH,
            carrier_id: DELTA,
            method: InsurerPaymentMethod::Check,
            amount_cents: 30_000,
            allocations: &[],
        },
    )
    .unwrap();

    // South: $800 open AR + $100 patient credit + $250 unapplied payer funds.
    charge_procedure(
        &books,
        "s-open",
        &books.chart_id,
        code_b,
        SOUTH,
        "2026-11-01",
    );
    receipts::post_receipt(
        &books.db,
        &request("s-credit", "hash"),
        &NewReceipt {
            office_id: SOUTH,
            payer_person_id: &books.person_id,
            method: Tender::Cash.as_str(),
            source: None,
            amount_cents: 10_000,
            allocations: &[],
        },
    )
    .unwrap();
    claims::post_insurance_receipt(
        &books.db,
        &request("s-unapp-ins", "hash"),
        &claims::NewInsuranceReceipt {
            office_id: SOUTH,
            carrier_id: DELTA,
            method: InsurerPaymentMethod::Eft,
            amount_cents: 25_000,
            allocations: &[],
        },
    )
    .unwrap();

    set_today(&mut books);
    // Practice-wide view: Gross debit 1,300.00; AR credit offsets 200.00; Net AR 1,100.00; Patient credits 250.00; Unapplied payer 550.00.
    let all = run_aging(&books, &ReportRequest::default());
    assert_eq!(
        definition_text(&all, "Gross debit AR vs. credits"),
        "Gross debit AR 1,300.00; AR credit offsets 200.00; net AR 1,100.00 (equals Total). Separate liability balances: Patient credits 250.00; Unapplied payer funds 550.00."
    );

    // North-only reader sees only North balances.
    limited_reader(&books, NORTH_ONLY, Permission::ReportFinancial, Some(NORTH));
    let north_reader = Reader {
        user_id: NORTH_ONLY,
    };
    let north_only = catalog::run_report(
        &books.db,
        &north_reader,
        "ar_aging",
        &ReportRequest::default(),
    )
    .unwrap();
    assert_eq!(
        definition_text(&north_only, "Gross debit AR vs. credits"),
        "Gross debit AR 500.00; AR credit offsets 200.00; net AR 300.00 (equals Total). Separate liability balances: Patient credits 150.00; Unapplied payer funds 300.00."
    );

    // Explicit South office filter sees only South balances.
    let south_only = run_aging(
        &books,
        &ReportRequest {
            office_id: Some(SOUTH.to_string()),
            ..ReportRequest::default()
        },
    );
    assert_eq!(
        definition_text(&south_only, "Gross debit AR vs. credits"),
        "Gross debit AR 800.00; AR credit offsets 0.00; net AR 800.00 (equals Total). Separate liability balances: Patient credits 100.00; Unapplied payer funds 250.00."
    );
}

#[test]
fn days_in_ar_net_production_and_collections_bases_round_half_up_and_handle_empty_windows() {
    let mut books = aging_books();
    add_carrier_and_plan(
        &books,
        DELTA,
        "Delta",
        DELTA_PLAN,
        "Delta PPO",
        DELTA_SCHEDULE,
    );
    let code = "01JA0000000000000000000395";
    add_code_with_fee(&books, code, "D2740", 100_000);
    insert_fee(&books.db, DELTA_SCHEDULE, code, Some(80_000));

    let (_, ins_person, ins_chart) = add_patient(&books, "dar-ins", "Elena", "Reyes");
    add_coverage(
        &books,
        "01JA0000000000000000000396",
        &ins_chart,
        DELTA_PLAN,
        &ins_person,
        "primary",
    );

    // Charge 1: $1,000 inside 90d window with $200 contractual write-off and $450 insurance payment -> $350 open.
    set_day(&mut books, 2026, 10, 1);
    let (proc1, _) = charge_procedure(&books, "dar-p1", &ins_chart, code, NORTH, "2026-10-01");
    let claim1 = submit_claim(
        &books,
        "dar-c1",
        &ins_chart,
        "01JA0000000000000000000396",
        &proc1,
    );
    set_day(&mut books, 2026, 10, 15);
    claims::post_eob(
        &books.db,
        &request("dar-eob1", "hash"),
        &NewEob {
            claim_id: &claim1,
            office_id: NORTH,
            payment: EobPayment::NewReceipt(InsurerPaymentMethod::Check),
            lines: &[EobLine {
                procedure_id: &proc1,
                allowed_cents: 80_000,
                write_off_cents: 20_000,
                insurer_cents: 45_000,
                patient_cents: 35_000,
                open_cents: 0,
                reason_codes: &[],
            }],
        },
    )
    .unwrap();

    // Charge 2: $1,000 inside 90d window, unpaid -> $1,000 open.
    // Total AR = 135_000; Gross Prod 90d = 200_000; Net Prod 90d = 180_000; Net Coll 90d = 45_000.
    // Gross Days = round(135_000 * 90 / 200_000) = round(60.75) = 61 days.
    // Net Prod Days = round(135_000 * 90 / 180_000) = round(67.5) = 68 days (exact half-up!).
    // Collections Days = round(135_000 * 90 / 45_000) = 270 days.
    set_day(&mut books, 2026, 11, 1);
    charge_procedure(&books, "dar-p2", &books.chart_id, code, NORTH, "2026-11-01");

    set_today(&mut books);
    let report = run_aging(&books, &ReportRequest::default());
    assert_eq!(
        definition_text(&report, "Days in AR"),
        "61 days. Total receivable 1,350.00 divided by gross production of the last 90 days 2,000.00, times 90."
    );
    assert_eq!(
        definition_text(&report, "Days in AR (net production)"),
        "68 days. Total receivable 1,350.00 divided by net production of the last 90 days 1,800.00, times 90."
    );
    assert_eq!(
        definition_text(&report, "Days in AR (collections)"),
        "270 days. Total receivable 1,350.00 divided by net collections of the last 90 days 450.00, times 90."
    );

    // Empty 90d window says not available for all three bases.
    let mut empty_books = aging_books();
    let old_code = "01JA0000000000000000000399";
    add_code_with_fee(&empty_books, old_code, "D9099", 45_000);
    set_day(&mut empty_books, 2026, 8, 16);
    charge_procedure(
        &empty_books,
        "dar-old",
        &empty_books.chart_id,
        old_code,
        NORTH,
        "2026-08-16",
    );
    set_today(&mut empty_books);
    let empty_report = run_aging(&empty_books, &ReportRequest::default());
    assert_eq!(
        definition_text(&empty_report, "Days in AR"),
        "Not available: no production in the last 90 days."
    );
    assert_eq!(
        definition_text(&empty_report, "Days in AR (net production)"),
        "Not available: no net production in the last 90 days."
    );
    assert_eq!(
        definition_text(&empty_report, "Days in AR (collections)"),
        "Not available: no net collections in the last 90 days."
    );
}
