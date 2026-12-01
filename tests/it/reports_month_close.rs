use crate::common::*;
use chrono::{FixedOffset, NaiveDate, TimeZone};
use prakari::charges;
use prakari::claims::{self, EobLine, EobPayment, InsurerPaymentMethod, NewClaim, NewEob};
use prakari::clinical::{self, CompletedProcedure};
use prakari::commands::Reader;
use prakari::db::Clock;
use prakari::journal;
use prakari::permissions::Permission;
use prakari::receipts::{self, NewAllocation, NewPayment, Tender};
use prakari::reports::catalog;
use prakari::reports::model::{Cell, Report, ReportError, ReportRequest};

const DELTA: &str = "01JA0000000000000000000750";
const DELTA_PLAN: &str = "01JA0000000000000000000751";
const DELTA_SCHEDULE: &str = "01JA0000000000000000000752";
const CLOSER_USER: &str = "01JA0000000000000000000753";
const CLOSER_ROLE: &str = "test-role-month-close-closer";
const DENVER_FIN_USER: &str = "01JA0000000000000000000754";
const FIN_ROLE: &str = "test-role-month-close-fin";
const PROD_ONLY_USER: &str = "01JA0000000000000000000755";
const PROD_ROLE: &str = "test-role-month-close-prod";

fn denver_noon(year: i32, month: u32, day: u32) -> chrono::DateTime<FixedOffset> {
    FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(year, month, day, 12, 0, 0)
        .unwrap()
}

fn setup_plan(books: &Books, code_id: &str, allowed_cents: i64) {
    execute(
        &books.db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Delta Dental PPO')",
        [DELTA, PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, 'Delta PPO Allowed')",
        [DELTA_SCHEDULE, PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, allowed_fee_schedule_id, \
          deductible_kind, deductible_cents, coinsurance_kind, coinsurance_percent, \
          annual_max_kind, annual_max_cents) \
         VALUES (?1, ?2, ?3, 'Delta PPO', ?4, 'amount', 0, 'percent', 50, 'amount', 500000)",
        [DELTA_PLAN, PRAKARI_PRACTICE, DELTA, DELTA_SCHEDULE],
    );
    insert_fee(&books.db, DELTA_SCHEDULE, code_id, Some(allowed_cents));
}

fn covered_patient(
    books: &Books,
    key: &str,
    first: &str,
    last: &str,
    coverage_id: &str,
) -> (String, String, String) {
    let (patient_id, person_id) = new_patient(&books.db, key, first, last);
    let chart_id = office_chart(&books.db, &patient_id);
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, \
          member_id, ordinal, effective_from) \
         VALUES (?1, ?2, ?3, ?4, 'self', ?5, 'primary', '2020-01-01')",
        [coverage_id, &chart_id, DELTA_PLAN, &person_id, key],
    );
    (person_id, patient_id, chart_id)
}

fn complete_and_charge_at(
    books: &Books,
    key: &str,
    chart_id: &str,
    office_id: &str,
    code: &str,
    on: NaiveDate,
) -> String {
    let procedure_id = clinical::complete_procedure(
        &books.db,
        &request(&format!("{key}-comp"), "h"),
        &CompletedProcedure {
            chart_id,
            procedure_code_id: code,
            service_date: on,
            provider_id: PRAKARI_PROVIDER,
            office_id,
            target: whole_mouth(),
            plan_item_id: None,
            appointment_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
        },
    )
    .unwrap()
    .procedure_id;
    charges::post_charge(
        &books.db,
        &request(&format!("{key}-chg"), "h"),
        &procedure_id,
    )
    .unwrap();
    procedure_id
}

fn row_named<'a>(report: &'a Report, key: &str) -> &'a [Cell] {
    &report
        .rows
        .iter()
        .find(|row| row.key == key)
        .unwrap_or_else(|| panic!("missing row {key}"))
        .cells
}

fn october_request(office_id: Option<&str>, group_by: Option<&str>) -> ReportRequest {
    ReportRequest {
        from: Some(date("2026-10-01")),
        to: Some(date("2026-10-31")),
        office_id: office_id.map(str::to_string),
        group_by: group_by.map(str::to_string),
        ..ReportRequest::default()
    }
}

#[test]
fn month_close_reconciles_submitted_paid_denied_and_outstanding_claims_and_ties_insurance_ar_to_ar_aging_to_the_penny()
 {
    let mut books = books();
    insert_prakari_chicago_office(&books.db);
    file_billing_identifiers(&books.db);
    insert_code(&books.db, "code-crown", "D2740");
    insert_fee(&books.db, PRACTICE_SCHEDULE, "code-crown", Some(120_000));
    setup_plan(&books, "code-crown", 100_000);

    create_role(
        &books.db,
        FIN_ROLE,
        "Financial",
        &[Permission::ReportFinancial],
    );
    insert_user(&books.db, DENVER_FIN_USER, "Denver Fin");
    assign_role(&books.db, DENVER_FIN_USER, FIN_ROLE, Some(PRAKARI_OFFICE));

    let (_, _, chart_sep) =
        covered_patient(&books, "p-sep", "Sep", "Open", "01JA0000000000000000000760");
    let (_, _, chart_paid) = covered_patient(
        &books,
        "p-paid",
        "Oct",
        "Paid",
        "01JA0000000000000000000761",
    );
    let (_, _, chart_denied) = covered_patient(
        &books,
        "p-den",
        "Oct",
        "Denied",
        "01JA0000000000000000000762",
    );
    let (_, _, chart_open) = covered_patient(
        &books,
        "p-open",
        "Oct",
        "Pending",
        "01JA0000000000000000000763",
    );
    let (_, _, chart_est) = covered_patient(
        &books,
        "p-est",
        "Oct",
        "Unclaimed",
        "01JA0000000000000000000764",
    );
    let (_, _, chart_chi) = covered_patient(
        &books,
        "p-chi",
        "Chicago",
        "Claim",
        "01JA0000000000000000000765",
    );

    books.db.set_clock(Clock::Fixed(denver_noon(2026, 9, 25)));
    let proc_sep = complete_and_charge_at(
        &books,
        "sep-work",
        &chart_sep,
        PRAKARI_OFFICE,
        "code-crown",
        date("2026-09-25"),
    );
    let claim_sep = claims::create_claim(
        &books.db,
        &request("sep-claim", "h"),
        &NewClaim {
            chart_id: &chart_sep,
            coverage_id: "01JA0000000000000000000760",
            procedure_ids: &[&proc_sep],
        },
    )
    .unwrap();
    claims::submit_claim_paper(&books.db, &request("sep-sub", "h"), &claim_sep).unwrap();

    books.db.set_clock(Clock::Fixed(denver_noon(2026, 10, 10)));
    let proc_paid = complete_and_charge_at(
        &books,
        "paid-work",
        &chart_paid,
        PRAKARI_OFFICE,
        "code-crown",
        date("2026-10-10"),
    );
    let claim_paid = claims::create_claim(
        &books.db,
        &request("paid-claim", "h"),
        &NewClaim {
            chart_id: &chart_paid,
            coverage_id: "01JA0000000000000000000761",
            procedure_ids: &[&proc_paid],
        },
    )
    .unwrap();
    claims::submit_claim_paper(&books.db, &request("paid-sub", "h"), &claim_paid).unwrap();

    let proc_denied = complete_and_charge_at(
        &books,
        "den-work",
        &chart_denied,
        PRAKARI_OFFICE,
        "code-crown",
        date("2026-10-10"),
    );
    let claim_denied = claims::create_claim(
        &books.db,
        &request("den-claim", "h"),
        &NewClaim {
            chart_id: &chart_denied,
            coverage_id: "01JA0000000000000000000762",
            procedure_ids: &[&proc_denied],
        },
    )
    .unwrap();
    claims::submit_claim_paper(&books.db, &request("den-sub", "h"), &claim_denied).unwrap();

    let proc_open = complete_and_charge_at(
        &books,
        "open-work",
        &chart_open,
        PRAKARI_OFFICE,
        "code-crown",
        date("2026-10-10"),
    );
    let claim_open = claims::create_claim(
        &books.db,
        &request("open-claim", "h"),
        &NewClaim {
            chart_id: &chart_open,
            coverage_id: "01JA0000000000000000000763",
            procedure_ids: &[&proc_open],
        },
    )
    .unwrap();
    claims::submit_claim_paper(&books.db, &request("open-sub", "h"), &claim_open).unwrap();

    complete_and_charge_at(
        &books,
        "est-work",
        &chart_est,
        PRAKARI_OFFICE,
        "code-crown",
        date("2026-10-10"),
    );

    let proc_chi = complete_and_charge_at(
        &books,
        "chi-work",
        &chart_chi,
        PRAKARI_CHICAGO_OFFICE,
        "code-crown",
        date("2026-10-10"),
    );
    let claim_chi = claims::create_claim(
        &books.db,
        &request("chi-claim", "h"),
        &NewClaim {
            chart_id: &chart_chi,
            coverage_id: "01JA0000000000000000000765",
            procedure_ids: &[&proc_chi],
        },
    )
    .unwrap();
    claims::submit_claim_paper(&books.db, &request("chi-sub", "h"), &claim_chi).unwrap();

    books.db.set_clock(Clock::Fixed(denver_noon(2026, 10, 22)));
    claims::post_eob(
        &books.db,
        &request("paid-eob", "h"),
        &NewEob {
            claim_id: &claim_paid,
            office_id: PRAKARI_OFFICE,
            payment: EobPayment::NewReceipt(InsurerPaymentMethod::Check),
            lines: &[EobLine {
                procedure_id: &proc_paid,
                allowed_cents: 100_000,
                write_off_cents: 20_000,
                insurer_cents: 50_000,
                patient_cents: 50_000,
                open_cents: 0,
                reason_codes: &[],
            }],
        },
    )
    .unwrap();
    claims::deny_claim(
        &books.db,
        &request("den-eob", "h"),
        &claim_denied,
        "CO-16",
        "Missing documentation",
        date("2026-12-01"),
    )
    .unwrap();

    books.db.set_clock(Clock::Fixed(denver_noon(2026, 10, 31)));

    let all_reader = Reader {
        user_id: PRAKARI_ACTOR,
    };
    let all_month = catalog::run_report(
        &books.db,
        &all_reader,
        "month_close",
        &october_request(None, None),
    )
    .unwrap();
    let all_aging = catalog::run_report(
        &books.db,
        &all_reader,
        "ar_aging",
        &ReportRequest::default(),
    )
    .unwrap();

    assert_eq!(
        row_named(&all_month, "claims_submitted")[1],
        Cell::Number(4)
    );
    assert_eq!(
        row_named(&all_month, "claims_submitted")[2],
        Cell::Number(480_000)
    );
    assert_eq!(row_named(&all_month, "claims_paid")[1], Cell::Number(1));
    assert_eq!(
        row_named(&all_month, "claims_paid")[2],
        Cell::Number(50_000)
    );
    assert_eq!(row_named(&all_month, "claims_denied")[1], Cell::Number(1));
    assert_eq!(
        row_named(&all_month, "claims_denied")[2],
        Cell::Number(120_000)
    );
    assert_eq!(
        row_named(&all_month, "claims_outstanding")[1],
        Cell::Number(4)
    );
    assert_eq!(
        row_named(&all_month, "claims_outstanding")[2],
        Cell::Number(200_000)
    );
    assert_eq!(
        row_named(&all_month, "insurance_ar")[2],
        all_aging.totals.as_ref().unwrap()[2]
    );
    assert_eq!(
        row_named(&all_month, "insurance_ar")[2],
        Cell::Number(250_000)
    );

    let denver_reader = Reader {
        user_id: DENVER_FIN_USER,
    };
    let denver_month = catalog::run_report(
        &books.db,
        &denver_reader,
        "month_close",
        &october_request(None, None),
    )
    .unwrap();
    let denver_aging = catalog::run_report(
        &books.db,
        &denver_reader,
        "ar_aging",
        &ReportRequest::default(),
    )
    .unwrap();
    assert_eq!(
        row_named(&denver_month, "claims_submitted")[1],
        Cell::Number(3)
    );
    assert_eq!(
        row_named(&denver_month, "claims_outstanding")[1],
        Cell::Number(3)
    );
    assert_eq!(
        row_named(&denver_month, "claims_outstanding")[2],
        Cell::Number(150_000)
    );
    assert_eq!(
        row_named(&denver_month, "insurance_ar")[2],
        denver_aging.totals.as_ref().unwrap()[2]
    );
    assert_eq!(
        row_named(&denver_month, "insurance_ar")[2],
        Cell::Number(200_000)
    );
}

#[test]
fn month_close_statements_requires_closed_period_then_lists_guarantors_as_of_month_end_and_audits_all_family_members()
 {
    let mut books = books();
    books.db.set_clock(Clock::Fixed(denver_noon(2026, 10, 18)));
    insert_code(&books.db, "code-oct", "D1110");
    insert_code(&books.db, "code-nov", "D2740");
    insert_fee(&books.db, PRACTICE_SCHEDULE, "code-oct", Some(18_500));
    insert_fee(&books.db, PRACTICE_SCHEDULE, "code-nov", Some(75_000));

    create_role(
        &books.db,
        CLOSER_ROLE,
        "Closer",
        &[Permission::MoneyClosePeriod],
    );
    insert_user(&books.db, CLOSER_USER, "Maren Vance");
    assign_role(&books.db, CLOSER_USER, CLOSER_ROLE, None);

    let (guarantor_patient, guarantor_person) = new_patient(&books.db, "fam-a", "Elena", "Morales");
    let guarantor_chart = office_chart(&books.db, &guarantor_patient);
    let (child_patient, _) = new_patient(&books.db, "fam-c", "Leo", "Morales");
    set_responsible(
        &books.db,
        "fam-c-resp",
        &child_patient,
        &guarantor_person,
        "2026-10-01",
    );
    let child_chart = office_chart(&books.db, &child_patient);
    let (nov_dependent_patient, _) = new_patient(&books.db, "fam-n", "Sofia", "Morales");
    set_responsible(
        &books.db,
        "fam-n-resp",
        &nov_dependent_patient,
        &guarantor_person,
        "2026-10-01",
    );
    let nov_dependent_chart = office_chart(&books.db, &nov_dependent_patient);
    let (nov_only_patient, _) = new_patient(&books.db, "nov-only", "Tomas", "Vega");
    let nov_only_chart = office_chart(&books.db, &nov_only_patient);

    complete_and_charge_at(
        &books,
        "oct-g",
        &guarantor_chart,
        PRAKARI_OFFICE,
        "code-oct",
        date("2026-10-18"),
    );
    let child_oct_proc = complete_and_charge_at(
        &books,
        "oct-c",
        &child_chart,
        PRAKARI_OFFICE,
        "code-oct",
        date("2026-10-18"),
    );

    let reader = Reader {
        user_id: PRAKARI_ACTOR,
    };
    let unclosed_summary = catalog::run_report(
        &books.db,
        &reader,
        "month_close",
        &october_request(None, None),
    )
    .unwrap();
    assert_eq!(
        row_named(&unclosed_summary, "period_status")[3],
        Cell::Text("Not closed through 2026-10-31".to_string())
    );

    let unclosed_statements = catalog::run_report(
        &books.db,
        &reader,
        "month_close",
        &october_request(None, Some("statements")),
    )
    .unwrap();
    assert!(unclosed_statements.rows.is_empty());
    assert_eq!(unclosed_statements.definitions[0].term, "Period not closed");

    books.db.set_clock(Clock::Fixed(denver_noon(2026, 11, 2)));
    journal::close_period(
        &books.db,
        &request_by(CLOSER_USER, "close-oct", "h"),
        PRAKARI_PRACTICE,
        date("2026-10-31"),
    )
    .unwrap();

    books.db.set_clock(Clock::Fixed(denver_noon(2026, 11, 5)));
    let pay_child_oct = [NewAllocation {
        procedure_id: &child_oct_proc,
        amount_cents: 18_500,
    }];
    receipts::take_payment(
        &books.db,
        &request("nov-pay-child-oct", "h"),
        &NewPayment {
            patient_id: &child_patient,
            tender: Tender::Card,
            source: None,
            amount_cents: 18_500,
            allocations: Some(&pay_child_oct),
        },
    )
    .unwrap();
    complete_and_charge_at(
        &books,
        "nov-g",
        &guarantor_chart,
        PRAKARI_OFFICE,
        "code-nov",
        date("2026-11-05"),
    );
    complete_and_charge_at(
        &books,
        "nov-dep",
        &nov_dependent_chart,
        PRAKARI_OFFICE,
        "code-nov",
        date("2026-11-05"),
    );
    complete_and_charge_at(
        &books,
        "nov-only-chg",
        &nov_only_chart,
        PRAKARI_OFFICE,
        "code-nov",
        date("2026-11-05"),
    );

    let closed_summary = catalog::run_report(
        &books.db,
        &reader,
        "month_close",
        &october_request(None, None),
    )
    .unwrap();
    assert_eq!(
        row_named(&closed_summary, "period_status")[3],
        Cell::Text("Closed through 2026-10-31 by Maren Vance".to_string())
    );

    let closed_statements = catalog::run_report(
        &books.db,
        &reader,
        "month_close",
        &october_request(None, Some("statements")),
    )
    .unwrap();
    assert_eq!(closed_statements.rows.len(), 1);
    assert_eq!(closed_statements.rows[0].key, guarantor_patient);
    assert_eq!(
        closed_statements.rows[0].patient_id,
        Some(guarantor_patient.clone())
    );
    assert_eq!(closed_statements.rows[0].cells[1], Cell::Number(37_000));
    assert_eq!(
        closed_statements.totals,
        Some(vec![Cell::Empty, Cell::Number(37_000), Cell::Empty])
    );

    let statement = receipts::family_statement(
        &books.db,
        &reader,
        &guarantor_patient,
        Some(date("2026-10-31")),
    )
    .unwrap();
    assert_eq!(statement.total_patient_due_cents, 37_000);

    for (patient_id, expected_count) in [
        (&guarantor_patient, 1),
        (&child_patient, 1),
        (&nov_dependent_patient, 0),
    ] {
        let audited: i64 = books
            .db
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM audit_event \
                 WHERE action = 'month_close' AND outcome = 'success' AND patient_id = ?1",
                [patient_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            audited, expected_count,
            "unexpected month_close audit count for {patient_id}"
        );
    }
}

#[test]
fn month_close_is_off_index_and_gated_on_report_financial() {
    let books = books();
    create_role(
        &books.db,
        PROD_ROLE,
        "Production only",
        &[Permission::ReportProduction],
    );
    insert_user(&books.db, PROD_ONLY_USER, "Prod Only");
    assign_role(&books.db, PROD_ONLY_USER, PROD_ROLE, None);

    let allowed_reader = Reader {
        user_id: PRAKARI_ACTOR,
    };
    let index = catalog::index(&books.db, &allowed_reader).unwrap();
    assert!(!index.iter().any(|def| def.name == "month_close"));
    assert!(
        catalog::DAY_END_REPORTS
            .iter()
            .any(|def| def.name == "month_close" && def.key == 'm')
    );

    let denied = catalog::run_report(
        &books.db,
        &Reader {
            user_id: PROD_ONLY_USER,
        },
        "month_close",
        &ReportRequest::default(),
    );
    assert!(matches!(denied, Err(ReportError::NotFound)));
    let denied_rows: i64 = books
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event \
             WHERE user_id = ?1 AND action = 'month_close' AND outcome = 'denied'",
            [PROD_ONLY_USER],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(denied_rows, 1);
}
