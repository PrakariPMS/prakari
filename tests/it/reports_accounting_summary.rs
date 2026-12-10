use crate::common::*;
use chrono::{FixedOffset, TimeZone};
use prakari::charges;
use prakari::clinical::{self, CompletedProcedure};
use prakari::commands::Reader;
use prakari::db::Clock;
use prakari::journal;
use prakari::permissions::Permission;
use prakari::receipts::{self, NewAllocation, NewPayment, Tender};
use prakari::reports::catalog;
use prakari::reports::model::{Cell, Report, ReportError, ReportRequest};

const FIN_DENVER_USER: &str = "01JA0000000000000000000810";
const FIN_DENVER_ROLE: &str = "test-role-acc-sum-fin-denver";

fn denver_noon(year: i32, month: u32, day: u32) -> chrono::DateTime<FixedOffset> {
    FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(year, month, day, 12, 0, 0)
        .unwrap()
}

fn row_by_key<'a>(report: &'a Report, key: &str) -> &'a [Cell] {
    &report
        .rows
        .iter()
        .find(|row| row.key == key)
        .unwrap_or_else(|| panic!("missing row {key}"))
        .cells
}

#[test]
fn accounting_summary_balances_double_entry_classifies_basis_tracks_period_close_and_exports_csv() {
    let mut books = books();
    books.db.set_clock(Clock::Fixed(denver_noon(2026, 10, 15)));
    insert_prakari_chicago_office(&books.db);
    insert_prakari_provider_office(
        &books.db,
        PRAKARI_PROVIDER,
        PRAKARI_CHICAGO_OFFICE,
        "2020-01-01",
        None,
    );
    insert_code(&books.db, "code-crown", "D2740");
    insert_fee(&books.db, PRACTICE_SCHEDULE, "code-crown", Some(120_000));

    let proc_id = clinical::complete_procedure(
        &books.db,
        &request("acc-comp", "h"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: "code-crown",
            service_date: date("2026-10-10"),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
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
    charges::post_charge(&books.db, &request("acc-chg", "h"), &proc_id).unwrap();

    let allocs = [NewAllocation {
        procedure_id: &proc_id,
        amount_cents: 50_000,
    }];
    receipts::take_payment(
        &books.db,
        &request("acc-pay", "h"),
        &NewPayment {
            patient_id: &books.patient_id,
            amount_cents: 50_000,
            tender: Tender::Cash,
            source: None,
            allocations: Some(&allocs),
        },
    )
    .unwrap();

    let req = ReportRequest {
        from: Some(date("2026-10-01")),
        to: Some(date("2026-10-31")),
        ..ReportRequest::default()
    };

    let open_report = catalog::run_report(&books.db, &READER, "accounting_summary", &req).unwrap();
    assert!(open_report.rows.len() >= 9);

    // Production row: Accrual, Open, 0 debits, 120_000 credits, -120_000 net activity
    assert_eq!(
        row_by_key(&open_report, "production"),
        &[
            Cell::Text("production".to_string()),
            Cell::Text("production".to_string()),
            Cell::Text("Accrual".to_string()),
            Cell::Text("Open".to_string()),
            Cell::Number(0),
            Cell::Number(120_000),
            Cell::Number(-120_000),
        ]
    );
    // Accounts receivable: debited 120_000, credited 50_000 on allocation, net +70_000
    assert_eq!(
        row_by_key(&open_report, "accounts_receivable"),
        &[
            Cell::Text("accounts_receivable".to_string()),
            Cell::Text("accounts_receivable".to_string()),
            Cell::Text("Balance sheet".to_string()),
            Cell::Text("Open".to_string()),
            Cell::Number(120_000),
            Cell::Number(50_000),
            Cell::Number(70_000),
        ]
    );
    // Fee income row uses Cash basis
    assert_eq!(
        row_by_key(&open_report, "fee_income")[2],
        Cell::Text("Cash".to_string())
    );

    // Double-entry balance in totals: debits == credits, net_activity == 0
    let totals = open_report.totals.as_ref().unwrap();
    assert_eq!(totals[4], totals[5]);
    assert_eq!(totals[6], Cell::Number(0));
    assert_eq!(totals[4], Cell::Number(170_000));

    // Close October and verify period_status becomes Closed
    books.db.set_clock(Clock::Fixed(denver_noon(2026, 11, 2)));
    journal::close_period(
        &books.db,
        &request("acc-close", "h"),
        PRAKARI_PRACTICE,
        date("2026-10-31"),
    )
    .unwrap();
    let closed_report =
        catalog::run_report(&books.db, &READER, "accounting_summary", &req).unwrap();
    assert_eq!(
        row_by_key(&closed_report, "production")[3],
        Cell::Text("Closed".to_string())
    );

    // Location grouping + office scoping for a single-office financial user
    create_role(
        &books.db,
        FIN_DENVER_ROLE,
        "Denver Fin",
        &[Permission::ReportFinancial],
    );
    insert_user(&books.db, FIN_DENVER_USER, "Denver Fin");
    assign_role(
        &books.db,
        FIN_DENVER_USER,
        FIN_DENVER_ROLE,
        Some(PRAKARI_OFFICE),
    );
    let denver_reader = Reader {
        user_id: FIN_DENVER_USER,
    };

    // Complete a charge in Chicago that Denver user must not see
    let (chi_patient, _) = new_patient(&books.db, "chi-p", "Chi", "Patient");
    let chi_chart = office_chart(&books.db, &chi_patient);
    let chi_proc = clinical::complete_procedure(
        &books.db,
        &request("chi-comp", "h"),
        &CompletedProcedure {
            chart_id: &chi_chart,
            procedure_code_id: "code-crown",
            service_date: date("2026-11-01"),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_CHICAGO_OFFICE,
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
    charges::post_charge(&books.db, &request("chi-chg", "h"), &chi_proc).unwrap();

    let by_office_req = ReportRequest {
        from: Some(date("2026-10-01")),
        to: Some(date("2026-11-30")),
        group_by: Some("office".to_string()),
        ..ReportRequest::default()
    };
    let scoped = catalog::run_report(
        &books.db,
        &denver_reader,
        "accounting_summary",
        &by_office_req,
    )
    .unwrap();
    assert!(
        scoped
            .rows
            .iter()
            .all(|row| row.key.starts_with(PRAKARI_OFFICE)),
        "expected only Denver rows, got {:?}",
        scoped.rows
    );
    let scoped_totals = scoped.totals.unwrap();
    assert_eq!(scoped_totals[5], scoped_totals[6]);
    assert_eq!(scoped_totals[7], Cell::Number(0));

    // CSV export
    let csv = catalog::export_report(&books.db, &READER, "accounting_summary", &req).unwrap();
    assert!(!csv.phi);
    assert!(
        csv.csv
            .starts_with("Account,Role,Basis,Period status,Debits,Credits,Net activity\r\n")
    );
    assert!(
        csv.csv
            .contains("production,production,Accrual,Closed,0.00,1200.00,-1200.00\r\n")
    );

    // RBAC refusal when ReportFinancial is absent
    let no_fin_user = "01JA0000000000000000000811";
    create_role(
        &books.db,
        "test-role-acc-sum-prod",
        "Prod Only",
        &[Permission::ReportProduction],
    );
    insert_user(&books.db, no_fin_user, "Prod User");
    assign_role(&books.db, no_fin_user, "test-role-acc-sum-prod", None);
    let denied = catalog::run_report(
        &books.db,
        &Reader {
            user_id: no_fin_user,
        },
        "accounting_summary",
        &req,
    );
    assert!(matches!(denied, Err(ReportError::NotFound)));
}
