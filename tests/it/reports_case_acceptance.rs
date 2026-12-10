use crate::common::*;
use chrono::{Datelike, FixedOffset, TimeZone};
use prakari::clinical::{self, AnatomicalTargetInput, CompletedProcedure};
use prakari::clinical_corrections::{self, ClinicalStream};
use prakari::commands::Reader;
use prakari::db::Clock;
use prakari::local_time::LocalRange;
use prakari::patients::{self, NewPatient, NewPerson};
use prakari::permissions::Permission;
use prakari::plans::{
    self, AppointmentItem, Attachment, ExpectedFigures, PlanTarget, PlanVersion, PlannedItem,
};
use prakari::reports::catalog;
use prakari::reports::model::{
    AppliedFilter, Cell, Column, ColumnKind, Definition, Report, ReportError, ReportRequest, Row,
};
use prakari::schedule::{self, NewAppointment, ResourceSegment};

const REPORT: &str = "case_acceptance";
const MAJOR_CODE: &str = CODE;
const MINOR_CODE: &str = "01JA0000000000000000000701";
const NO_FEE_CODE: &str = "01JA0000000000000000000702";
const EXTRA_A_CODE: &str = "01JA0000000000000000000703";
const EXTRA_C_CODE: &str = "01JA0000000000000000000704";
const PATIENT_A_FIRST_CODE: &str = "01JA0000000000000000000705";
const PATIENT_C_FIRST_CODE: &str = "01JA0000000000000000000706";
const MAJOR_FEE: i64 = 1_800_000;
const MINOR_FEE: i64 = 400_000;
const PATIENT_A_FIRST_FEE: i64 = 1_200_000;
const PATIENT_A_SECOND_FEE: i64 = 600_000;
const PATIENT_C_FIRST_FEE: i64 = 1_000_000;
const PATIENT_C_SECOND_FEE: i64 = 800_000;
const OPERATORY: &str = "01JA0000000000000000000710";
const NORTH_ONLY: &str = "01JA0000000000000000000720";
const FINANCIAL_ONLY: &str = "01JA0000000000000000000721";
const PRESENTED_DOLLAR_BASIS: &str =
    "fees of plan items presented in the period, at the fee in force that day";
const ACCEPTED_DOLLAR_BASIS: &str = "of those, items whose latest decision is accepted";
const SCHEDULED_DOLLAR_BASIS: &str = "of those accepted, items on a booked or completed visit";
const PRESENTED_PATIENT_BASIS: &str = "distinct patients with a plan item presented in the period";
const ACCEPTED_PATIENT_BASIS: &str = "of those, distinct patients with an accepted item";
const SCHEDULED_PATIENT_BASIS: &str =
    "of those accepted, distinct patients with an item on a booked or completed visit";
const RATE_BASIS: &str = "accepted over presented";

fn opened() -> Books {
    let books = books();
    set_practice_fee(&books.db, MAJOR_FEE);
    insert_code(&books.db, MINOR_CODE, "D2740");
    insert_fee(&books.db, PRACTICE_SCHEDULE, MINOR_CODE, Some(MINOR_FEE));
    insert_code(&books.db, NO_FEE_CODE, "D9999");
    insert_code(&books.db, EXTRA_A_CODE, "D2750");
    insert_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        EXTRA_A_CODE,
        Some(PATIENT_A_SECOND_FEE),
    );
    insert_code(&books.db, EXTRA_C_CODE, "D2790");
    insert_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        EXTRA_C_CODE,
        Some(PATIENT_C_SECOND_FEE),
    );
    insert_prakari_operatory(&books.db, OPERATORY, PRAKARI_OFFICE);
    insert_prakari_provider_office(
        &books.db,
        PRAKARI_PROVIDER,
        PRAKARI_OFFICE,
        "2020-01-01",
        None,
    );
    for weekday in 0..7 {
        insert_prakari_availability_rule(
            &books.db,
            &WeeklyRule {
                office_id: PRAKARI_OFFICE,
                provider_id: None,
                operatory_id: Some(OPERATORY),
                weekday,
                start_time: "00:00",
                end_time: "23:00",
                effective_from: "2020-01-01",
                effective_to: None,
            },
        );
        insert_prakari_availability_rule(
            &books.db,
            &WeeklyRule {
                office_id: PRAKARI_OFFICE,
                provider_id: Some(PRAKARI_PROVIDER),
                operatory_id: None,
                weekday,
                start_time: "00:00",
                end_time: "23:00",
                effective_from: "2020-01-01",
                effective_to: None,
            },
        );
    }
    books
}

fn at_noon(books: &mut Books, on: &str) {
    let day = date(on);
    let instant = FixedOffset::west_opt(6 * 3600)
        .unwrap()
        .with_ymd_and_hms(day.year(), day.month(), day.day(), 12, 0, 0)
        .unwrap();
    books.db.set_clock(Clock::Fixed(instant));
}

fn at_evening_next_utc_day(books: &mut Books, on: &str) {
    let reference = local_evening_of_service_date_when_utc_is_already_the_next_day();
    let day = date(on);
    let instant = reference
        .offset()
        .with_ymd_and_hms(day.year(), day.month(), day.day(), 20, 0, 0)
        .unwrap();
    books.db.set_clock(Clock::Fixed(instant));
}

fn tooth(number: &str) -> AnatomicalTargetInput<'_> {
    AnatomicalTargetInput {
        numbering_system: Some("universal"),
        tooth: Some(number),
        surfaces: None,
        region_kind: None,
        region: None,
    }
}

fn patient_at_office(
    books: &Books,
    key: &str,
    first_name: &str,
    last_name: &str,
    home_office_id: &str,
) -> (String, String) {
    let person_id = patients::create_person(
        &books.db,
        &request(&format!("{key}-person"), "hash"),
        &NewPerson {
            first_name,
            last_name,
            birth_date: None,
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap();
    let patient_id = patients::create_patient(
        &books.db,
        &request(&format!("{key}-patient"), "hash"),
        &NewPatient {
            person_id: &person_id,
            practice_id: PRAKARI_PRACTICE,
            home_office_id,
        },
    )
    .unwrap();
    let chart_id = office_chart(&books.db, &patient_id);
    (patient_id, chart_id)
}

fn plan_item(books: &Books, key: &str, chart_id: &str, code: &str, tooth_num: &str) -> String {
    let saved = plans::save_plan_version(
        &books.db,
        &request(key, key),
        &PlanVersion {
            plan: PlanTarget::NewPlan { chart_id },
            label: "Plan",
            items: &[PlannedItem {
                procedure_code_id: code,
                phase: 1,
                target: Some(tooth(tooth_num)),
                material: None,
                alloy: None,
            }],
        },
    )
    .unwrap();
    books
        .db
        .conn()
        .query_row(
            "SELECT id FROM treatment_plan_item WHERE version_id = ?1",
            [&saved.version_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn accept(books: &Books, key: &str, plan_item_id: &str) {
    plans::accept_plan_item(
        &books.db,
        &request(key, key),
        plan_item_id,
        &ExpectedFigures::default(),
    )
    .unwrap();
}

fn decline(books: &Books, key: &str, plan_item_id: &str) {
    plans::decline_plan_item(
        &books.db,
        &request(key, key),
        plan_item_id,
        Some("Changed mind"),
        None,
        &ExpectedFigures::default(),
    )
    .unwrap();
}

fn book_with_item(
    books: &Books,
    key: &str,
    patient_id: &str,
    plan_item_id: &str,
    starts: &str,
    ends: &str,
) -> String {
    let visit = LocalRange {
        starts_local: Some(starts),
        ends_local: Some(ends),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    let booked = schedule::book_appointment(
        &books.db,
        &request(&format!("{key}-book"), &format!("{key}-book")),
        &NewAppointment {
            patient_id,
            office_id: PRAKARI_OFFICE,
            visit,
            operatory: Some(ResourceSegment {
                resource_id: OPERATORY,
                range: visit,
            }),
            dentist: Some(ResourceSegment {
                resource_id: PRAKARI_PROVIDER,
                range: visit,
            }),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap();
    plans::attach_to_appointment(
        &books.db,
        &request(&format!("{key}-attach"), &format!("{key}-attach")),
        &Attachment {
            appointment_id: &booked.appointment_id,
            item: AppointmentItem::PlanItem(plan_item_id),
        },
    )
    .unwrap();
    booked.appointment_id
}

fn october_cohort(books: &mut Books) {
    insert_code(&books.db, PATIENT_A_FIRST_CODE, "D6010");
    insert_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        PATIENT_A_FIRST_CODE,
        Some(PATIENT_A_FIRST_FEE),
    );
    insert_code(&books.db, PATIENT_C_FIRST_CODE, "D6058");
    insert_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        PATIENT_C_FIRST_CODE,
        Some(PATIENT_C_FIRST_FEE),
    );
    let (patient_a, chart_a) = patient_at_office(books, "pat-a", "Alice", "Adams", PRAKARI_OFFICE);
    let (_patient_b, chart_b) =
        patient_at_office(books, "pat-b", "Bella", "Brooks", PRAKARI_OFFICE);
    let (_patient_c, chart_c) = patient_at_office(books, "pat-c", "Clara", "Chen", PRAKARI_OFFICE);

    at_noon(books, "2026-10-10");
    let item_a1 = plan_item(books, "plan-a1", &chart_a, PATIENT_A_FIRST_CODE, "14");
    let item_a2 = plan_item(books, "plan-a2", &chart_a, EXTRA_A_CODE, "15");
    accept(books, "accept-a1", &item_a1);
    accept(books, "accept-a2", &item_a2);
    let appointment_id = book_with_item(
        books,
        "visit-a",
        &patient_a,
        &item_a1,
        "2026-10-25T09:00:00",
        "2026-10-25T10:00:00",
    );
    plans::attach_to_appointment(
        &books.db,
        &request("visit-a-attach-2", "visit-a-attach-2"),
        &Attachment {
            appointment_id: &appointment_id,
            item: AppointmentItem::PlanItem(&item_a2),
        },
    )
    .unwrap();

    at_noon(books, "2026-10-15");
    let item_b = plan_item(books, "plan-b", &chart_b, MINOR_CODE, "19");
    accept(books, "accept-b", &item_b);

    at_noon(books, "2026-10-20");
    plan_item(books, "plan-c1", &chart_c, PATIENT_C_FIRST_CODE, "30");
    plan_item(books, "plan-c2", &chart_c, EXTRA_C_CODE, "31");

    at_noon(books, "2026-11-03");
}

fn run(books: &Books, reader: &Reader, request: &ReportRequest) -> Result<Report, ReportError> {
    catalog::run_report(&books.db, reader, REPORT, request)
}

fn shown(books: &Books, request: &ReportRequest) -> Report {
    run(books, &READER, request).unwrap()
}

fn october() -> ReportRequest {
    ReportRequest {
        from: Some(date("2026-10-01")),
        to: Some(date("2026-10-31")),
        ..ReportRequest::default()
    }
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

fn reader_holding<'a>(
    books: &Books,
    user_id: &'a str,
    permission: Permission,
    office_id: Option<&str>,
) -> Reader<'a> {
    insert_user(&books.db, user_id, user_id);
    let role_id = format!("role-{user_id}");
    create_role(&books.db, &role_id, &role_id, &[permission]);
    assign_role(&books.db, user_id, &role_id, office_id);
    Reader { user_id }
}

fn expected_definitions() -> Vec<Definition> {
    [
        (
            "Presented",
            "Treatment plan items whose first presentation fell inside the period on the practice-local date, priced at the fee in force on that date. Undone plan items are left out. Mutually exclusive alternatives linked in a plan count as one option: the accepted option if one is accepted, otherwise the primary option (or highest-fee presented option). An item with no fee counts as zero dollars and still counts as a presented item and patient.",
        ),
        (
            "Accepted",
            "Of the items presented in the period, those whose latest decision is accepted.",
        ),
        (
            "Scheduled",
            "Of those accepted items, those on a scheduled or completed appointment, or completed as a procedure not entered in error.",
        ),
        (
            "Acceptance rate",
            "Accepted divided by presented, on the basis shown in the first column",
        ),
        (
            "As of",
            "Presented is fixed by the period. Accepted and scheduled are as they stand when the report is read",
        ),
    ]
    .into_iter()
    .map(|(term, text)| Definition {
        term: term.to_string(),
        text: text.to_string(),
    })
    .collect()
}

#[test]
fn presented_40000_accepted_22000_scheduled_18000_is_a_55_percent_rate_on_dollars() {
    let mut books = opened();
    october_cohort(&mut books);

    let report = shown(&books, &ReportRequest::default());

    assert_eq!(report.name, REPORT);
    assert_eq!(report.title, "Case acceptance");
    let period = report.period.as_ref().unwrap();
    assert_eq!(
        (period.from, period.to),
        (date("2026-10-01"), date("2026-10-31"))
    );
    assert_eq!(report.office_id, None);
    assert!(report.filters.is_empty());
    assert_eq!(report.totals, None);
    assert_eq!(report.totals_drill, None);
    assert!(!report.drilled);
    assert_eq!(
        report.columns,
        vec![
            column("basis", "Basis", ColumnKind::Text, None),
            column(
                "presented",
                "Presented",
                ColumnKind::Money,
                Some(PRESENTED_DOLLAR_BASIS),
            ),
            column(
                "accepted",
                "Accepted",
                ColumnKind::Money,
                Some(ACCEPTED_DOLLAR_BASIS),
            ),
            column(
                "scheduled",
                "Scheduled",
                ColumnKind::Money,
                Some(SCHEDULED_DOLLAR_BASIS),
            ),
            column(
                "rate",
                "Acceptance rate",
                ColumnKind::Percent,
                Some(RATE_BASIS),
            ),
        ]
    );
    assert_eq!(
        report.rows,
        vec![Row {
            key: "all".to_string(),
            cells: vec![
                Cell::Text("Dollars".to_string()),
                Cell::Number(4_000_000),
                Cell::Number(2_200_000),
                Cell::Number(1_800_000),
                Cell::Number(5500),
            ],
            drill: Some("all".to_string()),
            patient_id: None,
        }]
    );
    assert_eq!(report.definitions, expected_definitions());
}

#[test]
fn by_patient_count_three_presented_two_accepted_one_scheduled_is_6667_basis_points() {
    let mut books = opened();
    october_cohort(&mut books);

    let report = shown(
        &books,
        &ReportRequest {
            group_by: Some("patients".to_string()),
            ..october()
        },
    );

    assert_eq!(
        report.filters,
        vec![AppliedFilter {
            name: "group_by".to_string(),
            value: "patients".to_string(),
            label: "By patient count".to_string(),
        }]
    );
    assert_eq!(
        report.columns,
        vec![
            column("basis", "Basis", ColumnKind::Text, None),
            column(
                "presented",
                "Presented",
                ColumnKind::Count,
                Some(PRESENTED_PATIENT_BASIS),
            ),
            column(
                "accepted",
                "Accepted",
                ColumnKind::Count,
                Some(ACCEPTED_PATIENT_BASIS),
            ),
            column(
                "scheduled",
                "Scheduled",
                ColumnKind::Count,
                Some(SCHEDULED_PATIENT_BASIS),
            ),
            column(
                "rate",
                "Acceptance rate",
                ColumnKind::Percent,
                Some(RATE_BASIS),
            ),
        ]
    );
    assert_eq!(
        report.rows,
        vec![Row {
            key: "all".to_string(),
            cells: vec![
                Cell::Text("Patients".to_string()),
                Cell::Number(3),
                Cell::Number(2),
                Cell::Number(1),
                Cell::Number(6667),
            ],
            drill: Some("all".to_string()),
            patient_id: None,
        }]
    );
    assert_eq!(report.totals, None);
    assert!(!report.drilled);
}

#[test]
fn an_item_accepted_then_declined_counts_as_presented_only() {
    let mut books = opened();
    at_noon(&mut books, "2026-10-12");
    let item = plan_item(&books, "plan-rev", &books.chart_id, MAJOR_CODE, "14");
    accept(&books, "accept-rev", &item);
    decline(&books, "decline-rev", &item);

    let dollars = shown(&books, &october());
    assert_eq!(
        dollars.rows[0].cells,
        vec![
            Cell::Text("Dollars".to_string()),
            Cell::Number(MAJOR_FEE),
            Cell::Number(0),
            Cell::Number(0),
            Cell::Number(0),
        ]
    );

    let patients = shown(
        &books,
        &ReportRequest {
            group_by: Some("patients".to_string()),
            ..october()
        },
    );
    assert_eq!(
        patients.rows[0].cells,
        vec![
            Cell::Text("Patients".to_string()),
            Cell::Number(1),
            Cell::Number(0),
            Cell::Number(0),
            Cell::Number(0),
        ]
    );
}

#[test]
fn a_fee_raised_after_the_presented_date_does_not_change_the_month() {
    let mut books = opened();
    october_cohort(&mut books);

    for (code, fee) in [
        (PATIENT_A_FIRST_CODE, PATIENT_A_FIRST_FEE * 2),
        (EXTRA_A_CODE, PATIENT_A_SECOND_FEE * 2),
        (MINOR_CODE, MINOR_FEE * 2),
        (PATIENT_C_FIRST_CODE, PATIENT_C_FIRST_FEE * 2),
        (EXTRA_C_CODE, PATIENT_C_SECOND_FEE * 2),
    ] {
        execute(
            &books.db,
            "INSERT INTO fee (fee_schedule_id, procedure_code_id, provider_id, effective_from, amount_cents) \
             VALUES (?1, ?2, NULL, '2026-11-01', ?3)",
            rusqlite::params![PRACTICE_SCHEDULE, code, fee],
        );
    }

    let report = shown(&books, &october());
    assert_eq!(
        report.rows[0].cells,
        vec![
            Cell::Text("Dollars".to_string()),
            Cell::Number(4_000_000),
            Cell::Number(2_200_000),
            Cell::Number(1_800_000),
            Cell::Number(5500),
        ]
    );
}

#[test]
fn an_item_presented_the_month_before_is_outside_the_period_on_the_practice_local_date() {
    let mut books = opened();
    let (_pat_sep, chart_sep) =
        patient_at_office(&books, "pat-sep", "Sep", "LastEvening", PRAKARI_OFFICE);
    let (_pat_oct, chart_oct) =
        patient_at_office(&books, "pat-oct", "Oct", "LastEvening", PRAKARI_OFFICE);

    at_evening_next_utc_day(&mut books, "2026-09-30");
    let sep_item = plan_item(&books, "plan-sep", &chart_sep, MAJOR_CODE, "14");
    accept(&books, "accept-sep", &sep_item);

    at_evening_next_utc_day(&mut books, "2026-10-31");
    let oct_item = plan_item(&books, "plan-oct", &chart_oct, MINOR_CODE, "19");
    accept(&books, "accept-oct", &oct_item);

    at_noon(&mut books, "2026-11-03");
    let report = shown(&books, &october());
    assert_eq!(
        report.rows[0].cells,
        vec![
            Cell::Text("Dollars".to_string()),
            Cell::Number(MINOR_FEE),
            Cell::Number(MINOR_FEE),
            Cell::Number(0),
            Cell::Number(10_000),
        ]
    );

    let september = shown(
        &books,
        &ReportRequest {
            from: Some(date("2026-09-01")),
            to: Some(date("2026-09-30")),
            ..ReportRequest::default()
        },
    );
    assert_eq!(
        september.rows[0].cells,
        vec![
            Cell::Text("Dollars".to_string()),
            Cell::Number(MAJOR_FEE),
            Cell::Number(MAJOR_FEE),
            Cell::Number(0),
            Cell::Number(10_000),
        ]
    );
}

#[test]
fn an_undone_plan_entry_is_not_presented() {
    let mut books = opened();
    at_noon(&mut books, "2026-10-12");
    let saved = plans::save_plan_version(
        &books.db,
        &request("plan-undo-key", "plan-undo-key"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &books.chart_id,
            },
            label: "Mistake",
            items: &[PlannedItem {
                procedure_code_id: MAJOR_CODE,
                phase: 1,
                target: Some(tooth("14")),
                material: None,
                alloy: None,
            }],
        },
    )
    .unwrap();
    let command_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT command_id FROM chart_event WHERE stream_type = 'treatment_plan' \
             AND json_extract(payload, '$.version_id') = ?1 LIMIT 1",
            [&saved.version_id],
            |row| row.get(0),
        )
        .unwrap();
    plans::undo_plan_entry(
        &books.db,
        &request("undo-it", "undo-it"),
        &command_id,
        "Wrong chart",
    )
    .unwrap();

    let dollars = shown(&books, &october());
    assert_eq!(
        dollars.rows[0].cells,
        vec![
            Cell::Text("Dollars".to_string()),
            Cell::Number(0),
            Cell::Number(0),
            Cell::Number(0),
            Cell::Empty,
        ]
    );

    let patients = shown(
        &books,
        &ReportRequest {
            group_by: Some("patients".to_string()),
            ..october()
        },
    );
    assert_eq!(
        patients.rows[0].cells,
        vec![
            Cell::Text("Patients".to_string()),
            Cell::Number(0),
            Cell::Number(0),
            Cell::Number(0),
            Cell::Empty,
        ]
    );
}

#[test]
fn a_completed_plan_item_counts_as_scheduled() {
    let mut books = opened();
    at_noon(&mut books, "2026-10-12");
    let item = plan_item(&books, "plan-done", &books.chart_id, MAJOR_CODE, "14");
    accept(&books, "accept-done", &item);
    clinical::complete_procedure(
        &books.db,
        &request("complete-done", "complete-done"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: MAJOR_CODE,
            service_date: date("2026-10-18"),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: tooth("14"),
            plan_item_id: Some(&item),
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap();

    let report = shown(&books, &october());
    assert_eq!(
        report.rows[0].cells,
        vec![
            Cell::Text("Dollars".to_string()),
            Cell::Number(MAJOR_FEE),
            Cell::Number(MAJOR_FEE),
            Cell::Number(MAJOR_FEE),
            Cell::Number(10_000),
        ]
    );
}

#[test]
fn a_cancelled_appointment_and_an_entered_in_error_procedure_do_not_count_as_scheduled() {
    let mut books = opened();
    let (patient_a, chart_a) =
        patient_at_office(&books, "cancel-a", "Carl", "Cancel", PRAKARI_OFFICE);
    let (_patient_b, chart_b) = patient_at_office(&books, "err-b", "Erin", "Error", PRAKARI_OFFICE);

    at_noon(&mut books, "2026-10-12");
    let item_a = plan_item(&books, "plan-cancel", &chart_a, MAJOR_CODE, "14");
    accept(&books, "accept-cancel", &item_a);
    let appointment_id = book_with_item(
        &books,
        "visit-cancel",
        &patient_a,
        &item_a,
        "2026-10-20T09:00:00",
        "2026-10-20T10:00:00",
    );
    schedule::cancel_appointment(
        &books.db,
        &request("cancel-visit", "cancel-visit"),
        &appointment_id,
    )
    .unwrap();

    let item_b = plan_item(&books, "plan-err", &chart_b, MINOR_CODE, "19");
    accept(&books, "accept-err", &item_b);
    let completed = clinical::complete_procedure(
        &books.db,
        &request("complete-err", "complete-err"),
        &CompletedProcedure {
            chart_id: &chart_b,
            procedure_code_id: MINOR_CODE,
            service_date: date("2026-10-15"),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: tooth("19"),
            plan_item_id: Some(&item_b),
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap();
    clinical_corrections::enter_in_error(
        &books.db,
        &request("eie-proc", "eie-proc"),
        ClinicalStream::Procedure(&completed.procedure_id),
        "Wrong tooth",
    )
    .unwrap();

    let report = shown(&books, &october());
    assert_eq!(
        report.rows[0].cells,
        vec![
            Cell::Text("Dollars".to_string()),
            Cell::Number(MAJOR_FEE + MINOR_FEE),
            Cell::Number(MAJOR_FEE + MINOR_FEE),
            Cell::Number(0),
            Cell::Number(10_000),
        ]
    );
}

#[test]
fn an_item_with_no_fee_counts_zero_dollars_and_still_counts_as_a_patient() {
    let mut books = opened();
    at_noon(&mut books, "2026-10-12");
    let item = plan_item(&books, "plan-nofee", &books.chart_id, NO_FEE_CODE, "14");
    accept(&books, "accept-nofee", &item);

    let dollars = shown(&books, &october());
    assert_eq!(
        dollars.rows[0].cells,
        vec![
            Cell::Text("Dollars".to_string()),
            Cell::Number(0),
            Cell::Number(0),
            Cell::Number(0),
            Cell::Empty,
        ]
    );

    let patients = shown(
        &books,
        &ReportRequest {
            group_by: Some("patients".to_string()),
            ..october()
        },
    );
    assert_eq!(
        patients.rows[0].cells,
        vec![
            Cell::Text("Patients".to_string()),
            Cell::Number(1),
            Cell::Number(1),
            Cell::Number(0),
            Cell::Number(10_000),
        ]
    );
}

#[test]
fn an_item_carried_into_a_later_plan_version_keeps_its_first_presented_date_and_counts_once() {
    let mut books = opened();
    at_noon(&mut books, "2026-10-10");
    let item = plan_item(&books, "plan-v1", &books.chart_id, MAJOR_CODE, "14");
    accept(&books, "accept-v1", &item);

    at_noon(&mut books, "2026-11-05");
    plans::add_chart_plan_items(
        &books.db,
        &request("plan-v2", "plan-v2"),
        &books.chart_id,
        "Added item",
        &[PlannedItem {
            procedure_code_id: MINOR_CODE,
            phase: 1,
            target: Some(tooth("19")),
            material: None,
            alloy: None,
        }],
    )
    .unwrap();

    let october_report = shown(&books, &october());
    assert_eq!(
        october_report.rows[0].cells,
        vec![
            Cell::Text("Dollars".to_string()),
            Cell::Number(MAJOR_FEE),
            Cell::Number(MAJOR_FEE),
            Cell::Number(0),
            Cell::Number(10_000),
        ]
    );

    let november_report = shown(
        &books,
        &ReportRequest {
            from: Some(date("2026-11-01")),
            to: Some(date("2026-11-30")),
            ..ReportRequest::default()
        },
    );
    assert_eq!(
        november_report.rows[0].cells,
        vec![
            Cell::Text("Dollars".to_string()),
            Cell::Number(MINOR_FEE),
            Cell::Number(0),
            Cell::Number(0),
            Cell::Number(0),
        ]
    );
}

#[test]
fn the_same_request_twice_gives_equal_rows() {
    let mut books = opened();
    october_cohort(&mut books);

    let first = shown(&books, &october());
    let second = shown(&books, &october());
    assert_eq!(first.rows, second.rows);
    assert_eq!(first.columns, second.columns);
    assert_eq!(first.definitions, second.definitions);

    let by_patients = ReportRequest {
        group_by: Some("patients".to_string()),
        ..october()
    };
    let first_patients = shown(&books, &by_patients);
    let second_patients = shown(&books, &by_patients);
    assert_eq!(first_patients.rows, second_patients.rows);
}

#[test]
fn patients_of_an_office_the_reader_lacks_are_left_out() {
    let mut books = opened();
    insert_prakari_chicago_office(&books.db);
    let (_denver_patient, denver_chart) =
        patient_at_office(&books, "denver-p", "Dana", "Denver", PRAKARI_OFFICE);
    let (_chicago_patient, chicago_chart) = patient_at_office(
        &books,
        "chicago-p",
        "Chaz",
        "Chicago",
        PRAKARI_CHICAGO_OFFICE,
    );

    at_noon(&mut books, "2026-10-12");
    let denver_item = plan_item(&books, "plan-denver", &denver_chart, MAJOR_CODE, "14");
    accept(&books, "accept-denver", &denver_item);
    let chicago_item = plan_item(&books, "plan-chicago", &chicago_chart, MINOR_CODE, "19");
    accept(&books, "accept-chicago", &chicago_item);

    let north_only = reader_holding(
        &books,
        NORTH_ONLY,
        Permission::ReportProduction,
        Some(PRAKARI_OFFICE),
    );
    let scoped = run(&books, &north_only, &october()).unwrap();
    assert_eq!(
        scoped.rows[0].cells,
        vec![
            Cell::Text("Dollars".to_string()),
            Cell::Number(MAJOR_FEE),
            Cell::Number(MAJOR_FEE),
            Cell::Number(0),
            Cell::Number(10_000),
        ]
    );

    let chicago_only = shown(
        &books,
        &ReportRequest {
            office_id: Some(PRAKARI_CHICAGO_OFFICE.to_string()),
            ..october()
        },
    );
    assert_eq!(
        chicago_only.rows[0].cells,
        vec![
            Cell::Text("Dollars".to_string()),
            Cell::Number(MINOR_FEE),
            Cell::Number(MINOR_FEE),
            Cell::Number(0),
            Cell::Number(10_000),
        ]
    );
}

#[test]
fn the_report_is_hidden_without_report_production() {
    let books = opened();
    let financial = reader_holding(&books, FINANCIAL_ONLY, Permission::ReportFinancial, None);
    let index = catalog::index(&books.db, &financial).unwrap();
    assert!(index.iter().all(|def| def.name != REPORT));
    assert!(matches!(
        run(&books, &financial, &october()),
        Err(ReportError::NotFound)
    ));
}

#[test]
fn an_undeclared_group_by_is_refused() {
    let books = opened();
    assert!(matches!(
        run(
            &books,
            &READER,
            &ReportRequest {
                group_by: Some("provider".to_string()),
                ..october()
            },
        ),
        Err(ReportError::Invalid("group_by"))
    ));
}

#[test]
fn mutually_exclusive_alternatives_count_as_one_option_in_presented_and_accepted() {
    let mut books = opened();
    at_noon(&mut books, "2026-10-12");

    let saved = plans::save_plan_version(
        &books.db,
        &request("plan-alt", "plan-alt"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &books.chart_id,
            },
            label: "Options",
            items: &[
                PlannedItem {
                    procedure_code_id: MAJOR_CODE,
                    phase: 1,
                    target: Some(tooth("14")),
                    material: None,
                    alloy: None,
                },
                PlannedItem {
                    procedure_code_id: MINOR_CODE,
                    phase: 1,
                    target: Some(tooth("14")),
                    material: None,
                    alloy: None,
                },
            ],
        },
    )
    .unwrap();
    let mut stmt = books
        .db
        .conn()
        .prepare(
            "SELECT id, procedure_code_id FROM treatment_plan_item WHERE version_id = ?1 ORDER BY id",
        )
        .unwrap();
    let rows: Vec<(String, String)> = stmt
        .query_map([&saved.version_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    let primary_id = rows
        .iter()
        .find(|(_, code)| code == MAJOR_CODE)
        .unwrap()
        .0
        .clone();
    let alt_id = rows
        .iter()
        .find(|(_, code)| code == MINOR_CODE)
        .unwrap()
        .0
        .clone();

    plans::link_plan_alternatives(
        &books.db,
        &request("link-alt", "link-alt"),
        &books.chart_id,
        (&[primary_id.as_str(), alt_id.as_str()], &[None, None]),
    )
    .unwrap();

    // Neither accepted -> primary (MAJOR_FEE) is presented, $0 accepted, 0.0%.
    let neither = shown(&books, &october());
    assert_eq!(
        neither.rows[0].cells,
        vec![
            Cell::Text("Dollars".to_string()),
            Cell::Number(MAJOR_FEE),
            Cell::Number(0),
            Cell::Number(0),
            Cell::Number(0),
        ]
    );

    // Alternative (MINOR_FEE) accepted -> MINOR_FEE presented, MINOR_FEE accepted, 100.0%.
    accept(&books, "accept-alt", &alt_id);
    let alt_accepted = shown(&books, &october());
    assert_eq!(
        alt_accepted.rows[0].cells,
        vec![
            Cell::Text("Dollars".to_string()),
            Cell::Number(MINOR_FEE),
            Cell::Number(MINOR_FEE),
            Cell::Number(0),
            Cell::Number(10_000),
        ]
    );

    // Switch acceptance to primary (MAJOR_FEE) -> MAJOR_FEE presented, MAJOR_FEE accepted, 100.0%.
    accept(&books, "accept-primary", &primary_id);
    let primary_accepted = shown(&books, &october());
    assert_eq!(
        primary_accepted.rows[0].cells,
        vec![
            Cell::Text("Dollars".to_string()),
            Cell::Number(MAJOR_FEE),
            Cell::Number(MAJOR_FEE),
            Cell::Number(0),
            Cell::Number(10_000),
        ]
    );
    let alt_drill = shown(
        &books,
        &ReportRequest {
            drill: Some("all".to_string()),
            ..october()
        },
    );
    assert_eq!(alt_drill.rows.len(), 1);
    assert_eq!(alt_drill.rows[0].key, primary_id);
    assert_eq!(alt_drill.rows[0].cells[3], Cell::Number(MAJOR_FEE));
    assert_eq!(
        alt_drill.totals,
        Some(vec![
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Number(MAJOR_FEE),
            Cell::Empty,
            Cell::Empty,
        ])
    );
}

#[test]
fn drill_all_ties_to_presented_dollars_audits_patients_and_rejects_invalid_tokens() {
    let mut books = opened();
    october_cohort(&mut books);

    let summary = shown(&books, &october());
    let token = summary.rows[0].drill.clone().expect("summary drill token");
    assert_eq!(token, "all");

    let drill = shown(
        &books,
        &ReportRequest {
            drill: Some(token),
            ..october()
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
            "presented",
            "code",
            "fee",
            "decision",
            "scheduled"
        ]
    );
    assert_eq!(drill.rows.len(), 5);
    assert!(drill.rows.iter().all(|r| r.patient_id.is_some()));

    let drill_fee_sum: i64 = drill
        .rows
        .iter()
        .map(|row| match row.cells[3] {
            Cell::Number(cents) => cents,
            _ => panic!("expected money cell"),
        })
        .sum();
    assert_eq!(Cell::Number(drill_fee_sum), summary.rows[0].cells[1]);
    assert_eq!(
        drill.totals,
        Some(vec![
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Number(drill_fee_sum),
            Cell::Empty,
            Cell::Empty,
        ])
    );

    let decisions: Vec<&str> = drill
        .rows
        .iter()
        .map(|r| match &r.cells[4] {
            Cell::Text(s) => s.as_str(),
            _ => panic!("expected decision text"),
        })
        .collect();
    assert!(decisions.contains(&"Accepted"));
    assert!(decisions.contains(&"Proposed"));

    let mut expected_patients: std::collections::BTreeSet<String> = drill
        .rows
        .iter()
        .filter_map(|r| r.patient_id.clone())
        .collect();
    let audited: std::collections::BTreeSet<String> = books
        .db
        .conn()
        .prepare(
            "SELECT patient_id FROM audit_event \
             WHERE action = 'case_acceptance' AND patient_id IS NOT NULL",
        )
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(audited, std::mem::take(&mut expected_patients));

    assert!(matches!(
        run(
            &books,
            &READER,
            &ReportRequest {
                drill: Some("bad".to_string()),
                ..october()
            },
        ),
        Err(ReportError::Invalid("drill"))
    ));
}
