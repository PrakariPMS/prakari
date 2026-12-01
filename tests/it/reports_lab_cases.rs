use crate::common::*;
use chrono::{FixedOffset, NaiveDate, TimeZone};
use prakari::commands::Reader;
use prakari::dates::SqlDate;
use prakari::db::Clock;
use prakari::lab_cases::{self, ImpressionMethod, LabCaseAdvance, NewLabCase};
use prakari::labs;
use prakari::patients::{self, NewPatient, NewPerson};
use prakari::permissions::Permission;
use prakari::plans::{PlanTarget, PlanVersion, PlannedItem, save_plan_version};
use prakari::reports::catalog;
use prakari::reports::model::{Cell, Column, ColumnKind, ReportError, ReportRequest, Row};
use rusqlite::params;

const SECOND_DENTIST: &str = "01JA0000000000000000000410";
const SECOND_DENTIST_NAME: &str = "Dr. Samira Patel";
const CHICAGO_READER: &str = "01JA0000000000000000000411";
const DENVER_READER: &str = "01JA0000000000000000000412";
const FINANCIAL_ONLY: &str = "01JA0000000000000000000413";
const SCHEDULE_ROLE: &str = "test-role-lab-cases-schedule";
const FINANCIAL_ROLE: &str = "test-role-lab-cases-financial";
const DENTAL_ARTS: &str = "Dental Arts";
const DENTAL_ARTS_PHONE: &str = "312-555-0142";
const PRECISION_LAB: &str = "Precision Ceramics";
const PRECISION_PHONE: &str = "303-555-0199";

fn noon_on(day: &str) -> Clock {
    let d = date(day);
    Clock::Fixed(
        FixedOffset::east_opt(0)
            .unwrap()
            .from_utc_datetime(&d.and_hms_opt(19, 0, 0).unwrap()),
    )
}

fn set_day(books: &mut Books, day: &str) {
    books.db.set_clock(noon_on(day));
}

fn lab_books() -> Books {
    let books = books();
    execute(
        &books.db,
        "UPDATE provider SET provider_role = 'dentist' WHERE id = ?1",
        [PRAKARI_PROVIDER],
    );
    books
}

fn add_lab(books: &Books, key: &str, name: &str, phone: Option<&str>) -> String {
    labs::set_lab(&books.db, &request(key, key), name, phone, 10).unwrap()
}

fn add_patient_at(
    books: &Books,
    key: &str,
    office_id: &str,
    first: &str,
    last: &str,
) -> (String, String) {
    let person_id = patients::create_person(
        &books.db,
        &request(&format!("{key}-person"), &format!("{key}-person")),
        &NewPerson {
            first_name: first,
            last_name: last,
            birth_date: Some(date("1980-05-10")),
            mobile_phone: Some("3035550100"),
            email: None,
        },
    )
    .unwrap();
    let patient_id = patients::create_patient(
        &books.db,
        &request(&format!("{key}-patient"), &format!("{key}-patient")),
        &NewPatient {
            person_id: &person_id,
            practice_id: PRAKARI_PRACTICE,
            home_office_id: office_id,
        },
    )
    .unwrap();
    let chart_id = office_chart(&books.db, &patient_id);
    (patient_id, chart_id)
}

fn plan_and_send(
    books: &mut Books,
    key: &str,
    chart_id: &str,
    lab_id: &str,
    provider_id: &str,
    sent_day: &str,
    due_day: &str,
) -> String {
    set_day(books, sent_day);
    save_plan_version(
        &books.db,
        &request(&format!("{key}-plan"), &format!("{key}-plan")),
        &PlanVersion {
            plan: PlanTarget::NewPlan { chart_id },
            label: key,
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
    let item_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT item.id FROM treatment_plan_item item \
             JOIN treatment_plan_version version ON version.id = item.version_id \
             JOIN treatment_plan plan ON plan.id = version.plan_id \
             WHERE plan.chart_id = ?1 ORDER BY item.id DESC LIMIT 1",
            [chart_id],
            |row| row.get(0),
        )
        .unwrap();
    lab_cases::send_lab_case(
        &books.db,
        &request(&format!("{key}-send"), &format!("{key}-send")),
        chart_id,
        &NewLabCase {
            plan_item_ids: std::slice::from_ref(&item_id),
            lab_id,
            provider_id,
            material: "Zirconia",
            shade: Some("A2"),
            impression_on: date(sent_day),
            impression_method: ImpressionMethod::Scan,
            due_on: date(due_day),
            appointment_id: None,
        },
    )
    .unwrap();
    books
        .db
        .conn()
        .query_row(
            "SELECT lab_case_id FROM lab_case_item WHERE plan_item_id = ?1",
            [&item_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn record_invoice_row(books: &Books, lab_case_id: &str, cents: i64, invoiced_on: &str) {
    books
        .db
        .conn()
        .execute(
            "UPDATE lab_case SET invoice_cents = ?1, invoice_number = 'INV-1', invoiced_on = ?2 \
             WHERE id = ?3",
            params![cents, SqlDate(date(invoiced_on)), lab_case_id],
        )
        .unwrap();
}

#[test]
fn a_case_shipped_seven_business_days_ago_across_thanksgiving_is_listed_and_one_four_business_days_ago_is_not()
 {
    let mut books = lab_books();
    let lab_id = add_lab(&books, "lab-1", DENTAL_ARTS, Some(DENTAL_ARTS_PHONE));
    labs::set_holiday(
        &books.db,
        &request("thanksgiving", "thanksgiving"),
        date("2026-11-26"),
        "Thanksgiving",
    )
    .unwrap();

    let (pat_seven, chart_seven) =
        add_patient_at(&books, "pat-7", PRAKARI_OFFICE, "Maren", "Seven");
    let case_seven = plan_and_send(
        &mut books,
        "case-7",
        &chart_seven,
        &lab_id,
        PRAKARI_PROVIDER,
        "2026-11-18",
        "2026-12-04",
    );
    set_day(&mut books, "2026-11-20");
    lab_cases::advance_lab_case(
        &books.db,
        &request("ship-7", "ship-7"),
        &chart_seven,
        &case_seven,
        LabCaseAdvance::Shipped,
    )
    .unwrap();

    let (_, chart_four) = add_patient_at(&books, "pat-4", PRAKARI_OFFICE, "Devon", "Four");
    let case_four = plan_and_send(
        &mut books,
        "case-4",
        &chart_four,
        &lab_id,
        PRAKARI_PROVIDER,
        "2026-11-23",
        "2026-12-08",
    );
    set_day(&mut books, "2026-11-25");
    lab_cases::advance_lab_case(
        &books.db,
        &request("ship-4", "ship-4"),
        &chart_four,
        &case_four,
        LabCaseAdvance::Shipped,
    )
    .unwrap();

    let (pat_five, chart_five) = add_patient_at(&books, "pat-5", PRAKARI_OFFICE, "Cora", "Five");
    let case_five = plan_and_send(
        &mut books,
        "case-5",
        &chart_five,
        &lab_id,
        PRAKARI_PROVIDER,
        "2026-11-20",
        "2026-12-07",
    );
    set_day(&mut books, "2026-11-24");
    lab_cases::advance_lab_case(
        &books.db,
        &request("ship-5", "ship-5"),
        &chart_five,
        &case_five,
        LabCaseAdvance::Shipped,
    )
    .unwrap();

    set_day(&mut books, "2026-12-02");
    let before_audit = count(&books.db, "SELECT COUNT(*) FROM audit_event");
    let report =
        catalog::run_report(&books.db, &READER, "lab_cases", &ReportRequest::default()).unwrap();

    assert_eq!(report.name, "lab_cases");
    assert_eq!(report.title, "Lab cases");
    assert_eq!(report.period, None);
    assert_eq!(report.totals, None);
    assert_eq!(
        report.columns,
        vec![
            Column {
                key: "patient".to_string(),
                label: "Patient".to_string(),
                kind: ColumnKind::Text,
                basis: None,
                phi: true,
            },
            Column {
                key: "items".to_string(),
                label: "Items".to_string(),
                kind: ColumnKind::Text,
                basis: None,
                phi: false,
            },
            Column {
                key: "lab".to_string(),
                label: "Lab".to_string(),
                kind: ColumnKind::Text,
                basis: None,
                phi: false,
            },
            Column {
                key: "lab_phone".to_string(),
                label: "Lab phone".to_string(),
                kind: ColumnKind::Text,
                basis: None,
                phi: false,
            },
            Column {
                key: "stage".to_string(),
                label: "Stage".to_string(),
                kind: ColumnKind::Text,
                basis: None,
                phi: false,
            },
            Column {
                key: "since".to_string(),
                label: "Since".to_string(),
                kind: ColumnKind::Date,
                basis: None,
                phi: false,
            },
            Column {
                key: "due".to_string(),
                label: "Due".to_string(),
                kind: ColumnKind::Date,
                basis: None,
                phi: false,
            },
            Column {
                key: "lab_cost".to_string(),
                label: "Lab cost".to_string(),
                kind: ColumnKind::Money,
                basis: None,
                phi: false,
            },
            Column {
                key: "why".to_string(),
                label: "Why".to_string(),
                kind: ColumnKind::Text,
                basis: None,
                phi: false,
            },
        ]
    );
    assert_eq!(
        report.rows,
        vec![
            Row {
                key: case_seven.clone(),
                cells: vec![
                    Cell::Text("Maren Seven".to_string()),
                    Cell::Text("T0002 T0002".to_string()),
                    Cell::Text(DENTAL_ARTS.to_string()),
                    Cell::Text(DENTAL_ARTS_PHONE.to_string()),
                    Cell::Text("Shipped".to_string()),
                    Cell::Text("2026-11-20".to_string()),
                    Cell::Text("2026-12-04".to_string()),
                    Cell::Empty,
                    Cell::Text("No change in 5 business days".to_string()),
                ],
                drill: None,
                patient_id: Some(pat_seven.clone()),
            },
            Row {
                key: case_five.clone(),
                cells: vec![
                    Cell::Text("Cora Five".to_string()),
                    Cell::Text("T0002 T0002".to_string()),
                    Cell::Text(DENTAL_ARTS.to_string()),
                    Cell::Text(DENTAL_ARTS_PHONE.to_string()),
                    Cell::Text("Shipped".to_string()),
                    Cell::Text("2026-11-24".to_string()),
                    Cell::Text("2026-12-07".to_string()),
                    Cell::Empty,
                    Cell::Text("No change in 5 business days".to_string()),
                ],
                drill: None,
                patient_id: Some(pat_five.clone()),
            },
        ]
    );
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM audit_event"),
        before_audit + 3
    );
    let audited_rows: Vec<(String, String, Option<String>)> = books
        .db
        .conn()
        .prepare(
            "SELECT target_table, target_id, patient_id FROM audit_event \
             WHERE action = 'lab_cases' AND target_table = 'lab_case' ORDER BY position",
        )
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(
        audited_rows,
        vec![
            ("lab_case".to_string(), case_seven.clone(), Some(pat_seven)),
            ("lab_case".to_string(), case_five.clone(), Some(pat_five)),
        ]
    );

    labs::remove_holiday(
        &books.db,
        &request("remove-thanksgiving", "remove-thanksgiving"),
        date("2026-11-26"),
    )
    .unwrap();
    let without_holiday =
        catalog::run_report(&books.db, &READER, "lab_cases", &ReportRequest::default()).unwrap();
    let keys: Vec<&str> = without_holiday
        .rows
        .iter()
        .map(|row| row.key.as_str())
        .collect();
    assert_eq!(
        keys,
        vec![case_seven.as_str(), case_five.as_str(), case_four.as_str()]
    );
}

#[test]
fn sent_31_days_ago_without_invoice_is_listed_30_is_not() {
    let mut books = lab_books();
    let lab_id = add_lab(&books, "lab-1", DENTAL_ARTS, Some(DENTAL_ARTS_PHONE));

    let (pat_31, chart_31) = add_patient_at(&books, "pat-31", PRAKARI_OFFICE, "Elena", "Thirtyone");
    let case_31 = plan_and_send(
        &mut books,
        "case-31",
        &chart_31,
        &lab_id,
        PRAKARI_PROVIDER,
        "2026-10-30",
        "2026-11-13",
    );
    set_day(&mut books, "2026-11-10");
    lab_cases::receive_lab_case(
        &books.db,
        &request("recv-31", "recv-31"),
        &chart_31,
        &case_31,
    )
    .unwrap();

    let (_, chart_30) = add_patient_at(&books, "pat-30", PRAKARI_OFFICE, "Omar", "Thirty");
    let case_30 = plan_and_send(
        &mut books,
        "case-30",
        &chart_30,
        &lab_id,
        PRAKARI_PROVIDER,
        "2026-10-31",
        "2026-11-14",
    );
    set_day(&mut books, "2026-11-10");
    lab_cases::receive_lab_case(
        &books.db,
        &request("recv-30", "recv-30"),
        &chart_30,
        &case_30,
    )
    .unwrap();

    let (_, chart_invoiced) =
        add_patient_at(&books, "pat-inv", PRAKARI_OFFICE, "Nadia", "Invoiced");
    let case_invoiced = plan_and_send(
        &mut books,
        "case-inv",
        &chart_invoiced,
        &lab_id,
        PRAKARI_PROVIDER,
        "2026-10-25",
        "2026-11-08",
    );
    set_day(&mut books, "2026-11-05");
    lab_cases::receive_lab_case(
        &books.db,
        &request("recv-inv", "recv-inv"),
        &chart_invoiced,
        &case_invoiced,
    )
    .unwrap();
    record_invoice_row(&books, &case_invoiced, 45_000, "2026-11-06");

    let (pat_both, chart_both) =
        add_patient_at(&books, "pat-both", PRAKARI_OFFICE, "Tessa", "Both");
    let case_both = plan_and_send(
        &mut books,
        "case-both",
        &chart_both,
        &lab_id,
        PRAKARI_PROVIDER,
        "2026-10-28",
        "2026-11-11",
    );

    set_day(&mut books, "2026-11-30");
    let report =
        catalog::run_report(&books.db, &READER, "lab_cases", &ReportRequest::default()).unwrap();

    assert_eq!(
        report.rows,
        vec![
            Row {
                key: case_both,
                cells: vec![
                    Cell::Text("Tessa Both".to_string()),
                    Cell::Text("T0002 T0002".to_string()),
                    Cell::Text(DENTAL_ARTS.to_string()),
                    Cell::Text(DENTAL_ARTS_PHONE.to_string()),
                    Cell::Text("Sent".to_string()),
                    Cell::Text("2026-10-28".to_string()),
                    Cell::Text("2026-11-11".to_string()),
                    Cell::Empty,
                    Cell::Text(
                        "No change in 5 business days; No invoice 30 days after sending"
                            .to_string()
                    ),
                ],
                drill: None,
                patient_id: Some(pat_both),
            },
            Row {
                key: case_31,
                cells: vec![
                    Cell::Text("Elena Thirtyone".to_string()),
                    Cell::Text("T0002 T0002".to_string()),
                    Cell::Text(DENTAL_ARTS.to_string()),
                    Cell::Text(DENTAL_ARTS_PHONE.to_string()),
                    Cell::Text("Received".to_string()),
                    Cell::Text("2026-11-10".to_string()),
                    Cell::Text("2026-11-13".to_string()),
                    Cell::Empty,
                    Cell::Text("No invoice 30 days after sending".to_string()),
                ],
                drill: None,
                patient_id: Some(pat_31),
            },
        ]
    );
}

#[test]
fn by_lab_sums_780_and_420_invoiced_in_november() {
    let mut books = lab_books();
    execute(
        &books.db,
        "INSERT INTO provider (id, practice_id, name, provider_role) \
         VALUES (?1, ?2, ?3, 'dentist')",
        [SECOND_DENTIST, PRAKARI_PRACTICE, SECOND_DENTIST_NAME],
    );
    let dental_arts = add_lab(&books, "lab-da", DENTAL_ARTS, Some(DENTAL_ARTS_PHONE));
    let precision = add_lab(&books, "lab-pc", PRECISION_LAB, Some(PRECISION_PHONE));

    let (_, c1) = add_patient_at(&books, "p1", PRAKARI_OFFICE, "Aria", "One");
    let k1 = plan_and_send(
        &mut books,
        "k1",
        &c1,
        &dental_arts,
        PRAKARI_PROVIDER,
        "2026-10-25",
        "2026-11-08",
    );
    record_invoice_row(&books, &k1, 78_000, "2026-11-05");

    let (_, c2) = add_patient_at(&books, "p2", PRAKARI_OFFICE, "Bram", "Two");
    let k2 = plan_and_send(
        &mut books,
        "k2",
        &c2,
        &dental_arts,
        SECOND_DENTIST,
        "2026-11-01",
        "2026-11-15",
    );
    record_invoice_row(&books, &k2, 42_000, "2026-11-20");

    let (_, c3) = add_patient_at(&books, "p3", PRAKARI_OFFICE, "Cleo", "Three");
    let k3 = plan_and_send(
        &mut books,
        "k3",
        &c3,
        &precision,
        PRAKARI_PROVIDER,
        "2026-11-02",
        "2026-11-16",
    );
    record_invoice_row(&books, &k3, 31_000, "2026-11-12");

    let (_, c4) = add_patient_at(&books, "p4", PRAKARI_OFFICE, "Dax", "Four");
    let k4 = plan_and_send(
        &mut books,
        "k4",
        &c4,
        &dental_arts,
        PRAKARI_PROVIDER,
        "2026-10-10",
        "2026-10-24",
    );
    record_invoice_row(&books, &k4, 50_000, "2026-10-31");

    let (_, c5) = add_patient_at(&books, "p5", PRAKARI_OFFICE, "Elin", "Five");
    let _k5 = plan_and_send(
        &mut books,
        "k5",
        &c5,
        &dental_arts,
        PRAKARI_PROVIDER,
        "2026-11-18",
        "2026-12-02",
    );

    set_day(&mut books, "2026-11-25");

    let by_lab = catalog::run_report(
        &books.db,
        &READER,
        "lab_cases",
        &ReportRequest {
            group_by: Some("lab".to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert_eq!(
        by_lab.period.as_ref().map(|p| (p.from, p.to)),
        Some((
            NaiveDate::from_ymd_opt(2026, 11, 1).unwrap(),
            NaiveDate::from_ymd_opt(2026, 11, 30).unwrap(),
        ))
    );
    assert_eq!(
        by_lab.rows,
        vec![
            Row {
                key: dental_arts.clone(),
                cells: vec![
                    Cell::Text(DENTAL_ARTS.to_string()),
                    Cell::Number(2),
                    Cell::Number(120_000),
                ],
                drill: None,
                patient_id: None,
            },
            Row {
                key: precision.clone(),
                cells: vec![
                    Cell::Text(PRECISION_LAB.to_string()),
                    Cell::Number(1),
                    Cell::Number(31_000),
                ],
                drill: None,
                patient_id: None,
            },
        ]
    );
    assert_eq!(
        by_lab.totals,
        Some(vec![Cell::Empty, Cell::Number(3), Cell::Number(151_000)])
    );

    let by_dentist = catalog::run_report(
        &books.db,
        &READER,
        "lab_cases",
        &ReportRequest {
            group_by: Some("dentist".to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert_eq!(
        by_dentist.rows,
        vec![
            Row {
                key: PRAKARI_PROVIDER.to_string(),
                cells: vec![
                    Cell::Text("Dr. Grace".to_string()),
                    Cell::Number(2),
                    Cell::Number(109_000),
                ],
                drill: None,
                patient_id: None,
            },
            Row {
                key: SECOND_DENTIST.to_string(),
                cells: vec![
                    Cell::Text(SECOND_DENTIST_NAME.to_string()),
                    Cell::Number(1),
                    Cell::Number(42_000),
                ],
                drill: None,
                patient_id: None,
            },
        ]
    );
    assert_eq!(
        by_dentist.totals,
        Some(vec![Cell::Empty, Cell::Number(3), Cell::Number(151_000)])
    );

    let by_month = catalog::run_report(
        &books.db,
        &READER,
        "lab_cases",
        &ReportRequest {
            group_by: Some("month".to_string()),
            from: Some(date("2026-10-01")),
            to: Some(date("2026-11-30")),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert_eq!(
        by_month.rows,
        vec![
            Row {
                key: "2026-10".to_string(),
                cells: vec![
                    Cell::Text("2026-10".to_string()),
                    Cell::Number(1),
                    Cell::Number(50_000),
                ],
                drill: None,
                patient_id: None,
            },
            Row {
                key: "2026-11".to_string(),
                cells: vec![
                    Cell::Text("2026-11".to_string()),
                    Cell::Number(3),
                    Cell::Number(151_000),
                ],
                drill: None,
                patient_id: None,
            },
        ]
    );
    assert_eq!(
        by_month.totals,
        Some(vec![Cell::Empty, Cell::Number(4), Cell::Number(201_000)])
    );
}

#[test]
fn lab_cases_scopes_to_held_offices_and_audits_denial_without_schedule_view() {
    let mut books = lab_books();
    insert_prakari_chicago_office(&books.db);
    create_role(
        &books.db,
        SCHEDULE_ROLE,
        "Schedule only",
        &[Permission::ScheduleView],
    );
    create_role(
        &books.db,
        FINANCIAL_ROLE,
        "Financial only",
        &[Permission::ReportFinancial],
    );
    insert_user(&books.db, DENVER_READER, "Denver Reader");
    assign_role(
        &books.db,
        DENVER_READER,
        SCHEDULE_ROLE,
        Some(PRAKARI_OFFICE),
    );
    insert_user(&books.db, CHICAGO_READER, "Chicago Reader");
    assign_role(
        &books.db,
        CHICAGO_READER,
        SCHEDULE_ROLE,
        Some(PRAKARI_CHICAGO_OFFICE),
    );
    insert_user(&books.db, FINANCIAL_ONLY, "Financial Reader");
    assign_role(&books.db, FINANCIAL_ONLY, FINANCIAL_ROLE, None);

    let lab_id = add_lab(&books, "lab-scope", DENTAL_ARTS, Some(DENTAL_ARTS_PHONE));
    let (_, denver_chart) = add_patient_at(&books, "p-den", PRAKARI_OFFICE, "Dina", "Denver");
    let denver_case = plan_and_send(
        &mut books,
        "k-den",
        &denver_chart,
        &lab_id,
        PRAKARI_PROVIDER,
        "2026-11-02",
        "2026-11-16",
    );
    record_invoice_row(&books, &denver_case, 60_000, "2026-11-18");

    let (_, chicago_chart) =
        add_patient_at(&books, "p-chi", PRAKARI_CHICAGO_OFFICE, "Carl", "Chicago");
    let chicago_case = plan_and_send(
        &mut books,
        "k-chi",
        &chicago_chart,
        &lab_id,
        PRAKARI_PROVIDER,
        "2026-11-02",
        "2026-11-16",
    );
    record_invoice_row(&books, &chicago_case, 95_000, "2026-11-18");

    set_day(&mut books, "2026-11-20");

    let denver = Reader {
        user_id: DENVER_READER,
    };
    let denver_list =
        catalog::run_report(&books.db, &denver, "lab_cases", &ReportRequest::default()).unwrap();
    assert_eq!(
        denver_list
            .rows
            .iter()
            .map(|row| row.key.as_str())
            .collect::<Vec<_>>(),
        vec![denver_case.as_str()]
    );
    let denver_grouped = catalog::run_report(
        &books.db,
        &denver,
        "lab_cases",
        &ReportRequest {
            group_by: Some("lab".to_string()),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    assert_eq!(
        denver_grouped.totals,
        Some(vec![Cell::Empty, Cell::Number(1), Cell::Number(60_000)])
    );

    let chicago = Reader {
        user_id: CHICAGO_READER,
    };
    let chicago_list =
        catalog::run_report(&books.db, &chicago, "lab_cases", &ReportRequest::default()).unwrap();
    assert_eq!(
        chicago_list
            .rows
            .iter()
            .map(|row| row.key.as_str())
            .collect::<Vec<_>>(),
        vec![chicago_case.as_str()]
    );

    let denied = Reader {
        user_id: FINANCIAL_ONLY,
    };
    assert!(
        !catalog::index(&books.db, &denied)
            .unwrap()
            .iter()
            .any(|def| def.name == "lab_cases")
    );
    let before = count(&books.db, "SELECT COUNT(*) FROM audit_event");
    let outcome = catalog::run_report(&books.db, &denied, "lab_cases", &ReportRequest::default());
    assert!(matches!(outcome, Err(ReportError::NotFound)));
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM audit_event"),
        before + 1
    );
    let audit: (String, Option<String>, String) = books
        .db
        .conn()
        .query_row(
            "SELECT action, permission, outcome FROM audit_event ORDER BY position DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        audit,
        (
            "lab_cases".to_string(),
            Some("schedule.view".to_string()),
            "denied".to_string(),
        )
    );
}
