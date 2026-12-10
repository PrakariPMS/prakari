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
    Cell, Column, ColumnKind, Filter, PeriodName, Report, ReportError, ReportRequest, Row,
};

const NORTH: &str = PRAKARI_OFFICE;
const SOUTH: &str = PRAKARI_CHICAGO_OFFICE;
const GRACE: &str = PRAKARI_PROVIDER;
const RAO: &str = PRAKARI_OTHER_PROVIDER;
const CARRIER: &str = "01JA0000000000000000000210";
const PLAN: &str = "01JA0000000000000000000211";
const COVERAGE: &str = "01JA0000000000000000000212";
const NORTH_ONLY: &str = "01JA0000000000000000000291";
const FINANCIAL_ONLY: &str = "01JA0000000000000000000292";
const ASSOCIATE: &str = "01JA0000000000000000000293";
const UNLINKED_ASSOCIATE: &str = "01JA0000000000000000000294";
const MIXED_OFFICES: &str = "01JA0000000000000000000295";
const MIXED_FULL_ROLE: &str = "01JA0000000000000000000296";
const MIXED_OWN_ROLE: &str = "01JA0000000000000000000297";
const PROVIDERLESS_COMMAND: &str = "01JA0000000000000000000298";
const CROWN_FEE: i64 = 145_000;
const CROWN_WRITE_OFF: i64 = 27_000;
const OCTOBER: &str = "2026-10-01";
const OCTOBER_END: &str = "2026-10-31";
const NOVEMBER_END: &str = "2026-11-30";

fn reporting_books() -> Books {
    let books = books();
    insert_prakari_provider(&books.db, RAO);
    execute(
        &books.db,
        "UPDATE provider SET name = 'Dr. Rao' WHERE id = ?1",
        [RAO],
    );
    set_practice_fee(&books.db, CROWN_FEE);
    books
}

struct Posted {
    procedure_id: String,
    entry_id: String,
}

fn crown(books: &Books, key: &str, provider_id: &str, office_id: &str, on: &str) -> Posted {
    let procedure_id = clinical::complete_procedure(
        &books.db,
        &request(&format!("{key}-complete"), "hash"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: CODE,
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
    let entry_id = charges::post_charge(&books.db, &request(key, "hash"), &procedure_id).unwrap();
    Posted {
        procedure_id,
        entry_id,
    }
}

fn insure(books: &Books) {
    execute(
        &books.db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Delta')",
        [CARRIER, PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT INTO insurance_plan (id, practice_id, carrier_id, name) VALUES (?1, ?2, ?3, 'PPO')",
        [PLAN, PRAKARI_PRACTICE, CARRIER],
    );
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'primary', '2020-01-01')",
        [COVERAGE, &books.chart_id, PLAN, &books.person_id],
    );
    file_billing_identifiers(&books.db);
}

fn write_off_on_claim(books: &Books, key: &str, procedures: &[(&Posted, i64)]) {
    let procedure_ids: Vec<&str> = procedures
        .iter()
        .map(|(posted, _)| posted.procedure_id.as_str())
        .collect();
    let claim_id = claims::create_claim(
        &books.db,
        &request(&format!("{key}-claim"), "hash"),
        &NewClaim {
            chart_id: &books.chart_id,
            coverage_id: COVERAGE,
            procedure_ids: &procedure_ids,
        },
    )
    .unwrap();
    claims::submit_claim_paper(
        &books.db,
        &request(&format!("{key}-submit"), "hash"),
        &claim_id,
    )
    .unwrap();
    let lines: Vec<EobLine> = procedures
        .iter()
        .map(|(posted, write_off)| EobLine {
            procedure_id: &posted.procedure_id,
            allowed_cents: CROWN_FEE - write_off,
            write_off_cents: *write_off,
            insurer_cents: (CROWN_FEE - write_off) / 2,
            patient_cents: (CROWN_FEE - write_off) / 2,
            open_cents: 0,
            reason_codes: &[],
        })
        .collect();
    claims::adjudicate_claim(
        &books.db,
        &request(&format!("{key}-adjudicate"), "hash"),
        &claim_id,
        &lines,
    )
    .unwrap();
}

fn between(from: &str, to: &str) -> ReportRequest {
    ReportRequest {
        from: Some(date(from)),
        to: Some(date(to)),
        ..ReportRequest::default()
    }
}

fn production(books: &Books, request: &ReportRequest) -> Report {
    catalog::run_report(&books.db, &READER, "production", request).unwrap()
}

fn cents(cell: &Cell) -> i64 {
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

fn figures(cells: &[Cell]) -> [i64; 3] {
    [cents(&cells[1]), cents(&cells[2]), cents(&cells[3])]
}

fn row_named<'a>(report: &'a Report, label: &str) -> &'a Row {
    report
        .rows
        .iter()
        .find(|row| text(&row.cells[0]) == label)
        .unwrap_or_else(|| panic!("no row {label}"))
}

fn labels(report: &Report) -> Vec<&str> {
    report.rows.iter().map(|row| text(&row.cells[0])).collect()
}

fn drilled(books: &Books, request: &ReportRequest, token: &str) -> Report {
    production(
        books,
        &ReportRequest {
            drill: Some(token.to_string()),
            ..request.clone()
        },
    )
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

fn limited_reader(books: &Books, user_id: &str, permission: Permission, office: Option<&str>) {
    insert_user(&books.db, user_id, "Limited");
    create_role(&books.db, user_id, "Limited", &[permission]);
    assign_role(&books.db, user_id, user_id, office);
}

#[test]
fn production_is_three_labelled_figures_each_stating_its_basis() {
    let books = reporting_books();
    let report = production(&books, &ReportRequest::default());
    assert_eq!(
        report.columns,
        vec![
            column("provider", "Provider", ColumnKind::Text, None),
            column("gross", "Gross", ColumnKind::Money, Some("fees")),
            column(
                "adjustments",
                "Adjustments",
                ColumnKind::Money,
                Some("write-offs and discounts posted in the period"),
            ),
            column(
                "net",
                "Net",
                ColumnKind::Money,
                Some("gross less adjustments")
            ),
        ]
    );
}

#[test]
fn net_is_gross_less_adjustments_on_every_row_with_different_figures_per_provider() {
    let books = reporting_books();
    insure(&books);
    let grace = crown(&books, "grace", GRACE, NORTH, "2026-11-03");
    set_practice_fee(&books.db, 60_000);
    crown(&books, "rao", RAO, NORTH, "2026-11-03");
    write_off_on_claim(&books, "grace", &[(&grace, CROWN_WRITE_OFF)]);
    let report = production(&books, &ReportRequest::default());
    assert_eq!(labels(&report), vec!["Dr. Grace", "Dr. Rao"]);
    assert_eq!(
        figures(&row_named(&report, "Dr. Grace").cells),
        [CROWN_FEE, CROWN_WRITE_OFF, CROWN_FEE - CROWN_WRITE_OFF]
    );
    assert_eq!(
        figures(&row_named(&report, "Dr. Rao").cells),
        [60_000, 0, 60_000]
    );
    assert_eq!(
        figures(report.totals.as_ref().unwrap()),
        [
            CROWN_FEE + 60_000,
            CROWN_WRITE_OFF,
            CROWN_FEE + 60_000 - CROWN_WRITE_OFF
        ]
    );
}

#[test]
fn ten_crowns_at_1450_with_270_written_off_each_report_14500_gross_2700_adjustments_11800_net() {
    let books = reporting_books();
    insure(&books);
    let crowns: Vec<Posted> = (0..10)
        .map(|number| {
            crown(
                &books,
                &format!("crown-{number}"),
                GRACE,
                NORTH,
                "2026-11-03",
            )
        })
        .collect();
    let written_off: Vec<(&Posted, i64)> = crowns
        .iter()
        .map(|posted| (posted, CROWN_WRITE_OFF))
        .collect();
    write_off_on_claim(&books, "delta", &written_off);
    let report = production(&books, &ReportRequest::default());
    assert_eq!(report.rows.len(), 1);
    assert_eq!(
        figures(report.totals.as_ref().unwrap()),
        [1_450_000, 270_000, 1_180_000]
    );
    assert_eq!(
        figures(&report.rows[0].cells),
        [1_450_000, 270_000, 1_180_000]
    );
}

#[test]
fn the_same_request_twice_gives_equal_rows_and_a_generated_at_from_the_database_clock() {
    let books = reporting_books();
    insure(&books);
    let posted = crown(&books, "crown", GRACE, NORTH, "2026-11-03");
    write_off_on_claim(&books, "delta", &[(&posted, CROWN_WRITE_OFF)]);
    let request = ReportRequest::default();
    let first = production(&books, &request);
    let second = production(&books, &request);
    assert_eq!(first.rows, second.rows);
    assert_eq!(first.totals, second.totals);
    assert_eq!(first.columns, second.columns);
    assert_eq!(first.generated_at, books.db.now_utc());
    assert!(!first.rows.is_empty());
}

struct Mixed {
    books: Books,
    reversed_crown: Posted,
    written_off_crown: Posted,
}

fn october_work_with_november_corrections() -> Mixed {
    let books = reporting_books();
    insure(&books);
    crown(&books, "october", GRACE, NORTH, "2026-10-10");
    let reversed_crown = crown(&books, "reversed", GRACE, NORTH, "2026-10-20");
    let written_off_crown = crown(&books, "written-off", GRACE, NORTH, "2026-10-25");
    set_practice_fee(&books.db, 50_000);
    crown(&books, "november", RAO, NORTH, "2026-11-03");
    journal::reverse_entry_today(
        &books.db,
        &request("reverse", "hash"),
        &reversed_crown.entry_id,
    )
    .unwrap();
    write_off_on_claim(&books, "late", &[(&written_off_crown, CROWN_WRITE_OFF)]);
    Mixed {
        books,
        reversed_crown,
        written_off_crown,
    }
}

#[test]
fn a_reversal_and_a_write_off_posted_in_november_belong_to_november_not_to_the_october_procedures()
{
    let mixed = october_work_with_november_corrections();
    let october = production(&mixed.books, &between(OCTOBER, OCTOBER_END));
    assert_eq!(labels(&october), vec!["Dr. Grace"]);
    assert_eq!(
        figures(&october.rows[0].cells),
        [3 * CROWN_FEE, 0, 3 * CROWN_FEE]
    );
    let november = production(&mixed.books, &between("2026-11-01", NOVEMBER_END));
    assert_eq!(labels(&november), vec!["Dr. Grace", "Dr. Rao"]);
    assert_eq!(
        figures(&row_named(&november, "Dr. Grace").cells),
        [-CROWN_FEE, CROWN_WRITE_OFF, -CROWN_FEE - CROWN_WRITE_OFF]
    );
    assert_eq!(
        figures(&row_named(&november, "Dr. Rao").cells),
        [50_000, 0, 50_000]
    );
}

#[test]
fn grouped_by_month_each_month_carries_its_own_entries() {
    let mixed = october_work_with_november_corrections();
    let request = ReportRequest {
        group_by: Some("month".to_string()),
        ..between(OCTOBER, NOVEMBER_END)
    };
    let report = production(&mixed.books, &request);
    assert_eq!(
        report.columns[0],
        column("month", "Month", ColumnKind::Text, None)
    );
    assert_eq!(labels(&report), vec!["2026-10", "2026-11"]);
    assert_eq!(
        figures(&report.rows[0].cells),
        [3 * CROWN_FEE, 0, 3 * CROWN_FEE]
    );
    assert_eq!(
        figures(&report.rows[1].cells),
        [
            50_000 - CROWN_FEE,
            CROWN_WRITE_OFF,
            50_000 - CROWN_FEE - CROWN_WRITE_OFF
        ]
    );
    assert_eq!(
        report
            .rows
            .iter()
            .map(|row| row.drill.clone())
            .collect::<Vec<_>>(),
        vec![
            Some("month:2026-10".to_string()),
            Some("month:2026-11".to_string())
        ]
    );
}

fn assert_drill_equals_cells(books: &Books, request: &ReportRequest) {
    let report = production(books, request);
    let mut tokens: Vec<(&str, [i64; 3])> = report
        .rows
        .iter()
        .map(|row| (row.drill.as_deref().unwrap(), figures(&row.cells)))
        .collect();
    tokens.push((
        report.totals_drill.as_deref().unwrap(),
        figures(report.totals.as_ref().unwrap()),
    ));
    for (token, expected) in tokens {
        let lines = drilled(books, request, token);
        assert!(lines.drilled, "{token}");
        let totals = lines.totals.as_ref().unwrap();
        assert_eq!(
            [cents(&totals[4]), cents(&totals[5]), cents(&totals[6])],
            expected,
            "{token}"
        );
        let summed: Vec<i64> = (4..7)
            .map(|index| lines.rows.iter().map(|row| cents(&row.cells[index])).sum())
            .collect();
        assert_eq!(summed, expected.to_vec(), "{token}");
    }
}

#[test]
fn drilling_a_row_or_the_total_returns_lines_whose_totals_equal_the_row_cells() {
    let mixed = october_work_with_november_corrections();
    for (from, to) in [("2026-10-15", "2026-11-03"), (OCTOBER, "2026-10-22")] {
        let by_provider = between(from, to);
        assert_drill_equals_cells(&mixed.books, &by_provider);
        let by_month = ReportRequest {
            group_by: Some("month".to_string()),
            ..by_provider
        };
        assert_drill_equals_cells(&mixed.books, &by_month);
    }
}

#[test]
fn a_drill_lists_one_row_per_procedure_with_patient_date_code_and_fee_adjustment_net() {
    let mixed = october_work_with_november_corrections();
    let request = between("2026-11-01", NOVEMBER_END);
    let grace = production(&mixed.books, &request);
    let token = row_named(&grace, "Dr. Grace").drill.clone().unwrap();
    let lines = drilled(&mixed.books, &request, &token);
    assert_eq!(lines.title, "Production · Dr. Grace");
    let drill_definitions: Vec<(&str, &str)> = lines
        .definitions
        .iter()
        .skip(3)
        .map(|definition| (definition.term.as_str(), definition.text.as_str()))
        .collect();
    assert_eq!(
        drill_definitions,
        vec![
            ("Service date", "The date the procedure was performed."),
            (
                "Amounts",
                "The entries posted in the period, which may be later than the service date."
            ),
        ]
    );
    assert_eq!(production(&mixed.books, &request).definitions.len(), 3);
    assert_eq!(
        lines
            .columns
            .iter()
            .map(|column| column.label.as_str())
            .collect::<Vec<_>>(),
        vec![
            "Patient",
            "Service date",
            "Code",
            "Tooth",
            "Fee",
            "Adjustment",
            "Net"
        ]
    );
    assert!(lines.columns[0].phi);
    let mut expected = vec![
        (
            mixed.reversed_crown.procedure_id.clone(),
            [-CROWN_FEE, 0, -CROWN_FEE],
        ),
        (
            mixed.written_off_crown.procedure_id.clone(),
            [0, CROWN_WRITE_OFF, -CROWN_WRITE_OFF],
        ),
    ];
    expected.sort();
    let mut shown: Vec<(String, [i64; 3])> = lines
        .rows
        .iter()
        .map(|row| {
            (
                row.key.clone(),
                [
                    cents(&row.cells[4]),
                    cents(&row.cells[5]),
                    cents(&row.cells[6]),
                ],
            )
        })
        .collect();
    shown.sort();
    assert_eq!(shown, expected);
    let reversed = lines
        .rows
        .iter()
        .find(|row| row.key == mixed.reversed_crown.procedure_id)
        .unwrap();
    assert_eq!(text(&reversed.cells[0]), "Lovelace, Ada");
    assert_eq!(text(&reversed.cells[1]), "2026-10-20");
    assert_eq!(text(&reversed.cells[2]), "T0002");
    assert_eq!(reversed.cells[3], Cell::Empty);
    assert_eq!(
        reversed.patient_id.as_deref(),
        Some(mixed.books.patient_id.as_str())
    );
    assert_eq!(reversed.drill, None);
}

#[test]
fn a_malformed_drill_token_is_refused() {
    let books = reporting_books();
    for token in ["", "provider:", "month:2026-13", "week:1", "everything"] {
        let outcome = catalog::run_report(
            &books.db,
            &READER,
            "production",
            &ReportRequest {
                drill: Some(token.to_string()),
                ..ReportRequest::default()
            },
        );
        assert!(
            matches!(outcome, Err(ReportError::Invalid("drill"))),
            "{token}"
        );
    }
}

#[test]
fn rows_from_an_office_the_reader_lacks_are_dropped_and_the_office_filter_picks_one_office() {
    let books = reporting_books();
    insert_prakari_chicago_office(&books.db);
    crown(&books, "north", GRACE, NORTH, "2026-11-03");
    set_practice_fee(&books.db, 60_000);
    crown(&books, "south", GRACE, SOUTH, "2026-11-03");
    limited_reader(
        &books,
        NORTH_ONLY,
        Permission::ReportProduction,
        Some(NORTH),
    );
    let north_only = Reader {
        user_id: NORTH_ONLY,
    };
    let everyone = ReportRequest::default();
    let seen = catalog::run_report(&books.db, &north_only, "production", &everyone).unwrap();
    assert_eq!(figures(&seen.rows[0].cells), [CROWN_FEE, 0, CROWN_FEE]);
    let everything = production(&books, &everyone);
    assert_eq!(
        figures(&everything.rows[0].cells),
        [CROWN_FEE + 60_000, 0, CROWN_FEE + 60_000]
    );
    let south = production(
        &books,
        &ReportRequest {
            office_id: Some(SOUTH.to_string()),
            ..everyone.clone()
        },
    );
    assert_eq!(figures(&south.rows[0].cells), [60_000, 0, 60_000]);
    assert_eq!(south.office_id.as_deref(), Some(SOUTH));
    let denied_office = catalog::run_report(
        &books.db,
        &north_only,
        "production",
        &ReportRequest {
            office_id: Some(SOUTH.to_string()),
            ..everyone
        },
    )
    .unwrap();
    assert!(denied_office.rows.is_empty());
}

#[test]
fn the_index_lists_only_what_the_reader_holds_and_a_hidden_report_is_not_found() {
    let books = reporting_books();
    limited_reader(&books, FINANCIAL_ONLY, Permission::ReportFinancial, None);
    let financial_only = Reader {
        user_id: FINANCIAL_ONLY,
    };
    let financial = catalog::index(&books.db, &financial_only).unwrap();
    assert_eq!(
        financial
            .iter()
            .filter(|def| def.permission != Permission::ReportFinancial)
            .map(|def| (def.name, def.permission))
            .collect::<Vec<_>>(),
        Vec::<(&str, Permission)>::new()
    );
    assert_eq!(
        financial
            .iter()
            .filter(|def| def.name == "production")
            .map(|def| def.name)
            .collect::<Vec<_>>(),
        Vec::<&str>::new()
    );
    let hidden = catalog::run_report(
        &books.db,
        &financial_only,
        "production",
        &ReportRequest::default(),
    );
    assert!(matches!(hidden, Err(ReportError::NotFound)));
    let held = catalog::index(&books.db, &READER).unwrap();
    assert_eq!(
        held.iter().map(|def| def.name).collect::<Vec<_>>(),
        REPORTS
            .iter()
            .filter(|def| def.permission != Permission::SecurityAuditView)
            .map(|def| def.name)
            .collect::<Vec<_>>()
    );
    let unknown = catalog::run_report(&books.db, &READER, "nonesuch", &ReportRequest::default());
    assert!(matches!(unknown, Err(ReportError::NotFound)));
}

#[test]
fn a_filter_the_report_does_not_declare_is_refused_by_name() {
    let books = reporting_books();
    for (request, name) in [
        (
            ReportRequest {
                provider_id: Some(GRACE.to_string()),
                ..ReportRequest::default()
            },
            "provider_id",
        ),
        (
            ReportRequest {
                weekday: Some("monday".to_string()),
                ..ReportRequest::default()
            },
            "weekday",
        ),
    ] {
        let outcome = catalog::run_report(&books.db, &READER, "production", &request);
        assert!(matches!(outcome, Err(ReportError::Invalid(refused)) if refused == name));
    }
    let bad_grouping = ReportRequest {
        group_by: Some("weekday".to_string()),
        ..ReportRequest::default()
    };
    assert!(matches!(
        catalog::run_report(&books.db, &READER, "production", &bad_grouping),
        Err(ReportError::Invalid("group_by"))
    ));
}

#[test]
fn named_periods_resolve_on_the_offices_local_today() {
    let books = reporting_books();
    let expected = [
        (PeriodName::ThisMonth, "2026-11-01", NOVEMBER_END),
        (PeriodName::LastMonth, OCTOBER, OCTOBER_END),
        (PeriodName::ThisQuarter, OCTOBER, "2026-12-31"),
        (PeriodName::LastQuarter, "2026-07-01", "2026-09-30"),
        (PeriodName::ThisYear, "2026-01-01", "2026-12-31"),
        (PeriodName::LastYear, "2025-01-01", "2025-12-31"),
    ];
    for (name, from, to) in expected {
        let report = production(
            &books,
            &ReportRequest {
                period: Some(name),
                ..ReportRequest::default()
            },
        );
        let period = report.period.unwrap();
        assert_eq!((period.from, period.to), (date(from), date(to)), "{name:?}");
    }
}

#[test]
fn a_period_is_resolved_on_the_local_date_even_when_utc_is_already_the_next_month() {
    let mut books = reporting_books();
    let late_october_in_denver = FixedOffset::east_opt(0)
        .unwrap()
        .with_ymd_and_hms(2026, 11, 1, 3, 0, 0)
        .unwrap();
    books.db.set_clock(Clock::Fixed(late_october_in_denver));
    let report = production(
        &books,
        &ReportRequest {
            period: Some(PeriodName::ThisMonth),
            ..ReportRequest::default()
        },
    );
    let period = report.period.unwrap();
    assert_eq!((period.from, period.to), (date(OCTOBER), date(OCTOBER_END)));
}

#[test]
fn with_no_period_given_the_default_is_this_month_and_explicit_dates_win_over_a_named_period() {
    let books = reporting_books();
    let default = production(&books, &ReportRequest::default())
        .period
        .unwrap();
    assert_eq!(
        (default.from, default.to, default.label.as_str()),
        (
            date("2026-11-01"),
            date(NOVEMBER_END),
            "Nov 1 to Nov 30, 2026"
        )
    );
    let explicit = production(
        &books,
        &ReportRequest {
            period: Some(PeriodName::LastYear),
            ..between("2026-02-03", "2026-02-09")
        },
    )
    .period
    .unwrap();
    assert_eq!(
        (explicit.from, explicit.to),
        (date("2026-02-03"), date("2026-02-09"))
    );
}

const DISCOUNT_PLAN: &str = "01JA0000000000000000000160";
const DISCOUNT_SUBSCRIPTION: &str = "01JA0000000000000000000161";
const DISCOUNT_PLAN_FEE: i64 = 100_000;

#[test]
fn a_discount_plan_charge_reports_the_discount_as_an_adjustment_and_a_reversal_nets_it_to_zero() {
    let books = reporting_books();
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
    let posted = crown(&books, "discounted", GRACE, NORTH, "2026-11-03");
    let plain = ReportRequest::default();
    let report = production(&books, &plain);
    let expected = [CROWN_FEE, CROWN_FEE - DISCOUNT_PLAN_FEE, DISCOUNT_PLAN_FEE];
    assert_eq!(figures(&report.rows[0].cells), expected);
    assert_eq!(figures(report.totals.as_ref().unwrap()), expected);
    let lines = drilled(&books, &plain, report.rows[0].drill.as_deref().unwrap());
    assert_eq!(lines.rows.len(), 1);
    assert_eq!(
        [
            cents(&lines.rows[0].cells[4]),
            cents(&lines.rows[0].cells[5]),
            cents(&lines.rows[0].cells[6])
        ],
        expected
    );
    journal::reverse_entry_today(&books.db, &request("reverse", "hash"), &posted.entry_id).unwrap();
    let reversed = production(&books, &plain);
    assert_eq!(figures(&reversed.rows[0].cells), [0, 0, 0]);
    assert_eq!(figures(reversed.totals.as_ref().unwrap()), [0, 0, 0]);
}

#[test]
fn exactly_one_explicit_date_is_refused_naming_the_missing_one_and_dates_override_a_named_period() {
    let books = reporting_books();
    let only_from = ReportRequest {
        from: Some(date(OCTOBER)),
        ..ReportRequest::default()
    };
    let only_to = ReportRequest {
        to: Some(date(OCTOBER_END)),
        period: Some(PeriodName::LastYear),
        ..ReportRequest::default()
    };
    assert!(matches!(
        catalog::run_report(&books.db, &READER, "production", &only_from),
        Err(ReportError::MissingDate("to"))
    ));
    assert!(matches!(
        catalog::run_report(&books.db, &READER, "production", &only_to),
        Err(ReportError::MissingDate("from"))
    ));
    let both = ReportRequest {
        period: Some(PeriodName::LastYear),
        ..between(OCTOBER, OCTOBER_END)
    };
    let period = production(&books, &both).period.unwrap();
    assert_eq!((period.from, period.to), (date(OCTOBER), date(OCTOBER_END)));
}

#[test]
fn in_the_first_quarter_last_quarter_is_the_previous_years_fourth_and_last_year_is_the_previous_year()
 {
    let mut books = reporting_books();
    let february = FixedOffset::east_opt(0)
        .unwrap()
        .with_ymd_and_hms(2026, 2, 10, 18, 0, 0)
        .unwrap();
    books.db.set_clock(Clock::Fixed(february));
    for (name, from, to) in [
        (PeriodName::LastQuarter, "2025-10-01", "2025-12-31"),
        (PeriodName::ThisQuarter, "2026-01-01", "2026-03-31"),
        (PeriodName::LastYear, "2025-01-01", "2025-12-31"),
        (PeriodName::LastMonth, "2026-01-01", "2026-01-31"),
    ] {
        let period = production(
            &books,
            &ReportRequest {
                period: Some(name),
                ..ReportRequest::default()
            },
        )
        .period
        .unwrap();
        assert_eq!((period.from, period.to), (date(from), date(to)), "{name:?}");
    }
}

#[test]
fn a_drill_token_naming_an_unknown_provider_is_refused_like_a_malformed_one() {
    let books = reporting_books();
    let outcome = catalog::run_report(
        &books.db,
        &READER,
        "production",
        &ReportRequest {
            drill: Some("provider:01JA0000000000000000009999".to_string()),
            ..ReportRequest::default()
        },
    );
    assert!(matches!(outcome, Err(ReportError::Invalid("drill"))));
}

fn audit_rows(books: &Books) -> Vec<(String, Option<String>, String)> {
    let mut statement = books
        .db
        .conn()
        .prepare("SELECT action, permission, outcome FROM audit_event ORDER BY position")
        .unwrap();
    statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

#[test]
fn a_hidden_report_writes_a_denied_audit_row_naming_the_permission_and_an_unknown_name_writes_none()
{
    let books = reporting_books();
    limited_reader(&books, FINANCIAL_ONLY, Permission::ReportFinancial, None);
    let financial_only = Reader {
        user_id: FINANCIAL_ONLY,
    };
    let before = audit_rows(&books);
    let unknown = catalog::run_report(
        &books.db,
        &financial_only,
        "nonesuch",
        &ReportRequest::default(),
    );
    assert!(matches!(unknown, Err(ReportError::NotFound)));
    assert_eq!(audit_rows(&books), before);
    let hidden = catalog::run_report(
        &books.db,
        &financial_only,
        "production",
        &ReportRequest::default(),
    );
    assert!(matches!(hidden, Err(ReportError::NotFound)));
    let after = audit_rows(&books);
    assert_eq!(after.len(), before.len() + 1);
    let last = after.last().unwrap();
    assert_eq!(last.1.as_deref(), Some("report.own_production"));
    assert_eq!(last.2, "denied");
}

#[test]
fn a_from_after_the_to_is_an_invalid_date() {
    let books = reporting_books();
    let outcome = catalog::run_report(
        &books.db,
        &READER,
        "production",
        &between(OCTOBER_END, OCTOBER),
    );
    assert!(matches!(outcome, Err(ReportError::InvalidDate)));
}

#[test]
fn every_declared_group_by_value_is_accepted_and_an_undeclared_one_is_refused() {
    let books = reporting_books();
    let options = |name: &str| -> Vec<(&str, &str)> {
        REPORTS
            .iter()
            .find(|def| def.name == name)
            .unwrap()
            .group_by
            .iter()
            .map(|option| (option.value, option.label))
            .collect()
    };
    assert_eq!(
        options("production"),
        vec![
            ("provider", "By provider"),
            ("month", "By month"),
            ("office", "By location"),
            ("office_provider", "By provider within location"),
            ("consolidated", "Consolidated"),
        ]
    );
    assert_eq!(options("payer_variance"), Vec::<(&str, &str)>::new());
    assert_eq!(options("denials"), vec![("reason", "By reason")]);
    assert_eq!(options("reactivation"), Vec::<(&str, &str)>::new());
    for def in REPORTS.iter().filter(|def| !def.group_by.is_empty()) {
        for option in def.group_by {
            let request = ReportRequest {
                group_by: Some(option.value.to_string()),
                ..ReportRequest::default()
            };
            assert!(
                catalog::run_report(&books.db, &READER, def.name, &request).is_ok(),
                "{} {}",
                def.name,
                option.value
            );
        }
        let undeclared = ReportRequest {
            group_by: Some("everything".to_string()),
            ..ReportRequest::default()
        };
        assert!(matches!(
            catalog::run_report(&books.db, &READER, def.name, &undeclared),
            Err(ReportError::Invalid("group_by"))
        ));
    }
}

#[test]
fn the_catalog_is_exactly_these_reports_with_their_keys_groups_and_permissions() {
    let catalog: Vec<(&str, char, &str, Permission)> = REPORTS
        .iter()
        .map(|def| (def.name, def.key, def.group.name(), def.permission))
        .collect();
    #[rustfmt::skip]
    let expected = vec![
        ("production", 'p', "production", Permission::ReportOwnProduction),
        ("payer_variance", 'v', "worklist", Permission::ClaimView),
        ("denials", 'd', "worklist", Permission::ClaimView),
        ("unconfirmed", 'u', "worklist", Permission::ScheduleView),
        ("patient_audit", 'a', "security", Permission::SecurityAuditView),
        ("reactivation", 'r', "worklist", Permission::MoneyViewLedger),
        ("credit_balances", 'c', "money", Permission::ReportFinancial),
        ("aged_unbilled", 'b', "worklist", Permission::ClaimView),
        ("write_offs", 'w', "insurance", Permission::ReportFinancial),
        ("perio_stage_changes", 'g', "clinical", Permission::ChartView),
        ("hygiene", 'h', "schedule", Permission::ReportProduction),
        ("unapplied_payments", 'm', "money", Permission::ReportFinancial),
        ("contracted_fees", 'f', "insurance", Permission::ReportFinancial),
        ("ar_aging", 'i', "money", Permission::ReportFinancial),
        ("case_acceptance", 'e', "production", Permission::ReportProduction),
        ("emergency_visits", 'y', "schedule", Permission::ScheduleView),
        ("no_shows", 'n', "schedule", Permission::ReportProduction),
        (
            "unscheduled_treatment",
            's',
            "worklist",
            Permission::ReportProduction,
        ),
        ("lab_cases", 'l', "worklist", Permission::ScheduleView),
        ("exports", 'x', "security", Permission::SecurityAuditView),
        ("predeterminations", 'q', "worklist", Permission::ClaimView),
        ("payment_plans", 'o', "worklist", Permission::MoneyViewLedger),
        ("new_patients", 'j', "schedule", Permission::ReportProduction),
        ("recall_outreach", 'k', "schedule", Permission::ScheduleView),
        ("close_exceptions", 't', "money", Permission::ReportFinancial),
        ("schedule_calls", 'z', "worklist", Permission::ScheduleView),
        ("prescriptions", '1', "clinical", Permission::ReportProduction),
        ("referrals", '2', "worklist", Permission::ScheduleView),
        ("overdue_tasks", '3', "worklist", Permission::ScheduleView),
        ("provider_collections", '4', "money", Permission::ReportFinancial),
        ("production_collections", '5', "money", Permission::ReportFinancial),
        ("provider_productivity", '6', "production", Permission::ReportProduction),
        ("schedule_utilization", '7', "production", Permission::ReportProduction),
        ("outstanding_claims", '8', "money", Permission::ReportFinancial),
        ("recall_completion", '9', "production", Permission::ReportProduction),
        ("patient_retention", '0', "schedule", Permission::ReportProduction),
        ("inquiry_conversion", 'A', "schedule", Permission::ReportProduction),
        ("clinical_quality", 'B', "clinical", Permission::ChartView),
        ("accounting_summary", 'C', "money", Permission::ReportFinancial),
    ];
    assert_eq!(catalog, expected);
}

#[test]
fn catalog_names_and_keys_are_unique_and_every_definition_asks_for_a_permission_it_declares() {
    let mut names: Vec<&str> = REPORTS.iter().map(|def| def.name).collect();
    let mut keys: Vec<char> = REPORTS.iter().map(|def| def.key).collect();
    names.sort();
    names.dedup();
    keys.sort();
    keys.dedup();
    assert_eq!(names.len(), REPORTS.len());
    assert_eq!(keys.len(), REPORTS.len());
    let production = REPORTS.iter().find(|def| def.name == "production").unwrap();
    assert_eq!(production.permission, Permission::ReportOwnProduction);
    assert_eq!(production.key, 'p');
}

#[test]
fn every_required_filter_is_declared_and_only_patient_audit_requires_patient() {
    for def in REPORTS {
        for required in def.required_filters {
            assert!(
                def.filters.contains(required),
                "{} requires {:?} without declaring it",
                def.name,
                required
            );
        }
        let expected: &[Filter] = if def.name == "patient_audit" {
            &[Filter::Patient]
        } else {
            &[]
        };
        assert_eq!(def.required_filters, expected, "{}", def.name);
    }
}

fn link_provider(books: &Books, provider_id: &str, user_id: &str) {
    execute(
        &books.db,
        "UPDATE provider SET user_id = ?1 WHERE id = ?2",
        [user_id, provider_id],
    );
}

fn account_id(books: &Books, role: &str) -> String {
    books
        .db
        .conn()
        .query_row(
            "SELECT id FROM account WHERE practice_id = ?1 AND role = ?2",
            [PRAKARI_PRACTICE, role],
            |row| row.get(0),
        )
        .unwrap()
}

fn post_providerless_production(books: &Books, office_id: &str, on: &str, cents: i64) {
    execute(
        &books.db,
        "INSERT INTO command \
         (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, 'post_charge', 'providerless', 'hash', '', '2026-11-03T12:00:00.000Z')",
        [PROVIDERLESS_COMMAND, PRAKARI_ACTOR],
    );
    let ar = account_id(books, "accounts_receivable");
    let prod = account_id(books, "production");
    let mut ar_line = NewLine::debit(&ar, office_id, cents);
    ar_line.responsible_person_id = Some(&books.person_id);
    journal::post_entry(
        &books.db,
        &NewEntry {
            practice_id: PRAKARI_PRACTICE,
            occurred_on: date(on),
            command_id: PROVIDERLESS_COMMAND,
            lines: &[ar_line, NewLine::credit(&prod, office_id, cents)],
        },
    )
    .unwrap();
}

fn write_off_with_fees(books: &Books, key: &str, procedures: &[(&Posted, i64, i64)]) {
    let procedure_ids: Vec<&str> = procedures
        .iter()
        .map(|(posted, _, _)| posted.procedure_id.as_str())
        .collect();
    let claim_id = claims::create_claim(
        &books.db,
        &request(&format!("{key}-claim"), "hash"),
        &NewClaim {
            chart_id: &books.chart_id,
            coverage_id: COVERAGE,
            procedure_ids: &procedure_ids,
        },
    )
    .unwrap();
    claims::submit_claim_paper(
        &books.db,
        &request(&format!("{key}-submit"), "hash"),
        &claim_id,
    )
    .unwrap();
    let lines: Vec<EobLine> = procedures
        .iter()
        .map(|(posted, fee, write_off)| EobLine {
            procedure_id: &posted.procedure_id,
            allowed_cents: fee - write_off,
            write_off_cents: *write_off,
            insurer_cents: (fee - write_off) / 2,
            patient_cents: (fee - write_off) - (fee - write_off) / 2,
            open_cents: 0,
            reason_codes: &[],
        })
        .collect();
    claims::adjudicate_claim(
        &books.db,
        &request(&format!("{key}-adjudicate"), "hash"),
        &claim_id,
        &lines,
    )
    .unwrap();
}

#[test]
fn an_associate_with_own_production_sees_only_linked_provider_in_summary_and_drills_and_financial_reports_are_denied()
 {
    let books = reporting_books();
    insure(&books);
    set_practice_fee(&books.db, 95_000);
    let grace_oct = crown(&books, "grace-oct", GRACE, NORTH, "2026-10-12");
    set_practice_fee(&books.db, 80_000);
    crown(&books, "rao-oct", RAO, NORTH, "2026-10-14");
    set_practice_fee(&books.db, CROWN_FEE);
    let grace_nov = crown(&books, "grace-nov", GRACE, NORTH, "2026-11-03");
    set_practice_fee(&books.db, 60_000);
    let rao_nov = crown(&books, "rao-nov", RAO, NORTH, "2026-11-03");
    write_off_with_fees(
        &books,
        "nov-wo",
        &[
            (&grace_nov, CROWN_FEE, CROWN_WRITE_OFF),
            (&rao_nov, 60_000, 10_000),
        ],
    );

    insert_user(&books.db, ASSOCIATE, "Dr. Grace");
    assign_template(&books.db, ASSOCIATE, "dds", None);
    link_provider(&books, GRACE, ASSOCIATE);
    let associate = Reader { user_id: ASSOCIATE };

    let indexed: Vec<&str> = catalog::index(&books.db, &associate)
        .unwrap()
        .into_iter()
        .map(|def| def.name)
        .collect();
    assert_eq!(
        indexed,
        vec![
            "production",
            "payer_variance",
            "denials",
            "unconfirmed",
            "reactivation",
            "aged_unbilled",
            "perio_stage_changes",
            "emergency_visits",
            "lab_cases",
            "predeterminations",
            "payment_plans",
            "recall_outreach",
            "schedule_calls",
            "referrals",
            "overdue_tasks",
            "clinical_quality",
        ]
    );

    let range = between(OCTOBER, NOVEMBER_END);
    let full = production(&books, &range);
    assert_eq!(labels(&full), vec!["Dr. Grace", "Dr. Rao"]);
    assert_eq!(
        figures(full.totals.as_ref().unwrap()),
        [
            95_000 + 80_000 + CROWN_FEE + 60_000,
            CROWN_WRITE_OFF + 10_000,
            95_000 + 80_000 + CROWN_FEE + 60_000 - CROWN_WRITE_OFF - 10_000
        ]
    );

    let own = catalog::run_report(&books.db, &associate, "production", &range).unwrap();
    assert_eq!(labels(&own), vec!["Dr. Grace"]);
    let grace_total = [
        95_000 + CROWN_FEE,
        CROWN_WRITE_OFF,
        95_000 + CROWN_FEE - CROWN_WRITE_OFF,
    ];
    assert_eq!(figures(&own.rows[0].cells), grace_total);
    assert_eq!(figures(own.totals.as_ref().unwrap()), grace_total);

    let by_month = catalog::run_report(
        &books.db,
        &associate,
        "production",
        &ReportRequest {
            group_by: Some("month".to_string()),
            ..range.clone()
        },
    )
    .unwrap();
    assert_eq!(labels(&by_month), vec!["2026-10", "2026-11"]);
    assert_eq!(figures(&by_month.rows[0].cells), [95_000, 0, 95_000]);
    assert_eq!(
        figures(&by_month.rows[1].cells),
        [CROWN_FEE, CROWN_WRITE_OFF, CROWN_FEE - CROWN_WRITE_OFF]
    );
    assert_eq!(figures(by_month.totals.as_ref().unwrap()), grace_total);

    let own_drill = catalog::run_report(
        &books.db,
        &associate,
        "production",
        &ReportRequest {
            drill: Some(format!("provider:{GRACE}")),
            ..range.clone()
        },
    )
    .unwrap();
    let mut own_keys: Vec<&str> = own_drill.rows.iter().map(|row| row.key.as_str()).collect();
    let mut expected_keys = vec![
        grace_oct.procedure_id.as_str(),
        grace_nov.procedure_id.as_str(),
    ];
    own_keys.sort();
    expected_keys.sort();
    assert_eq!(own_keys, expected_keys);
    let own_drill_totals = own_drill.totals.as_ref().unwrap();
    assert_eq!(
        [
            cents(&own_drill_totals[4]),
            cents(&own_drill_totals[5]),
            cents(&own_drill_totals[6])
        ],
        grace_total
    );

    let all_drill = catalog::run_report(
        &books.db,
        &associate,
        "production",
        &ReportRequest {
            drill: Some("all".to_string()),
            ..range.clone()
        },
    )
    .unwrap();
    let mut all_keys: Vec<&str> = all_drill.rows.iter().map(|row| row.key.as_str()).collect();
    all_keys.sort();
    assert_eq!(all_keys, expected_keys);
    let all_totals = all_drill.totals.as_ref().unwrap();
    assert_eq!(
        [
            cents(&all_totals[4]),
            cents(&all_totals[5]),
            cents(&all_totals[6])
        ],
        grace_total
    );

    let month_drill = catalog::run_report(
        &books.db,
        &associate,
        "production",
        &ReportRequest {
            drill: Some("month:2026-11".to_string()),
            ..range.clone()
        },
    )
    .unwrap();
    assert_eq!(
        month_drill
            .rows
            .iter()
            .map(|row| row.key.as_str())
            .collect::<Vec<_>>(),
        vec![grace_nov.procedure_id.as_str()]
    );

    let other_drill = catalog::run_report(
        &books.db,
        &associate,
        "production",
        &ReportRequest {
            drill: Some(format!("provider:{RAO}")),
            ..range
        },
    )
    .unwrap();
    assert!(other_drill.rows.is_empty());
    assert_eq!(
        other_drill.totals,
        Some(vec![
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Number(0),
            Cell::Number(0),
            Cell::Number(0),
        ])
    );

    for financial_report in ["ar_aging", "write_offs"] {
        let before = audit_rows(&books);
        let outcome = catalog::run_report(
            &books.db,
            &associate,
            financial_report,
            &ReportRequest::default(),
        );
        assert!(
            matches!(outcome, Err(ReportError::NotFound)),
            "{financial_report}"
        );
        let after = audit_rows(&books);
        assert_eq!(after.len(), before.len() + 1, "{financial_report}");
        assert_eq!(
            after.last().unwrap(),
            &(
                financial_report.to_string(),
                Some("report.financial".to_string()),
                "denied".to_string(),
            )
        );
    }
}

#[test]
fn an_own_production_reader_with_no_linked_provider_gets_empty_rows_including_providerless_lines() {
    let books = reporting_books();
    crown(&books, "grace", GRACE, NORTH, "2026-11-03");
    set_practice_fee(&books.db, 60_000);
    crown(&books, "rao", RAO, NORTH, "2026-11-03");
    post_providerless_production(&books, NORTH, "2026-11-03", 25_000);

    limited_reader(
        &books,
        UNLINKED_ASSOCIATE,
        Permission::ReportOwnProduction,
        None,
    );
    let unlinked = Reader {
        user_id: UNLINKED_ASSOCIATE,
    };

    let full = production(&books, &ReportRequest::default());
    assert_eq!(labels(&full), vec!["Dr. Grace", "Dr. Rao", "No provider"]);

    let summary = catalog::run_report(
        &books.db,
        &unlinked,
        "production",
        &ReportRequest::default(),
    )
    .unwrap();
    assert!(summary.rows.is_empty());
    assert_eq!(
        summary.totals,
        Some(vec![
            Cell::Empty,
            Cell::Number(0),
            Cell::Number(0),
            Cell::Number(0),
        ])
    );

    for token in ["all", &format!("provider:{GRACE}"), "provider:none"] {
        let drilled = catalog::run_report(
            &books.db,
            &unlinked,
            "production",
            &ReportRequest {
                drill: Some(token.to_string()),
                ..ReportRequest::default()
            },
        )
        .unwrap();
        assert!(drilled.rows.is_empty(), "{token}");
        assert_eq!(
            drilled.totals,
            Some(vec![
                Cell::Empty,
                Cell::Empty,
                Cell::Empty,
                Cell::Empty,
                Cell::Number(0),
                Cell::Number(0),
                Cell::Number(0),
            ]),
            "{token}"
        );
    }
}

#[test]
fn a_reader_with_full_production_at_north_and_own_production_at_south_sees_all_at_north_and_only_own_at_south()
 {
    let books = reporting_books();
    insert_prakari_chicago_office(&books.db);
    set_practice_fee(&books.db, 111_000);
    crown(&books, "grace-north", GRACE, NORTH, "2026-11-03");
    set_practice_fee(&books.db, 222_000);
    let rao_north = crown(&books, "rao-north", RAO, NORTH, "2026-11-03");
    set_practice_fee(&books.db, 333_000);
    let grace_south = crown(&books, "grace-south", GRACE, SOUTH, "2026-11-03");
    set_practice_fee(&books.db, 444_000);
    crown(&books, "rao-south", RAO, SOUTH, "2026-11-03");

    insert_user(&books.db, MIXED_OFFICES, "Mixed");
    create_role(
        &books.db,
        MIXED_FULL_ROLE,
        "Full North",
        &[Permission::ReportProduction],
    );
    create_role(
        &books.db,
        MIXED_OWN_ROLE,
        "Own South",
        &[Permission::ReportOwnProduction],
    );
    assign_role(&books.db, MIXED_OFFICES, MIXED_FULL_ROLE, Some(NORTH));
    assign_role(&books.db, MIXED_OFFICES, MIXED_OWN_ROLE, Some(SOUTH));
    link_provider(&books, GRACE, MIXED_OFFICES);
    let mixed = Reader {
        user_id: MIXED_OFFICES,
    };

    let all_offices =
        catalog::run_report(&books.db, &mixed, "production", &ReportRequest::default()).unwrap();
    assert_eq!(labels(&all_offices), vec!["Dr. Grace", "Dr. Rao"]);
    assert_eq!(
        figures(&row_named(&all_offices, "Dr. Grace").cells),
        [444_000, 0, 444_000]
    );
    assert_eq!(
        figures(&row_named(&all_offices, "Dr. Rao").cells),
        [222_000, 0, 222_000]
    );
    assert_eq!(
        figures(all_offices.totals.as_ref().unwrap()),
        [666_000, 0, 666_000]
    );

    let rao_drill = catalog::run_report(
        &books.db,
        &mixed,
        "production",
        &ReportRequest {
            drill: Some(format!("provider:{RAO}")),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert_eq!(
        rao_drill
            .rows
            .iter()
            .map(|row| row.key.as_str())
            .collect::<Vec<_>>(),
        vec![rao_north.procedure_id.as_str()]
    );

    let north_only = catalog::run_report(
        &books.db,
        &mixed,
        "production",
        &ReportRequest {
            office_id: Some(NORTH.to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert_eq!(labels(&north_only), vec!["Dr. Grace", "Dr. Rao"]);
    assert_eq!(
        figures(north_only.totals.as_ref().unwrap()),
        [333_000, 0, 333_000]
    );

    let south_only = catalog::run_report(
        &books.db,
        &mixed,
        "production",
        &ReportRequest {
            office_id: Some(SOUTH.to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert_eq!(labels(&south_only), vec!["Dr. Grace"]);
    assert_eq!(figures(&south_only.rows[0].cells), [333_000, 0, 333_000]);
    assert_eq!(
        figures(south_only.totals.as_ref().unwrap()),
        [333_000, 0, 333_000]
    );

    let south_all_drill = catalog::run_report(
        &books.db,
        &mixed,
        "production",
        &ReportRequest {
            office_id: Some(SOUTH.to_string()),
            drill: Some("all".to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert_eq!(
        south_all_drill
            .rows
            .iter()
            .map(|row| row.key.as_str())
            .collect::<Vec<_>>(),
        vec![grace_south.procedure_id.as_str()]
    );

    let south_rao_drill = catalog::run_report(
        &books.db,
        &mixed,
        "production",
        &ReportRequest {
            office_id: Some(SOUTH.to_string()),
            drill: Some(format!("provider:{RAO}")),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert!(south_rao_drill.rows.is_empty());
}

#[test]
fn production_and_provider_collections_both_prefer_procedure_office_and_provider_over_line_columns()
{
    let books = reporting_books();
    insert_prakari_chicago_office(&books.db);
    set_practice_fee(&books.db, 100_000);
    let grace_north = crown(&books, "grace-n", GRACE, NORTH, "2026-10-05");
    // Simulate a cross-office/cross-provider adjustment line on that procedure.
    let command_id = "01JA000000000000000000C999";
    execute(
        &books.db,
        "INSERT INTO command \
         (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, 'post_patient_adjustment', ?1, 'hash', '', '2026-10-06T12:00:00.000Z')",
        [command_id, PRAKARI_ACTOR],
    );
    let disc_acct = account_id(&books, "discount");
    let ar_acct = account_id(&books, "accounts_receivable");
    let mut disc_line = NewLine::debit(&disc_acct, SOUTH, 15_000);
    disc_line.procedure_id = Some(&grace_north.procedure_id);
    disc_line.provider_id = Some(RAO);
    disc_line.chart_id = Some(&books.chart_id);
    let mut ar_line = NewLine::credit(&ar_acct, SOUTH, 15_000);
    ar_line.procedure_id = Some(&grace_north.procedure_id);
    ar_line.provider_id = Some(RAO);
    ar_line.chart_id = Some(&books.chart_id);
    ar_line.responsible_person_id = Some(&books.person_id);
    journal::post_entry(
        &books.db,
        &NewEntry {
            practice_id: PRAKARI_PRACTICE,
            occurred_on: date("2026-10-06"),
            command_id,
            lines: &[disc_line, ar_line],
        },
    )
    .unwrap();

    let prod_north = catalog::run_report(
        &books.db,
        &READER,
        "production",
        &ReportRequest {
            from: Some(date("2026-10-01")),
            to: Some(date("2026-10-31")),
            office_id: Some(NORTH.to_string()),
            group_by: Some("office_provider".to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert_eq!(prod_north.rows.len(), 1);
    assert_eq!(prod_north.rows[0].key, format!("{NORTH}:{GRACE}"));
    assert_eq!(
        figures(&prod_north.rows[0].cells),
        [100_000, 15_000, 85_000]
    );

    let prod_south = catalog::run_report(
        &books.db,
        &READER,
        "production",
        &ReportRequest {
            from: Some(date("2026-10-01")),
            to: Some(date("2026-10-31")),
            office_id: Some(SOUTH.to_string()),
            group_by: Some("office_provider".to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert!(prod_south.rows.is_empty());

    let coll_north = catalog::run_report(
        &books.db,
        &READER,
        "provider_collections",
        &ReportRequest {
            from: Some(date("2026-10-01")),
            to: Some(date("2026-10-31")),
            office_id: Some(NORTH.to_string()),
            group_by: Some("office_provider".to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert_eq!(coll_north.rows.len(), 1);
    assert_eq!(coll_north.rows[0].key, format!("{NORTH}:{GRACE}"));
    assert_eq!(coll_north.rows[0].cells[3], Cell::Number(15_000));
}
