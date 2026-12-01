use crate::common::*;
use chrono::{FixedOffset, TimeZone};
use prakari::charges;
use prakari::claims::{self, EobLine, NewClaim};
use prakari::clinical::{self, CompletedProcedure};
use prakari::commands::Reader;
use prakari::db::Clock;
use prakari::journal::{self, NewEntry, NewLine};
use prakari::permissions::Permission;
use prakari::reports::catalog::{self, REPORTS};
use prakari::reports::model::{
    AppliedFilter, Cell, Column, ColumnKind, Definition, Report, ReportError, ReportRequest,
};

const NORTH: &str = PRAKARI_OFFICE;
const SOUTH: &str = PRAKARI_CHICAGO_OFFICE;
const GRACE: &str = PRAKARI_PROVIDER;
const RAO: &str = PRAKARI_OTHER_PROVIDER;
const DELTA: &str = "01JA0000000000000000000210";
const DELTA_PLAN: &str = "01JA0000000000000000000211";
const DELTA_COVERAGE: &str = "01JA0000000000000000000212";
const AETNA: &str = "01JA0000000000000000000213";
const AETNA_PLAN: &str = "01JA0000000000000000000215";
const AETNA_COVERAGE: &str = "01JA0000000000000000000216";
const PROPHY_COVERAGE: &str = "01JA0000000000000000000214";
const GUARDIAN: &str = "01JA0000000000000000000217";
const GUARDIAN_PLAN: &str = "01JA0000000000000000000218";
const GUARDIAN_COVERAGE: &str = "01JA0000000000000000000219";
const CIGNA: &str = "01JA0000000000000000000220";
const CIGNA_PLAN: &str = "01JA0000000000000000000221";
const CIGNA_COVERAGE: &str = "01JA0000000000000000000222";
const PROPHY: &str = "01JA0000000000000000000171";
const EXAM: &str = "01JA0000000000000000000172";
const SOUTH_CODE: &str = "01JA0000000000000000000173";
const NORTH_ONLY: &str = "01JA0000000000000000000291";
const FINANCIAL_ONLY: &str = "01JA0000000000000000000292";
const PRODUCTION_ONLY: &str = "01JA0000000000000000000293";
const REVERSED_COMMAND: &str = "01JA0000000000000000000181";
const CROWN_FEE: i64 = 145_000;
const CROWN_WRITE_OFF: i64 = 27_000;
const PROPHY_FEE: i64 = 12_000;
const PROPHY_WRITE_OFF: i64 = 3_000;
const AETNA_WRITE_OFF: i64 = 40_000;
const REVERSED_WRITE_OFF: i64 = 18_000;
const LAST_MONTH_FEE: i64 = 88_000;
const LAST_MONTH_WRITE_OFF: i64 = 22_000;
const SOUTH_FEE: i64 = 50_000;
const SOUTH_WRITE_OFF: i64 = 15_000;
const HALF_FEE: i64 = 20_000;
const HALF_WRITE_OFF: i64 = 1;
const OCTOBER: &str = "2026-10-01";
const OCTOBER_END: &str = "2026-10-31";
const OCTOBER_DAY: &str = "2026-10-15";
const SEPTEMBER: &str = "2026-09-01";
const SEPTEMBER_END: &str = "2026-09-30";
const SEPTEMBER_DAY: &str = "2026-09-15";
const PERIOD_WRITE_OFF: i64 = 70_000;
const PERIOD_PROCEDURES: i64 = 3;
const PERIOD_UCR: i64 = 302_000;
const PERIOD_CONTRACTED: i64 = 232_000;
const PERIOD_SHARE: i64 = 2_318;
const DISCOUNT_PLAN: &str = "01JA0000000000000000000160";
const DISCOUNT_SUBSCRIPTION: &str = "01JA0000000000000000000161";
const DISCOUNT_PLAN_FEE: i64 = 100_000;

fn noon(year: i32, month: u32, day: u32) -> chrono::DateTime<FixedOffset> {
    FixedOffset::west_opt(6 * 3600)
        .unwrap()
        .with_ymd_and_hms(year, month, day, 12, 0, 0)
        .unwrap()
}

fn on_october(books: &mut Books) {
    books.db.set_clock(Clock::Fixed(noon(2026, 10, 15)));
}

fn reporting_books() -> Books {
    let books = books();
    insert_prakari_provider(&books.db, RAO);
    execute(
        &books.db,
        "UPDATE provider SET name = 'Grace' WHERE id = ?1",
        [GRACE],
    );
    execute(
        &books.db,
        "UPDATE provider SET name = 'Rao' WHERE id = ?1",
        [RAO],
    );
    execute(
        &books.db,
        "UPDATE procedurecode SET code = 'D2740' WHERE id = ?1",
        [CODE],
    );
    set_practice_fee(&books.db, CROWN_FEE);
    insert_code(&books.db, PROPHY, "D1110");
    insert_fee(&books.db, PRACTICE_SCHEDULE, PROPHY, Some(PROPHY_FEE));
    books
}

fn carrier(books: &Books, id: &str, name: &str) {
    execute(
        &books.db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, ?3)",
        [id, PRAKARI_PRACTICE, name],
    );
}

fn plan(books: &Books, id: &str, carrier_id: &str, name: &str) {
    execute(
        &books.db,
        "INSERT INTO insurance_plan (id, practice_id, carrier_id, name) VALUES (?1, ?2, ?3, ?4)",
        [id, PRAKARI_PRACTICE, carrier_id, name],
    );
}

fn coverage(books: &Books, id: &str, chart_id: &str, plan_id: &str, person_id: &str) {
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'primary', '2020-01-01')",
        [id, chart_id, plan_id, person_id],
    );
}

fn second_patient(books: &Books, key: &str, first: &str, last: &str) -> (String, String, String) {
    let (patient_id, person_id) = new_patient(&books.db, key, first, last);
    let chart_id = office_chart(&books.db, &patient_id);
    (patient_id, person_id, chart_id)
}

struct Posted {
    procedure_id: String,
}

fn complete(
    books: &Books,
    key: &str,
    chart_id: &str,
    code_id: &str,
    provider_id: &str,
    office_id: &str,
    on: &str,
) -> Posted {
    let procedure_id = clinical::complete_procedure(
        &books.db,
        &request(&format!("{key}-complete"), "hash"),
        &CompletedProcedure {
            chart_id,
            procedure_code_id: code_id,
            service_date: date(on),
            provider_id,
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
    charges::post_charge(&books.db, &request(key, "hash"), &procedure_id).unwrap();
    Posted { procedure_id }
}

fn open_claim(
    books: &Books,
    key: &str,
    chart_id: &str,
    coverage_id: &str,
    procedure_id: &str,
) -> String {
    let claim_id = claims::create_claim(
        &books.db,
        &request(&format!("{key}-claim"), "hash"),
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

fn adjudicate(
    books: &Books,
    key: &str,
    claim_id: &str,
    procedure_id: &str,
    fee: i64,
    write_off: i64,
) {
    let rest = fee - write_off;
    let insurer = rest / 2;
    let patient = rest - insurer;
    claims::adjudicate_claim(
        &books.db,
        &request(&format!("{key}-adjudicate"), "hash"),
        claim_id,
        &[EobLine {
            procedure_id,
            allowed_cents: rest,
            write_off_cents: write_off,
            insurer_cents: insurer,
            patient_cents: patient,
            open_cents: 0,
            reason_codes: &[],
        }],
    )
    .unwrap();
}

struct Case<'a> {
    key: &'a str,
    chart_id: &'a str,
    coverage_id: &'a str,
    code_id: &'a str,
    provider_id: &'a str,
    office_id: &'a str,
    on: &'a str,
    fee: i64,
    write_off: i64,
}

fn settle(books: &Books, work: Case<'_>) -> Posted {
    let posted = complete(
        books,
        work.key,
        work.chart_id,
        work.code_id,
        work.provider_id,
        work.office_id,
        work.on,
    );
    let claim_id = open_claim(
        books,
        work.key,
        work.chart_id,
        work.coverage_id,
        &posted.procedure_id,
    );
    adjudicate(
        books,
        work.key,
        &claim_id,
        &posted.procedure_id,
        work.fee,
        work.write_off,
    );
    posted
}

struct Reversal<'a> {
    key: &'a str,
    chart_id: &'a str,
    person_id: &'a str,
    procedure_id: &'a str,
    claim_id: &'a str,
    cents: i64,
    on: &'a str,
}

fn post_and_reverse(books: &Books, reversal: Reversal<'_>) {
    execute(
        &books.db,
        "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, 'fixture', ?1, 'hash', '', '2026-10-15T18:00:00.000Z')",
        [REVERSED_COMMAND, PRAKARI_ACTOR],
    );
    let lines = [
        NewLine {
            chart_id: Some(reversal.chart_id),
            procedure_id: Some(reversal.procedure_id),
            claim_id: Some(reversal.claim_id),
            responsible_person_id: Some(reversal.person_id),
            ..NewLine::debit(WRITE_OFF, NORTH, reversal.cents)
        },
        NewLine {
            chart_id: Some(reversal.chart_id),
            procedure_id: Some(reversal.procedure_id),
            claim_id: Some(reversal.claim_id),
            responsible_person_id: Some(reversal.person_id),
            ..NewLine::credit(RECEIVABLE, NORTH, reversal.cents)
        },
    ];
    let entry_id = journal::post_entry(
        &books.db,
        &NewEntry {
            practice_id: PRAKARI_PRACTICE,
            occurred_on: date(reversal.on),
            command_id: REVERSED_COMMAND,
            lines: &lines,
        },
    )
    .unwrap();
    journal::reverse_entry_today(
        &books.db,
        &request(&format!("{}-reverse", reversal.key), "hash"),
        &entry_id,
    )
    .unwrap();
}

fn october_cases() -> Books {
    let mut books = reporting_books();
    on_october(&mut books);
    carrier(&books, DELTA, "Delta");
    plan(&books, DELTA_PLAN, DELTA, "PPO");
    coverage(
        &books,
        DELTA_COVERAGE,
        &books.chart_id,
        DELTA_PLAN,
        &books.person_id,
    );
    let (_patient, person, prophy_chart) = second_patient(&books, "prophy", "Grace", "Hopper");
    coverage(&books, PROPHY_COVERAGE, &prophy_chart, DELTA_PLAN, &person);
    carrier(&books, AETNA, "Aetna");
    plan(&books, AETNA_PLAN, AETNA, "PPO");
    let (_patient, person, aetna_chart) = second_patient(&books, "aetna", "Mary", "Jackson");
    coverage(&books, AETNA_COVERAGE, &aetna_chart, AETNA_PLAN, &person);
    file_billing_identifiers(&books.db);
    let ada = books.chart_id.clone();
    settle(
        &books,
        Case {
            key: "p1",
            chart_id: &ada,
            coverage_id: DELTA_COVERAGE,
            code_id: CODE,
            provider_id: GRACE,
            office_id: NORTH,
            on: OCTOBER_DAY,
            fee: CROWN_FEE,
            write_off: CROWN_WRITE_OFF,
        },
    );
    settle(
        &books,
        Case {
            key: "p2",
            chart_id: &prophy_chart,
            coverage_id: PROPHY_COVERAGE,
            code_id: PROPHY,
            provider_id: RAO,
            office_id: NORTH,
            on: OCTOBER_DAY,
            fee: PROPHY_FEE,
            write_off: PROPHY_WRITE_OFF,
        },
    );
    settle(
        &books,
        Case {
            key: "p3",
            chart_id: &aetna_chart,
            coverage_id: AETNA_COVERAGE,
            code_id: CODE,
            provider_id: RAO,
            office_id: NORTH,
            on: OCTOBER_DAY,
            fee: CROWN_FEE,
            write_off: AETNA_WRITE_OFF,
        },
    );
    books
}

fn request_for(from: &str, to: &str, group_by: Option<&str>) -> ReportRequest {
    ReportRequest {
        from: Some(date(from)),
        to: Some(date(to)),
        group_by: group_by.map(str::to_string),
        ..ReportRequest::default()
    }
}

fn october(group_by: Option<&str>) -> ReportRequest {
    request_for(OCTOBER, OCTOBER_END, group_by)
}

fn run(books: &Books, group_by: Option<&str>) -> Report {
    catalog::run_report(&books.db, &READER, "write_offs", &october(group_by)).unwrap()
}

fn number(cell: &Cell) -> i64 {
    match cell {
        Cell::Number(cents) => *cents,
        other => panic!("expected a figure, got {other:?}"),
    }
}

fn text(cell: &Cell) -> &str {
    match cell {
        Cell::Text(text) => text,
        other => panic!("expected text, got {other:?}"),
    }
}

fn write_off_total(report: &Report) -> i64 {
    number(&report.totals.as_ref().unwrap()[4])
}

fn assert_row(report: &Report, index: usize, key: &str, label: &str, figures: [i64; 5]) {
    let row = &report.rows[index];
    assert_eq!(row.key, key);
    assert_eq!(row.drill, None);
    assert_eq!(row.patient_id, None);
    assert_eq!(text(&row.cells[0]), label);
    assert_eq!(
        [
            number(&row.cells[1]),
            number(&row.cells[2]),
            number(&row.cells[3]),
            number(&row.cells[4]),
            number(&row.cells[5]),
        ],
        figures
    );
}

fn assert_totals(
    report: &Report,
    procedures: i64,
    ucr: i64,
    contracted: i64,
    write_off: i64,
    share: i64,
) {
    let totals = report.totals.as_ref().unwrap();
    assert_eq!(totals[0], Cell::Empty);
    assert_eq!(
        [
            number(&totals[1]),
            number(&totals[2]),
            number(&totals[3]),
            number(&totals[4]),
            number(&totals[5]),
        ],
        [procedures, ucr, contracted, write_off, share]
    );
}

fn assert_period_totals(report: &Report) {
    assert_totals(
        report,
        PERIOD_PROCEDURES,
        PERIOD_UCR,
        PERIOD_CONTRACTED,
        PERIOD_WRITE_OFF,
        PERIOD_SHARE,
    );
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

fn payer_columns() -> Vec<Column> {
    vec![
        column("payer", "Payer", ColumnKind::Text, None),
        column("procedures", "Procedures", ColumnKind::Count, None),
        column(
            "ucr",
            "UCR fee",
            ColumnKind::Money,
            Some("the practice fee charged for those procedures"),
        ),
        column(
            "contracted",
            "Contracted",
            ColumnKind::Money,
            Some("UCR fee less the write-offs in the period"),
        ),
        column(
            "write_off",
            "Write-off",
            ColumnKind::Money,
            Some("contractual write-offs posted in the period"),
        ),
        column(
            "share",
            "Write-off share",
            ColumnKind::Percent,
            Some("write-off over UCR fee"),
        ),
    ]
}

fn definitions() -> Vec<Definition> {
    [
        (
            "Write-off",
            "By entry date: a write-off posted in November for an October crown is a November write-off; reversals net in.",
        ),
        ("UCR fee", "The practice fee charged for those procedures."),
        ("Contracted", "UCR fee less the write-offs in the period."),
        (
            "Write-off share",
            "The largest shares are the contracts to renegotiate first.",
        ),
        (
            "Total",
            "Equals the net movement of the contractual write-off account in the period at the offices you may see.",
        ),
    ]
    .into_iter()
    .map(|(term, text)| Definition {
        term: term.to_string(),
        text: text.to_string(),
    })
    .collect()
}

fn contractual_movement(books: &Books, from: &str, to: &str) -> i64 {
    books
        .db
        .conn()
        .query_row(
            "SELECT COALESCE(SUM(line.debit_cents - line.credit_cents), 0) \
             FROM journal_line line \
             JOIN journal_entry entry ON entry.id = line.entry_id \
             JOIN account ON account.id = line.account_id \
             WHERE account.role = 'contractual_write_off' \
               AND entry.occurred_on >= ?1 AND entry.occurred_on <= ?2",
            [from, to],
            |row| row.get(0),
        )
        .unwrap()
}

fn limited_reader(books: &Books, user_id: &str, permission: Permission, office: Option<&str>) {
    insert_user(&books.db, user_id, "Limited");
    create_role(&books.db, user_id, "Limited", &[permission]);
    assign_role(&books.db, user_id, user_id, office);
}

fn names_of(report: &Report) -> Vec<&str> {
    report.rows.iter().map(|row| text(&row.cells[0])).collect()
}

#[test]
fn by_payer_delta_is_30000_and_aetna_40000_with_ucr_contracted_and_share() {
    let books = october_cases();
    let report = run(&books, None);
    assert_eq!(report.name, "write_offs");
    assert_eq!(report.title, "PPO write-offs");
    assert_eq!(report.generated_at, books.db.now_utc());
    assert_eq!(report.office_id, None);
    assert!(report.filters.is_empty());
    assert!(!report.drilled);
    assert_eq!(report.totals_drill, None);
    let period = report.period.as_ref().unwrap();
    assert_eq!(
        (period.from, period.to, period.label.as_str()),
        (date(OCTOBER), date(OCTOBER_END), "Oct 1 to Oct 31, 2026")
    );
    assert_eq!(report.columns, payer_columns());
    assert_eq!(report.definitions, definitions());
    assert_eq!(report.rows.len(), 2);
    assert_row(
        &report,
        0,
        AETNA,
        "Aetna",
        [
            1,
            CROWN_FEE,
            CROWN_FEE - AETNA_WRITE_OFF,
            AETNA_WRITE_OFF,
            2_759,
        ],
    );
    assert_row(
        &report,
        1,
        DELTA,
        "Delta",
        [
            2,
            CROWN_FEE + PROPHY_FEE,
            CROWN_FEE + PROPHY_FEE - CROWN_WRITE_OFF - PROPHY_WRITE_OFF,
            CROWN_WRITE_OFF + PROPHY_WRITE_OFF,
            1_911,
        ],
    );
    assert_period_totals(&report);
    assert!(report.rows.iter().all(|row| row.patient_id.is_none()));
}

#[test]
fn by_code_and_by_provider_split_the_same_70000_differently() {
    let books = october_cases();
    let by_code = run(&books, Some("code"));
    assert_eq!(by_code.columns[0].key, "code");
    assert_eq!(by_code.columns[0].label, "Code");
    assert_eq!(by_code.rows.len(), 2);
    assert_row(
        &by_code,
        0,
        "D2740",
        "D2740",
        [
            2,
            CROWN_FEE * 2,
            CROWN_FEE * 2 - CROWN_WRITE_OFF - AETNA_WRITE_OFF,
            CROWN_WRITE_OFF + AETNA_WRITE_OFF,
            2_310,
        ],
    );
    assert_row(
        &by_code,
        1,
        "D1110",
        "D1110",
        [
            1,
            PROPHY_FEE,
            PROPHY_FEE - PROPHY_WRITE_OFF,
            PROPHY_WRITE_OFF,
            2_500,
        ],
    );
    assert_period_totals(&by_code);
    assert_eq!(
        by_code.filters,
        vec![AppliedFilter {
            name: "group_by".to_string(),
            value: "code".to_string(),
            label: "By code".to_string(),
        }]
    );
    let by_provider = run(&books, Some("provider"));
    assert_eq!(by_provider.columns[0].key, "provider");
    assert_eq!(by_provider.columns[0].label, "Provider");
    assert_eq!(by_provider.rows.len(), 2);
    assert_row(
        &by_provider,
        0,
        RAO,
        "Rao",
        [
            2,
            CROWN_FEE + PROPHY_FEE,
            CROWN_FEE + PROPHY_FEE - AETNA_WRITE_OFF - PROPHY_WRITE_OFF,
            AETNA_WRITE_OFF + PROPHY_WRITE_OFF,
            2_739,
        ],
    );
    assert_row(
        &by_provider,
        1,
        GRACE,
        "Grace",
        [
            1,
            CROWN_FEE,
            CROWN_FEE - CROWN_WRITE_OFF,
            CROWN_WRITE_OFF,
            1_862,
        ],
    );
    assert_period_totals(&by_provider);
    assert_ne!(by_code.rows[0].key, by_provider.rows[0].key);
}

#[test]
fn the_total_equals_the_contractual_write_off_account_movement_in_the_period_under_every_grouping()
{
    let books = october_cases();
    let movement = contractual_movement(&books, OCTOBER, OCTOBER_END);
    assert_eq!(movement, PERIOD_WRITE_OFF);
    for group_by in [None, Some("insurer"), Some("code"), Some("provider")] {
        let report = run(&books, group_by);
        assert_eq!(write_off_total(&report), movement, "{group_by:?}");
        let summed: i64 = report.rows.iter().map(|row| number(&row.cells[4])).sum();
        assert_eq!(summed, movement, "{group_by:?}");
    }
}

#[test]
fn a_reversed_write_off_adds_nothing_and_its_procedure_is_not_counted() {
    let books = october_cases();
    let posted = complete(
        &books,
        "reversed",
        &books.chart_id,
        CODE,
        GRACE,
        NORTH,
        OCTOBER_DAY,
    );
    let claim_id = open_claim(
        &books,
        "reversed",
        &books.chart_id,
        DELTA_COVERAGE,
        &posted.procedure_id,
    );
    post_and_reverse(
        &books,
        Reversal {
            key: "reversed",
            chart_id: &books.chart_id,
            person_id: &books.person_id,
            procedure_id: &posted.procedure_id,
            claim_id: &claim_id,
            cents: REVERSED_WRITE_OFF,
            on: OCTOBER_DAY,
        },
    );
    let report = run(&books, None);
    assert_row(
        &report,
        1,
        DELTA,
        "Delta",
        [
            2,
            CROWN_FEE + PROPHY_FEE,
            CROWN_FEE + PROPHY_FEE - CROWN_WRITE_OFF - PROPHY_WRITE_OFF,
            CROWN_WRITE_OFF + PROPHY_WRITE_OFF,
            1_911,
        ],
    );
    assert_period_totals(&report);
    assert_eq!(names_of(&report), vec!["Aetna", "Delta"]);
    let by_code = run(&books, Some("code"));
    assert_eq!(number(&by_code.rows[0].cells[1]), 2);
    assert_eq!(number(&by_code.rows[0].cells[2]), CROWN_FEE * 2);
    assert_period_totals(&by_code);
}

#[test]
fn a_discount_plan_discount_is_not_a_ppo_write_off() {
    let books = october_cases();
    execute(
        &books.db,
        "INSERT INTO discount_plan (id, practice_id, name, fee_schedule_id) VALUES (?1, ?2, 'DPT', ?3)",
        [DISCOUNT_PLAN, PRAKARI_PRACTICE, PLAN_SCHEDULE],
    );
    execute(
        &books.db,
        "INSERT INTO discount_plan_subscription (id, chart_id, discount_plan_id, effective_from) \
         VALUES (?1, ?2, ?3, '2026-01-01')",
        [DISCOUNT_SUBSCRIPTION, &books.chart_id, DISCOUNT_PLAN],
    );
    insert_fee(&books.db, PLAN_SCHEDULE, CODE, Some(DISCOUNT_PLAN_FEE));
    complete(
        &books,
        "discounted",
        &books.chart_id,
        CODE,
        GRACE,
        NORTH,
        OCTOBER_DAY,
    );
    let report = run(&books, None);
    assert_eq!(names_of(&report), vec!["Aetna", "Delta"]);
    assert_period_totals(&report);
    assert_eq!(
        write_off_total(&run(&books, Some("code"))),
        PERIOD_WRITE_OFF
    );
    assert_eq!(
        number(&run(&books, Some("code")).rows[0].cells[2]),
        CROWN_FEE * 2
    );
    assert_eq!(
        contractual_movement(&books, OCTOBER, OCTOBER_END),
        PERIOD_WRITE_OFF
    );
}

#[test]
fn a_write_off_dated_last_month_is_outside_the_period() {
    let mut books = october_cases();
    books.db.set_clock(Clock::Fixed(noon(2026, 9, 15)));
    insert_code(&books.db, EXAM, "D0150");
    insert_fee(&books.db, PRACTICE_SCHEDULE, EXAM, Some(LAST_MONTH_FEE));
    carrier(&books, GUARDIAN, "Guardian");
    plan(&books, GUARDIAN_PLAN, GUARDIAN, "PPO");
    let (_patient, person, chart) = second_patient(&books, "guardian", "Katherine", "Johnson");
    coverage(&books, GUARDIAN_COVERAGE, &chart, GUARDIAN_PLAN, &person);
    file_billing_identifiers(&books.db);
    settle(
        &books,
        Case {
            key: "guardian",
            chart_id: &chart,
            coverage_id: GUARDIAN_COVERAGE,
            code_id: EXAM,
            provider_id: GRACE,
            office_id: NORTH,
            on: SEPTEMBER_DAY,
            fee: LAST_MONTH_FEE,
            write_off: LAST_MONTH_WRITE_OFF,
        },
    );
    let october_report = run(&books, None);
    assert_eq!(names_of(&october_report), vec!["Aetna", "Delta"]);
    assert_period_totals(&october_report);
    assert_eq!(
        contractual_movement(&books, OCTOBER, OCTOBER_END),
        PERIOD_WRITE_OFF
    );
    let september = catalog::run_report(
        &books.db,
        &READER,
        "write_offs",
        &request_for(SEPTEMBER, SEPTEMBER_END, None),
    )
    .unwrap();
    assert_eq!(names_of(&september), vec!["Guardian"]);
    assert_row(
        &september,
        0,
        GUARDIAN,
        "Guardian",
        [
            1,
            LAST_MONTH_FEE,
            LAST_MONTH_FEE - LAST_MONTH_WRITE_OFF,
            LAST_MONTH_WRITE_OFF,
            2_500,
        ],
    );
    assert_eq!(
        write_off_total(&september),
        contractual_movement(&books, SEPTEMBER, SEPTEMBER_END)
    );
    assert_eq!(write_off_total(&september), LAST_MONTH_WRITE_OFF);
}

#[test]
fn rows_and_total_leave_out_an_office_the_reader_lacks() {
    let books = october_cases();
    insert_prakari_chicago_office(&books.db);
    insert_code(&books.db, SOUTH_CODE, "D0120");
    insert_fee(&books.db, PRACTICE_SCHEDULE, SOUTH_CODE, Some(SOUTH_FEE));
    carrier(&books, CIGNA, "Cigna");
    plan(&books, CIGNA_PLAN, CIGNA, "PPO");
    let (_patient, person, chart) = second_patient(&books, "cigna", "Sally", "Ride");
    coverage(&books, CIGNA_COVERAGE, &chart, CIGNA_PLAN, &person);
    file_billing_identifiers(&books.db);
    settle(
        &books,
        Case {
            key: "south",
            chart_id: &chart,
            coverage_id: CIGNA_COVERAGE,
            code_id: SOUTH_CODE,
            provider_id: RAO,
            office_id: SOUTH,
            on: OCTOBER_DAY,
            fee: SOUTH_FEE,
            write_off: SOUTH_WRITE_OFF,
        },
    );
    limited_reader(&books, NORTH_ONLY, Permission::ReportFinancial, Some(NORTH));
    let north_only = Reader {
        user_id: NORTH_ONLY,
    };
    let seen = catalog::run_report(&books.db, &north_only, "write_offs", &october(None)).unwrap();
    assert_eq!(names_of(&seen), vec!["Aetna", "Delta"]);
    assert_period_totals(&seen);
    let everyone = run(&books, None);
    assert_eq!(names_of(&everyone), vec!["Aetna", "Delta", "Cigna"]);
    assert_eq!(
        write_off_total(&everyone),
        PERIOD_WRITE_OFF + SOUTH_WRITE_OFF
    );
    assert_eq!(
        write_off_total(&everyone),
        contractual_movement(&books, OCTOBER, OCTOBER_END)
    );
    assert_row(
        &everyone,
        2,
        CIGNA,
        "Cigna",
        [
            1,
            SOUTH_FEE,
            SOUTH_FEE - SOUTH_WRITE_OFF,
            SOUTH_WRITE_OFF,
            3_000,
        ],
    );
    let south_only = catalog::run_report(
        &books.db,
        &READER,
        "write_offs",
        &ReportRequest {
            office_id: Some(SOUTH.to_string()),
            ..october(None)
        },
    )
    .unwrap();
    assert_eq!(names_of(&south_only), vec!["Cigna"]);
    assert_eq!(write_off_total(&south_only), SOUTH_WRITE_OFF);
    assert_eq!(south_only.office_id.as_deref(), Some(SOUTH));
    let denied = catalog::run_report(
        &books.db,
        &north_only,
        "write_offs",
        &ReportRequest {
            office_id: Some(SOUTH.to_string()),
            ..october(None)
        },
    )
    .unwrap();
    assert!(denied.rows.is_empty());
    assert_eq!(write_off_total(&denied), 0);
    assert_eq!(number(&denied.totals.as_ref().unwrap()[2]), 0);
    assert_eq!(denied.totals.as_ref().unwrap()[5], Cell::Empty);
}

#[test]
fn the_report_is_hidden_without_report_financial() {
    let books = reporting_books();
    limited_reader(&books, FINANCIAL_ONLY, Permission::ReportFinancial, None);
    limited_reader(&books, PRODUCTION_ONLY, Permission::ReportProduction, None);
    let financial = Reader {
        user_id: FINANCIAL_ONLY,
    };
    let production_only = Reader {
        user_id: PRODUCTION_ONLY,
    };
    assert!(
        catalog::run_report(
            &books.db,
            &financial,
            "write_offs",
            &ReportRequest::default()
        )
        .is_ok()
    );
    assert!(matches!(
        catalog::run_report(
            &books.db,
            &production_only,
            "write_offs",
            &ReportRequest::default()
        ),
        Err(ReportError::NotFound)
    ));
    assert_eq!(
        catalog::index(&books.db, &financial)
            .unwrap()
            .iter()
            .filter(|def| def.name == "write_offs")
            .map(|def| def.name)
            .collect::<Vec<_>>(),
        vec!["write_offs"]
    );
    assert_eq!(
        catalog::index(&books.db, &production_only)
            .unwrap()
            .iter()
            .filter(|def| def.name == "write_offs")
            .count(),
        0
    );
}

#[test]
fn an_undeclared_group_by_is_refused_and_every_declared_one_is_accepted() {
    let books = october_cases();
    let options: Vec<(&str, &str)> = REPORTS
        .iter()
        .find(|def| def.name == "write_offs")
        .unwrap()
        .group_by
        .iter()
        .map(|option| (option.value, option.label))
        .collect();
    assert_eq!(
        options,
        vec![
            ("insurer", "By payer"),
            ("code", "By code"),
            ("provider", "By provider")
        ]
    );
    let insurer = run(&books, Some("insurer"));
    let by_code = run(&books, Some("code"));
    let by_provider = run(&books, Some("provider"));
    let defaulted = run(&books, None);
    assert_eq!(defaulted.rows, insurer.rows);
    assert!(defaulted.filters.is_empty());
    assert_eq!(write_off_total(&insurer), PERIOD_WRITE_OFF);
    assert_eq!(write_off_total(&by_code), PERIOD_WRITE_OFF);
    assert_eq!(write_off_total(&by_provider), PERIOD_WRITE_OFF);
    assert_ne!(insurer.rows[0].key, by_code.rows[0].key);
    assert_ne!(by_code.rows[0].key, by_provider.rows[0].key);
    assert_eq!(
        by_provider.filters,
        vec![AppliedFilter {
            name: "group_by".to_string(),
            value: "provider".to_string(),
            label: "By provider".to_string(),
        }]
    );
    assert!(matches!(
        catalog::run_report(
            &books.db,
            &READER,
            "write_offs",
            &october(Some("everything"))
        ),
        Err(ReportError::Invalid("group_by"))
    ));
}

#[test]
fn a_share_of_one_half_basis_point_rounds_half_up_to_one() {
    let mut books = reporting_books();
    on_october(&mut books);
    set_practice_fee(&books.db, HALF_FEE);
    carrier(&books, DELTA, "Delta");
    plan(&books, DELTA_PLAN, DELTA, "PPO");
    coverage(
        &books,
        DELTA_COVERAGE,
        &books.chart_id,
        DELTA_PLAN,
        &books.person_id,
    );
    file_billing_identifiers(&books.db);
    let chart_id = books.chart_id.clone();
    settle(
        &books,
        Case {
            key: "half",
            chart_id: &chart_id,
            coverage_id: DELTA_COVERAGE,
            code_id: CODE,
            provider_id: GRACE,
            office_id: NORTH,
            on: OCTOBER_DAY,
            fee: HALF_FEE,
            write_off: HALF_WRITE_OFF,
        },
    );
    let report = run(&books, None);
    assert_row(
        &report,
        0,
        DELTA,
        "Delta",
        [1, HALF_FEE, HALF_FEE - HALF_WRITE_OFF, HALF_WRITE_OFF, 1],
    );
    assert_totals(
        &report,
        1,
        HALF_FEE,
        HALF_FEE - HALF_WRITE_OFF,
        HALF_WRITE_OFF,
        1,
    );
}
