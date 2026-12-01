use crate::common::*;
use chrono::{FixedOffset, TimeZone};
use prakari::commands::Reader;
use prakari::db::{Clock, Db};
use prakari::patients::{self, NewPatient, NewPerson};
use prakari::payment_plans::{self, NewPaymentPlan};
use prakari::receipts::{self, NewPayment, Tender};
use prakari::reports::catalog;
use prakari::reports::model::{Cell, Column, ColumnKind, Definition, ReportError, ReportRequest};

const DENVER_VIEWER: &str = "01JA0000000000000000000301";
const CHICAGO_VIEWER: &str = "01JA0000000000000000000302";
const OWNER: &str = "01JA0000000000000000000304";

fn denver_noon(on: &str) -> Clock {
    let day = date(on);
    let offset = FixedOffset::west_opt(7 * 3600).unwrap();
    Clock::Fixed(
        offset
            .from_local_datetime(&day.and_hms_opt(12, 0, 0).unwrap())
            .unwrap(),
    )
}

fn utc_at(on: &str, hour: u32, minute: u32) -> Clock {
    let day = date(on);
    let offset = FixedOffset::east_opt(0).unwrap();
    Clock::Fixed(
        offset
            .from_local_datetime(&day.and_hms_opt(hour, minute, 0).unwrap())
            .unwrap(),
    )
}

fn create_patient(db: &Db, key: &str, first: &str, last: &str, office_id: &str) -> String {
    let person_id = patients::create_person(
        db,
        &request(&format!("{key}-person"), &format!("{key}-person")),
        &NewPerson {
            first_name: first,
            last_name: last,
            birth_date: Some(date("1990-04-12")),
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap();
    patients::create_patient(
        db,
        &request(&format!("{key}-patient"), &format!("{key}-patient")),
        &NewPatient {
            person_id: &person_id,
            practice_id: PRAKARI_PRACTICE,
            home_office_id: office_id,
        },
    )
    .unwrap()
}

fn set_up_plan(db: &Db, key: &str, plan: NewPaymentPlan<'_>) -> String {
    payment_plans::set_up_payment_plan(db, &request(key, key), &plan).unwrap()
}

fn take_payment(db: &Db, key: &str, patient_id: &str, amount_cents: i64) {
    receipts::take_payment(
        db,
        &request(key, key),
        &NewPayment {
            patient_id,
            tender: Tender::Card,
            source: None,
            amount_cents,
            allocations: None,
        },
    )
    .unwrap();
}

#[test]
fn worklist_lists_only_open_plans_with_overdue_unpaid_installments_and_updates_as_payments_post() {
    let mut books = books();
    books.db.set_clock(denver_noon("2026-11-15"));

    let ortho = create_patient(&books.db, "ortho", "Nadia", "Kovacs", PRAKARI_OFFICE);
    let current = create_patient(&books.db, "current", "Devon", "Park", PRAKARI_OFFICE);
    let ended = create_patient(&books.db, "ended", "Tessa", "Bauer", PRAKARI_OFFICE);

    let ortho_plan = set_up_plan(
        &books.db,
        "plan-ortho",
        NewPaymentPlan {
            patient_id: &ortho,
            total_cents: 580_000,
            down_cents: 100_000,
            monthly_cents: 20_000,
            monthly_count: 24,
            first_monthly_on: date("2026-12-15"),
        },
    );
    let _current_plan = set_up_plan(
        &books.db,
        "plan-current",
        NewPaymentPlan {
            patient_id: &current,
            total_cents: 120_000,
            down_cents: 20_000,
            monthly_cents: 20_000,
            monthly_count: 5,
            first_monthly_on: date("2026-12-15"),
        },
    );
    let ended_plan = set_up_plan(
        &books.db,
        "plan-ended",
        NewPaymentPlan {
            patient_id: &ended,
            total_cents: 60_000,
            down_cents: 0,
            monthly_cents: 20_000,
            monthly_count: 3,
            first_monthly_on: date("2026-12-01"),
        },
    );

    take_payment(&books.db, "pay-ortho-down", &ortho, 100_000);
    take_payment(&books.db, "pay-current-down", &current, 20_000);

    books.db.set_clock(denver_noon("2026-12-15"));
    let on_due_day = catalog::run_report(
        &books.db,
        &READER,
        "payment_plans",
        &ReportRequest::default(),
    )
    .unwrap();
    assert_eq!(on_due_day.rows.len(), 1);
    assert_eq!(on_due_day.rows[0].key, ended_plan);

    payment_plans::end_payment_plan(
        &books.db,
        &request("end-ended", "end-ended"),
        &ended_plan,
        "Transferred to another arrangement",
    )
    .unwrap();

    take_payment(&books.db, "pay-current-1", &current, 20_000);
    take_payment(&books.db, "pay-ortho-partial", &ortho, 5_000);

    books.db.set_clock(denver_noon("2026-12-16"));
    let report = catalog::run_report(
        &books.db,
        &READER,
        "payment_plans",
        &ReportRequest::default(),
    )
    .unwrap();
    assert_eq!(report.name, "payment_plans");
    assert_eq!(report.title, "Payment plans");
    assert_eq!(report.period, None);
    assert_eq!(
        report.columns,
        vec![
            Column {
                key: "patient".into(),
                label: "Patient".into(),
                kind: ColumnKind::Text,
                basis: None,
                phi: true,
            },
            Column {
                key: "missed_amount".into(),
                label: "Missed".into(),
                kind: ColumnKind::Money,
                basis: Some("overdue payment plan installments".into()),
                phi: false,
            },
            Column {
                key: "missed_count".into(),
                label: "Missed count".into(),
                kind: ColumnKind::Count,
                basis: None,
                phi: false,
            },
            Column {
                key: "earliest_missed".into(),
                label: "Earliest missed".into(),
                kind: ColumnKind::Date,
                basis: None,
                phi: false,
            },
            Column {
                key: "balance".into(),
                label: "Plan balance".into(),
                kind: ColumnKind::Money,
                basis: Some("remaining payment plan balance".into()),
                phi: false,
            },
            Column {
                key: "total".into(),
                label: "Plan total".into(),
                kind: ColumnKind::Money,
                basis: Some("payment plan total".into()),
                phi: false,
            },
        ]
    );
    assert_eq!(report.rows.len(), 1);
    assert_eq!(report.rows[0].key, ortho_plan);
    assert_eq!(report.rows[0].patient_id.as_deref(), Some(ortho.as_str()));
    assert_eq!(
        report.rows[0].cells,
        vec![
            Cell::Text("Kovacs, Nadia".into()),
            Cell::Number(15_000),
            Cell::Number(1),
            Cell::Text("2026-12-15".into()),
            Cell::Number(475_000),
            Cell::Number(580_000),
        ]
    );
    assert_eq!(
        report.totals,
        Some(vec![
            Cell::Empty,
            Cell::Number(15_000),
            Cell::Number(1),
            Cell::Empty,
            Cell::Number(475_000),
            Cell::Number(580_000),
        ])
    );
    assert_eq!(
        report.definitions,
        vec![
            Definition {
                term: "Missed".into(),
                text: "Unpaid portion of open payment plan installments whose due date is before today at the patient's home office.".into(),
            },
            Definition {
                term: "Missed count".into(),
                text: "Number of overdue unpaid installments on the open payment plan.".into(),
            },
            Definition {
                term: "Plan balance".into(),
                text: "Payment plan total less standing patient receipts since the plan started, capped at the plan total.".into(),
            },
        ]
    );

    take_payment(&books.db, "pay-ortho-catch-up", &ortho, 15_000);
    let cleared = catalog::run_report(
        &books.db,
        &READER,
        "payment_plans",
        &ReportRequest::default(),
    )
    .unwrap();
    assert!(cleared.rows.is_empty());
    assert_eq!(
        cleared.totals,
        Some(vec![
            Cell::Empty,
            Cell::Number(0),
            Cell::Number(0),
            Cell::Empty,
            Cell::Number(0),
            Cell::Number(0),
        ])
    );
}

#[test]
fn worklist_scopes_by_held_offices_optional_office_filter_and_office_building_day() {
    let mut books = books();
    insert_prakari_chicago_office(&books.db);
    insert_user(&books.db, DENVER_VIEWER, "Denver Viewer");
    assign_template(&books.db, DENVER_VIEWER, "fd", Some(PRAKARI_OFFICE));
    insert_user(&books.db, CHICAGO_VIEWER, "Chicago Viewer");
    assign_template(
        &books.db,
        CHICAGO_VIEWER,
        "fd",
        Some(PRAKARI_CHICAGO_OFFICE),
    );

    books.db.set_clock(utc_at("2026-11-10", 18, 0));
    let denver_patient = create_patient(&books.db, "den", "Clara", "Ortiz", PRAKARI_OFFICE);
    let chicago_patient = create_patient(
        &books.db,
        "chi",
        "Hector",
        "Morales",
        PRAKARI_CHICAGO_OFFICE,
    );

    let denver_plan = set_up_plan(
        &books.db,
        "plan-den",
        NewPaymentPlan {
            patient_id: &denver_patient,
            total_cents: 60_000,
            down_cents: 0,
            monthly_cents: 20_000,
            monthly_count: 3,
            first_monthly_on: date("2026-11-15"),
        },
    );
    let chicago_plan = set_up_plan(
        &books.db,
        "plan-chi",
        NewPaymentPlan {
            patient_id: &chicago_patient,
            total_cents: 75_000,
            down_cents: 0,
            monthly_cents: 25_000,
            monthly_count: 3,
            first_monthly_on: date("2026-11-15"),
        },
    );

    books.db.set_clock(utc_at("2026-11-16", 6, 30));
    let tz_split = catalog::run_report(
        &books.db,
        &READER,
        "payment_plans",
        &ReportRequest::default(),
    )
    .unwrap();
    let split_keys: Vec<&str> = tz_split.rows.iter().map(|row| row.key.as_str()).collect();
    assert_eq!(split_keys, vec![chicago_plan.as_str()]);

    books.db.set_clock(utc_at("2026-11-16", 18, 0));
    let denver_only = catalog::run_report(
        &books.db,
        &Reader {
            user_id: DENVER_VIEWER,
        },
        "payment_plans",
        &ReportRequest::default(),
    )
    .unwrap();
    assert_eq!(
        denver_only
            .rows
            .iter()
            .map(|row| row.key.as_str())
            .collect::<Vec<_>>(),
        vec![denver_plan.as_str()]
    );

    let chicago_only = catalog::run_report(
        &books.db,
        &Reader {
            user_id: CHICAGO_VIEWER,
        },
        "payment_plans",
        &ReportRequest::default(),
    )
    .unwrap();
    assert_eq!(
        chicago_only
            .rows
            .iter()
            .map(|row| row.key.as_str())
            .collect::<Vec<_>>(),
        vec![chicago_plan.as_str()]
    );

    let filtered = catalog::run_report(
        &books.db,
        &READER,
        "payment_plans",
        &ReportRequest {
            office_id: Some(PRAKARI_OFFICE.to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert_eq!(
        filtered
            .rows
            .iter()
            .map(|row| row.key.as_str())
            .collect::<Vec<_>>(),
        vec![denver_plan.as_str()]
    );

    let all_offices = catalog::run_report(
        &books.db,
        &READER,
        "payment_plans",
        &ReportRequest::default(),
    )
    .unwrap();
    assert_eq!(all_offices.rows.len(), 2);
    assert_eq!(
        all_offices.totals,
        Some(vec![
            Cell::Empty,
            Cell::Number(45_000),
            Cell::Number(2),
            Cell::Empty,
            Cell::Number(135_000),
            Cell::Number(135_000),
        ])
    );

    let bad_drill = catalog::run_report(
        &books.db,
        &READER,
        "payment_plans",
        &ReportRequest {
            drill: Some("any".into()),
            ..ReportRequest::default()
        },
    );
    assert!(matches!(bad_drill, Err(ReportError::Invalid("drill"))));

    let bad_filter = catalog::run_report(
        &books.db,
        &READER,
        "payment_plans",
        &ReportRequest {
            carrier_id: Some("c1".into()),
            ..ReportRequest::default()
        },
    );
    assert!(matches!(
        bad_filter,
        Err(ReportError::Invalid("carrier_id"))
    ));

    let without_phi = catalog::export_report(
        &books.db,
        &Reader {
            user_id: DENVER_VIEWER,
        },
        "payment_plans",
        &ReportRequest::default(),
    )
    .unwrap();
    assert!(!without_phi.phi);
    assert_eq!(
        without_phi.columns,
        vec![
            "Missed",
            "Missed count",
            "Earliest missed",
            "Plan balance",
            "Plan total",
        ]
    );

    insert_user_with_template(&books.db, OWNER, "Owner", "own");
    let with_phi = catalog::export_report(
        &books.db,
        &Reader { user_id: OWNER },
        "payment_plans",
        &ReportRequest::default(),
    )
    .unwrap();
    assert!(with_phi.phi);
    assert_eq!(
        with_phi.columns,
        vec![
            "Patient",
            "Missed",
            "Missed count",
            "Earliest missed",
            "Plan balance",
            "Plan total",
        ]
    );
}
