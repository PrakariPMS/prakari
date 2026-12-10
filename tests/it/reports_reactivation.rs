use crate::common::*;
use chrono::{FixedOffset, TimeZone};
use prakari::charges;
use prakari::clinical::{self, CompletedProcedure};
use prakari::commands::Reader;
use prakari::db::Clock;
use prakari::journal;
use prakari::local_time::LocalRange;
use prakari::outreach::{self, ContactOutcome, ContactPurpose, OutreachReason};
use prakari::patients::{self, NewPatient, NewPerson};
use prakari::permissions::Permission;
use prakari::plans::{self, ExpectedFigures, PlanTarget, PlanVersion, PlannedItem};
use prakari::reports::catalog;
use prakari::reports::model::{Cell, Column, ColumnKind, Report, ReportError, ReportRequest, Row};
use prakari::schedule::{self, NewAppointment, ResourceSegment};

const NORTH: &str = PRAKARI_OFFICE;
const SOUTH: &str = PRAKARI_CHICAGO_OFFICE;
const GRACE: &str = PRAKARI_PROVIDER;
const NORTH_ONLY: &str = "01JA0000000000000000000291";
const FINANCIAL_ONLY: &str = "01JA0000000000000000000292";
const LEDGER_ONLY: &str = "01JA0000000000000000000293";
const OPERATORY: &str = "01JA0000000000000000000301";
const SOUTH_OPERATORY: &str = "01JA0000000000000000000302";
const HYGIENIST: &str = "01JA0000000000000000000311";
const SMALL_CODE: &str = "01JA0000000000000000000C02";
const OPEN_CODE: &str = "01JA0000000000000000000C03";
const DECLINED_CODE: &str = "01JA0000000000000000000C04";
const SOUTH_CODE: &str = "01JA0000000000000000000C05";
const POSTED_CROWN: i64 = 145_000;
const POSTED_SMALL: i64 = 9_800;
const OPEN_FEE: i64 = 120_000;
const DECLINED_FEE: i64 = 50_000;
const LIFETIME: i64 = POSTED_CROWN + POSTED_SMALL;
const SERVICE_ON: &str = "2026-11-10";

fn reporting_books() -> Books {
    let mut books = books();
    let noon_denver = FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(2026, 11, 10, 12, 0, 0)
        .unwrap();
    books.db.set_clock(Clock::Fixed(noon_denver));
    books
}

fn seat(books: &Books, office_id: &str, operatory_id: &str, provider_id: &str) {
    insert_prakari_operatory(&books.db, operatory_id, office_id);
    insert_prakari_provider_office(&books.db, provider_id, office_id, "2020-01-01", None);
    for weekday in 0..7 {
        for (provider, operatory) in [(Some(provider_id), None), (None, Some(operatory_id))] {
            insert_prakari_availability_rule(
                &books.db,
                &WeeklyRule {
                    office_id,
                    provider_id: provider,
                    operatory_id: operatory,
                    weekday,
                    start_time: "00:00",
                    end_time: "23:00",
                    effective_from: "2020-01-01",
                    effective_to: None,
                },
            );
        }
    }
}

fn opened() -> Books {
    let books = reporting_books();
    seat(&books, NORTH, OPERATORY, GRACE);
    books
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

fn limited_reader(books: &Books, user_id: &str, permission: Permission, office: Option<&str>) {
    insert_user(&books.db, user_id, "Limited");
    create_role(&books.db, user_id, "Limited", &[permission]);
    assign_role(&books.db, user_id, user_id, office);
}

fn reactivation(books: &Books, reader: &Reader, request: &ReportRequest) -> Report {
    catalog::run_report(&books.db, reader, "reactivation", request).unwrap()
}

fn listed(books: &Books) -> Report {
    reactivation(books, &READER, &ReportRequest::default())
}

fn column(key: &str, label: &str, kind: ColumnKind, basis: Option<&str>, phi: bool) -> Column {
    Column {
        key: key.to_string(),
        label: label.to_string(),
        kind,
        basis: basis.map(str::to_string),
        phi,
    }
}

fn patient_at(
    books: &Books,
    key: &str,
    first: &str,
    last: &str,
    office_id: &str,
) -> (String, String) {
    let person_id = patients::create_person(
        &books.db,
        &request(&format!("{key}-person"), key),
        &NewPerson {
            first_name: first,
            last_name: last,
            birth_date: None,
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap();
    let patient_id = patients::create_patient(
        &books.db,
        &request(&format!("{key}-patient"), key),
        &NewPatient {
            person_id: &person_id,
            practice_id: PRAKARI_PRACTICE,
            home_office_id: office_id,
        },
    )
    .unwrap();
    set_responsible(
        &books.db,
        &format!("{key}-responsible"),
        &patient_id,
        &person_id,
        "2020-01-01",
    );
    let chart_id = office_chart(&books.db, &patient_id);
    (patient_id, chart_id)
}

struct Seat<'a> {
    office_id: &'a str,
    operatory_id: &'a str,
    dentist_id: Option<&'a str>,
    hygienist_id: Option<&'a str>,
}

fn grace<'a>(office_id: &'a str, operatory_id: &'a str) -> Seat<'a> {
    Seat {
        office_id,
        operatory_id,
        dentist_id: Some(GRACE),
        hygienist_id: None,
    }
}

fn book(books: &Books, key: &str, patient_id: &str, seat: Seat<'_>, on: &str) -> String {
    book_at(books, key, patient_id, seat, on, 9)
}

fn book_at(
    books: &Books,
    key: &str,
    patient_id: &str,
    seat: Seat<'_>,
    on: &str,
    hour: u32,
) -> String {
    let starts = format!("{on}T{hour:02}:00:00");
    let ends = format!("{on}T{:02}:00:00", hour + 1);
    let range = LocalRange {
        starts_local: Some(&starts),
        ends_local: Some(&ends),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    let segment = |resource_id| ResourceSegment { resource_id, range };
    schedule::book_appointment(
        &books.db,
        &request(key, key),
        &NewAppointment {
            patient_id,
            office_id: seat.office_id,
            visit: range,
            operatory: Some(segment(seat.operatory_id)),
            dentist: seat.dentist_id.map(segment),
            hygienist: seat.hygienist_id.map(segment),
            appointment_type_id: None,
        },
    )
    .unwrap()
    .appointment_id
}

fn complete_visit(books: &Books, key: &str, patient_id: &str, seat: Seat<'_>, on: &str) -> String {
    complete_at(books, key, patient_id, seat, on, 9)
}

fn complete_at(
    books: &Books,
    key: &str,
    patient_id: &str,
    seat: Seat<'_>,
    on: &str,
    hour: u32,
) -> String {
    let appointment_id = book_at(books, key, patient_id, seat, on, hour);
    execute(
        &books.db,
        "UPDATE appointment SET status = 'completed' WHERE id = ?1",
        [&appointment_id],
    );
    appointment_id
}

fn post(
    books: &Books,
    key: &str,
    chart_id: &str,
    code_id: &str,
    office_id: &str,
    plan_item_id: Option<&str>,
) -> (String, String) {
    let procedure_id = clinical::complete_procedure(
        &books.db,
        &request(&format!("{key}-complete"), key),
        &CompletedProcedure {
            chart_id,
            procedure_code_id: code_id,
            service_date: date(SERVICE_ON),
            provider_id: GRACE,
            office_id,
            target: whole_mouth(),
            plan_item_id,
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
        &request(&format!("{key}-post"), key),
        &procedure_id,
    )
    .unwrap();
    (procedure_id, entry_id)
}

fn code_fee(books: &Books, id: &str, cdt: &str, cents: i64) {
    insert_code(&books.db, id, cdt);
    insert_fee(&books.db, PRACTICE_SCHEDULE, id, Some(cents));
}

fn item<'a>(code: &'a str) -> PlannedItem<'a> {
    PlannedItem {
        procedure_code_id: code,
        phase: 1,
        target: None,
        material: None,
        alloy: None,
    }
}

fn plan_item_id(books: &Books, version_id: &str, cdt: &str) -> String {
    books
        .db
        .conn()
        .query_row(
            "SELECT treatment_plan_item.id FROM treatment_plan_item \
             JOIN procedurecode ON procedurecode.id = treatment_plan_item.procedure_code_id \
             WHERE treatment_plan_item.version_id = ?1 AND procedurecode.code = ?2",
            [version_id, cdt],
            |row| row.get(0),
        )
        .unwrap()
}

fn ada_with_plan(books: &Books) {
    set_practice_fee(&books.db, POSTED_CROWN);
    code_fee(books, SMALL_CODE, "T0098", POSTED_SMALL);
    code_fee(books, OPEN_CODE, "T0097", OPEN_FEE);
    code_fee(books, DECLINED_CODE, "T0096", DECLINED_FEE);
    let version_id = plans::save_plan_version(
        &books.db,
        &request("ada-plan", "ada-plan"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &books.chart_id,
            },
            label: "Ada",
            items: &[item(CODE), item(OPEN_CODE), item(DECLINED_CODE)],
        },
    )
    .unwrap()
    .version_id;
    let crown = plan_item_id(books, &version_id, "T0002");
    let open = plan_item_id(books, &version_id, "T0097");
    let declined = plan_item_id(books, &version_id, "T0096");
    for (key, id) in [
        ("accept-crown", crown.as_str()),
        ("accept-open", open.as_str()),
    ] {
        plans::accept_plan_item(
            &books.db,
            &request(key, key),
            id,
            &ExpectedFigures::default(),
        )
        .unwrap();
    }
    plans::decline_plan_item(
        &books.db,
        &request("decline-open", "decline-open"),
        &declined,
        Some("patient declined"),
        None,
        &ExpectedFigures::default(),
    )
    .unwrap();
    post(books, "crown", &books.chart_id, CODE, NORTH, Some(&crown));
    post(books, "small", &books.chart_id, SMALL_CODE, NORTH, None);
}

fn row_for<'a>(report: &'a Report, patient_id: &str) -> &'a Row {
    report
        .rows
        .iter()
        .find(|row| row.patient_id.as_deref() == Some(patient_id))
        .unwrap_or_else(|| panic!("no row for {patient_id}"))
}

fn ids(report: &Report) -> Vec<&str> {
    report
        .rows
        .iter()
        .map(|row| row.patient_id.as_deref().unwrap())
        .collect()
}

#[test]
fn a_patient_last_seen_over_eighteen_months_ago_is_listed_with_visit_provider_production_and_unscheduled_value()
 {
    let books = opened();
    complete_visit(
        &books,
        "ada-visit",
        &books.patient_id,
        grace(NORTH, OPERATORY),
        "2024-12-01",
    );
    ada_with_plan(&books);
    let (never_id, _) = patient_at(&books, "never", "Ned", "Never", NORTH);
    let report = listed(&books);
    assert_eq!(
        report.columns,
        vec![
            column("patient", "Patient", ColumnKind::Text, None, true),
            column("last_visit", "Last visit", ColumnKind::Date, None, false),
            column(
                "last_provider",
                "Last provider",
                ColumnKind::Text,
                None,
                false
            ),
            column(
                "lifetime_production",
                "Lifetime production",
                ColumnKind::Money,
                Some("fees posted to production for this patient, all dates"),
                false,
            ),
            column(
                "unscheduled_treatment",
                "Unscheduled treatment",
                ColumnKind::Money,
                Some("fees of accepted plan items not completed and not on a booked visit"),
                false,
            ),
            column(
                "last_outreach",
                "Last outreach",
                ColumnKind::Date,
                None,
                false,
            ),
            column(
                "last_outcome",
                "Outreach outcome",
                ColumnKind::Text,
                None,
                false,
            ),
        ]
    );
    assert_eq!(report.period, None);
    assert_eq!(report.totals_drill, None);
    assert_eq!(
        report
            .definitions
            .iter()
            .map(|definition| (definition.term.as_str(), definition.text.as_str()))
            .collect::<Vec<_>>(),
        vec![
            (
                "Inactive",
                "No completed visit in the last 18 months and no visit booked.",
            ),
            (
                "Lifetime production",
                "Fees posted to production for this patient, all dates.",
            ),
            (
                "Unscheduled treatment",
                "Fees of accepted plan items not completed and not on a booked visit.",
            ),
            (
                "Last outreach",
                "Most recent reactivation outreach contact recorded for this patient.",
            ),
        ]
    );
    assert_eq!(ids(&report), vec![books.patient_id.as_str()]);
    assert!(!ids(&report).contains(&never_id.as_str()));
    let row = row_for(&report, &books.patient_id);
    assert_eq!(row.key, books.patient_id);
    assert_eq!(row.drill, None);
    assert_eq!(row.patient_id.as_deref(), Some(books.patient_id.as_str()));
    assert_eq!(
        row.cells,
        vec![
            Cell::Text("Lovelace, Ada".to_string()),
            Cell::Text("2024-12-01".to_string()),
            Cell::Text("Dr. Grace".to_string()),
            Cell::Number(LIFETIME),
            Cell::Number(OPEN_FEE),
            Cell::Empty,
            Cell::Empty,
        ]
    );
    assert_eq!(
        report.totals,
        Some(vec![
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Number(LIFETIME),
            Cell::Number(OPEN_FEE),
            Cell::Empty,
            Cell::Empty,
        ])
    );

    // Record a reactivation outreach contact -> surfaced in last_outreach & last_outcome.
    outreach::record_recall_contact(
        &books.db,
        &request("reac-outreach-1", "reac-outreach-1"),
        &books.patient_id,
        ContactPurpose::Reactivation,
        ContactOutcome::LeftMessage,
    )
    .unwrap();
    let updated = listed(&books);
    let updated_row = row_for(&updated, &books.patient_id);
    assert_eq!(updated_row.cells[5], Cell::Text("2026-11-10".to_string()));
    assert_eq!(updated_row.cells[6], Cell::Text("Left message".to_string()));
}

#[test]
fn the_cut_off_is_eighteen_months_to_the_day() {
    let books = opened();
    let (on_the_day, _) = patient_at(&books, "day", "Una", "Edge", NORTH);
    let (day_after, _) = patient_at(&books, "after", "Vera", "Inside", NORTH);
    complete_visit(
        &books,
        "day-visit",
        &on_the_day,
        grace(NORTH, OPERATORY),
        "2025-05-10",
    );
    complete_visit(
        &books,
        "after-visit",
        &day_after,
        grace(NORTH, OPERATORY),
        "2025-05-11",
    );
    let report = listed(&books);
    assert_eq!(ids(&report), vec![on_the_day.as_str()]);
    assert_eq!(text(&row_for(&report, &on_the_day).cells[1]), "2025-05-10");
    assert!(!ids(&report).contains(&day_after.as_str()));
}

#[test]
fn a_booked_future_visit_keeps_a_patient_off_and_a_cancelled_one_does_not() {
    let books = opened();
    let (booked_id, _) = patient_at(&books, "booked", "Bea", "Booked", NORTH);
    let (cancelled_id, _) = patient_at(&books, "cancelled", "Cal", "Cancelled", NORTH);
    complete_visit(
        &books,
        "booked-past",
        &booked_id,
        grace(NORTH, OPERATORY),
        "2024-12-01",
    );
    complete_visit(
        &books,
        "cancelled-past",
        &cancelled_id,
        grace(NORTH, OPERATORY),
        "2024-06-01",
    );
    book(
        &books,
        "booked-future",
        &booked_id,
        grace(NORTH, OPERATORY),
        "2026-11-20",
    );
    let future = book(
        &books,
        "cancelled-future",
        &cancelled_id,
        grace(NORTH, OPERATORY),
        "2026-12-01",
    );
    schedule::cancel_appointment(
        &books.db,
        &request("cancel-future", "cancel-future"),
        &future,
    )
    .unwrap();
    let report = listed(&books);
    assert_eq!(ids(&report), vec![cancelled_id.as_str()]);
    assert_eq!(
        text(&row_for(&report, &cancelled_id).cells[1]),
        "2024-06-01"
    );
    assert!(!ids(&report).contains(&booked_id.as_str()));
}

#[test]
fn a_patient_with_an_older_and_a_newer_completed_visit_is_judged_by_the_newer() {
    let books = opened();
    let (older_only, _) = patient_at(&books, "older", "Ora", "Older", NORTH);
    let (both, _) = patient_at(&books, "both", "Ned", "Newer", NORTH);
    complete_visit(
        &books,
        "older-visit",
        &older_only,
        grace(NORTH, OPERATORY),
        "2024-01-05",
    );
    complete_at(
        &books,
        "both-old",
        &both,
        grace(NORTH, OPERATORY),
        "2024-01-05",
        11,
    );
    complete_visit(
        &books,
        "both-new",
        &both,
        grace(NORTH, OPERATORY),
        "2025-09-01",
    );
    let report = listed(&books);
    assert_eq!(ids(&report), vec![older_only.as_str()]);
    assert_eq!(text(&row_for(&report, &older_only).cells[1]), "2024-01-05");
    assert!(!ids(&report).contains(&both.as_str()));
}

#[test]
fn a_patient_who_has_never_completed_a_visit_is_absent() {
    let books = opened();
    complete_visit(
        &books,
        "ada-visit",
        &books.patient_id,
        grace(NORTH, OPERATORY),
        "2024-12-01",
    );
    let (never_id, _) = patient_at(&books, "never", "Ned", "Never", NORTH);
    book(
        &books,
        "never-scheduled",
        &never_id,
        grace(NORTH, OPERATORY),
        "2024-03-01",
    );
    let report = listed(&books);
    assert_eq!(ids(&report), vec![books.patient_id.as_str()]);
    assert!(!ids(&report).contains(&never_id.as_str()));
}

#[test]
fn rows_run_oldest_last_visit_first_and_money_totals_sum_the_rows() {
    let books = opened();
    let moss = money_patient(
        &books,
        "moss",
        ("Bea", "Moss"),
        "2024-01-15",
        ("T1011", "T1012"),
        (11_100, 2_100),
    );
    let alden = money_patient(
        &books,
        "alden",
        ("Cy", "Alden"),
        "2024-06-15",
        ("T1021", "T1022"),
        (22_200, 4_300),
    );
    let nguyen = money_patient(
        &books,
        "nguyen",
        ("Ann", "Nguyen"),
        "2024-11-15",
        ("T1031", "T1032"),
        (33_300, 6_500),
    );
    let report = listed(&books);
    assert_eq!(
        ids(&report),
        vec![moss.as_str(), alden.as_str(), nguyen.as_str()]
    );
    assert_eq!(text(&report.rows[0].cells[0]), "Moss, Bea");
    assert_eq!(text(&report.rows[1].cells[0]), "Alden, Cy");
    assert_eq!(text(&report.rows[2].cells[0]), "Nguyen, Ann");
    assert_eq!(
        report.rows[0].cells,
        vec![
            Cell::Text("Moss, Bea".to_string()),
            Cell::Text("2024-01-15".to_string()),
            Cell::Text("Dr. Grace".to_string()),
            Cell::Number(11_100),
            Cell::Number(2_100),
            Cell::Empty,
            Cell::Empty,
        ]
    );
    assert_eq!(cents(&report.rows[1].cells[3]), 22_200);
    assert_eq!(cents(&report.rows[1].cells[4]), 4_300);
    assert_eq!(cents(&report.rows[2].cells[3]), 33_300);
    assert_eq!(cents(&report.rows[2].cells[4]), 6_500);
    assert_eq!(
        report.totals,
        Some(vec![
            Cell::Empty,
            Cell::Empty,
            Cell::Empty,
            Cell::Number(11_100 + 22_200 + 33_300),
            Cell::Number(2_100 + 4_300 + 6_500),
            Cell::Empty,
            Cell::Empty,
        ])
    );
}

fn money_patient(
    books: &Books,
    key: &str,
    name: (&str, &str),
    on: &str,
    codes: (&str, &str),
    cents: (i64, i64),
) -> String {
    let (first, last) = name;
    let (posted_cdt, open_cdt) = codes;
    let (posted_cents, open_cents) = cents;
    let (patient_id, chart_id) = patient_at(books, key, first, last, NORTH);
    complete_visit(
        books,
        &format!("{key}-visit"),
        &patient_id,
        grace(NORTH, OPERATORY),
        on,
    );
    let posted_id = format!("01JA0000000000000000000{key}");
    let open_id = format!("01JA0000000000000000001{key}");
    code_fee(books, &posted_id, posted_cdt, posted_cents);
    code_fee(books, &open_id, open_cdt, open_cents);
    let version_id = plans::save_plan_version(
        &books.db,
        &request(&format!("{key}-plan"), key),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &chart_id,
            },
            label: key,
            items: &[item(&open_id)],
        },
    )
    .unwrap()
    .version_id;
    let open = plan_item_id(books, &version_id, open_cdt);
    plans::accept_plan_item(
        &books.db,
        &request(&format!("{key}-accept"), key),
        &open,
        &ExpectedFigures::default(),
    )
    .unwrap();
    post(books, key, &chart_id, &posted_id, NORTH, None);
    patient_id
}

#[test]
fn lifetime_production_equals_the_production_report_total_for_that_patient() {
    let books = opened();
    complete_visit(
        &books,
        "ada-visit",
        &books.patient_id,
        grace(NORTH, OPERATORY),
        "2024-12-01",
    );
    set_practice_fee(&books.db, POSTED_CROWN);
    code_fee(&books, SMALL_CODE, "T0098", POSTED_SMALL);
    post(&books, "crown", &books.chart_id, CODE, NORTH, None);
    let (_, reversed) = post(&books, "small", &books.chart_id, SMALL_CODE, NORTH, None);
    journal::reverse_entry_today(&books.db, &request("reverse", "reverse"), &reversed).unwrap();
    let production = catalog::run_report(
        &books.db,
        &READER,
        "production",
        &ReportRequest {
            from: Some(date("2000-01-01")),
            to: Some(date("2099-12-31")),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    let gross = cents(&production.totals.as_ref().unwrap()[1]);
    assert_eq!(gross, POSTED_CROWN);
    let report = listed(&books);
    assert_eq!(ids(&report), vec![books.patient_id.as_str()]);
    assert_eq!(cents(&row_for(&report, &books.patient_id).cells[3]), gross);
    assert_eq!(cents(&row_for(&report, &books.patient_id).cells[4]), 0);
}

#[test]
fn patients_of_an_office_the_reader_does_not_hold_are_absent_and_the_office_filter_picks_one() {
    let books = opened();
    insert_prakari_chicago_office(&books.db);
    seat(&books, SOUTH, SOUTH_OPERATORY, GRACE);
    complete_visit(
        &books,
        "ada-visit",
        &books.patient_id,
        grace(NORTH, OPERATORY),
        "2024-12-01",
    );
    set_practice_fee(&books.db, POSTED_CROWN);
    post(&books, "north-post", &books.chart_id, CODE, NORTH, None);
    let (south_id, south_chart) = patient_at(&books, "south", "Mina", "Cho", SOUTH);
    complete_visit(
        &books,
        "south-visit",
        &south_id,
        grace(SOUTH, SOUTH_OPERATORY),
        "2024-08-01",
    );
    code_fee(&books, SOUTH_CODE, "T0094", 60_000);
    post(&books, "south-post", &south_chart, SOUTH_CODE, SOUTH, None);
    limited_reader(&books, NORTH_ONLY, Permission::MoneyViewLedger, Some(NORTH));
    let north_only = Reader {
        user_id: NORTH_ONLY,
    };
    let seen = reactivation(&books, &north_only, &ReportRequest::default());
    assert_eq!(ids(&seen), vec![books.patient_id.as_str()]);
    assert_eq!(cents(&seen.rows[0].cells[3]), POSTED_CROWN);
    assert_eq!(cents(&seen.rows[0].cells[4]), 0);
    let everyone = listed(&books);
    assert_eq!(
        ids(&everyone),
        vec![south_id.as_str(), books.patient_id.as_str()]
    );
    assert_eq!(cents(&everyone.rows[0].cells[3]), 60_000);
    assert_eq!(cents(&everyone.rows[1].cells[3]), POSTED_CROWN);
    let south = reactivation(
        &books,
        &READER,
        &ReportRequest {
            office_id: Some(SOUTH.to_string()),
            ..ReportRequest::default()
        },
    );
    assert_eq!(south.office_id.as_deref(), Some(SOUTH));
    assert_eq!(ids(&south), vec![south_id.as_str()]);
    assert_eq!(cents(&south.rows[0].cells[3]), 60_000);
    let denied_office = reactivation(
        &books,
        &north_only,
        &ReportRequest {
            office_id: Some(SOUTH.to_string()),
            ..ReportRequest::default()
        },
    );
    assert!(denied_office.rows.is_empty());
}

#[test]
fn a_reader_without_ledger_view_does_not_see_reactivation_and_a_hidden_run_writes_one_denied_audit_row()
 {
    let books = opened();
    limited_reader(&books, FINANCIAL_ONLY, Permission::ReportFinancial, None);
    limited_reader(&books, LEDGER_ONLY, Permission::MoneyViewLedger, None);
    let financial_only = Reader {
        user_id: FINANCIAL_ONLY,
    };
    let names = |user: &Reader| {
        catalog::index(&books.db, user)
            .unwrap()
            .into_iter()
            .map(|def| def.name)
            .collect::<Vec<_>>()
    };
    let financial_names = names(&financial_only);
    assert!(financial_names.contains(&"credit_balances"));
    assert!(!financial_names.contains(&"reactivation"));
    let ledger_names = names(&Reader {
        user_id: LEDGER_ONLY,
    });
    assert!(ledger_names.contains(&"reactivation"));
    assert!(!ledger_names.contains(&"credit_balances"));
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
        "reactivation",
        &ReportRequest::default(),
    );
    assert!(matches!(hidden, Err(ReportError::NotFound)));
    let after = audit_rows(&books);
    assert_eq!(after.len(), before.len() + 1);
    let last = after.last().unwrap();
    assert_eq!(last.0, "reactivation");
    assert_eq!(last.1.as_deref(), Some("money.view_ledger"));
    assert_eq!(last.2, "denied");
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
fn the_last_provider_is_the_hygienist_when_the_visit_reserved_no_dentist() {
    let books = opened();
    insert_prakari_provider(&books.db, HYGIENIST);
    execute(
        &books.db,
        "UPDATE provider SET name = 'Kim Wells' WHERE id = ?1",
        [HYGIENIST],
    );
    seat(&books, NORTH, "01JA0000000000000000000303", HYGIENIST);
    complete_visit(
        &books,
        "hygiene",
        &books.patient_id,
        Seat {
            office_id: NORTH,
            operatory_id: OPERATORY,
            dentist_id: None,
            hygienist_id: Some(HYGIENIST),
        },
        "2024-12-01",
    );
    let report = listed(&books);
    assert_eq!(ids(&report), vec![books.patient_id.as_str()]);
    assert_eq!(
        text(&row_for(&report, &books.patient_id).cells[2]),
        "Kim Wells"
    );
}

#[test]
fn an_entered_in_error_patient_or_chart_is_absent() {
    let books = opened();
    let (patient_error, _) = patient_at(&books, "patient-error", "Pat", "Error", NORTH);
    let (chart_error, chart_id) = patient_at(&books, "chart-error", "Chart", "Error", NORTH);
    complete_visit(
        &books,
        "ada-visit",
        &books.patient_id,
        grace(NORTH, OPERATORY),
        "2024-04-01",
    );
    complete_visit(
        &books,
        "patient-visit",
        &patient_error,
        grace(NORTH, OPERATORY),
        "2024-02-01",
    );
    complete_visit(
        &books,
        "chart-visit",
        &chart_error,
        grace(NORTH, OPERATORY),
        "2024-03-01",
    );
    execute(
        &books.db,
        "UPDATE patient SET record_state = 'entered_in_error' WHERE id = ?1",
        [&patient_error],
    );
    execute(
        &books.db,
        "UPDATE chart SET record_state = 'entered_in_error' WHERE id = ?1",
        [&chart_id],
    );
    let report = listed(&books);
    assert_eq!(ids(&report), vec![books.patient_id.as_str()]);
}

#[test]
fn a_visit_checked_out_by_a_user_19_months_ago_is_the_last_visit_on_the_worklist() {
    let mut books = opened();
    const FLOW_CLERK: &str = "01JA0000000000000000000294";
    insert_user_with_template(&books.db, FLOW_CLERK, "Front Desk", "fd");
    let visit_day = FixedOffset::west_opt(6 * 3600)
        .unwrap()
        .with_ymd_and_hms(2025, 4, 10, 10, 0, 0)
        .unwrap();
    books.db.set_clock(Clock::Fixed(visit_day));
    let appointment_id = book(
        &books,
        "checked-out-19m",
        &books.patient_id,
        grace(NORTH, OPERATORY),
        "2025-04-10",
    );
    schedule::mark_arrived(
        &books.db,
        &request_by(FLOW_CLERK, "arrive-19m", "arrive-19m"),
        &appointment_id,
    )
    .unwrap();
    schedule::seat_patient(
        &books.db,
        &request_by(FLOW_CLERK, "seat-19m", "seat-19m"),
        &appointment_id,
    )
    .unwrap();
    schedule::check_out(
        &books.db,
        &request_by(FLOW_CLERK, "check-out-19m", "check-out-19m"),
        &appointment_id,
    )
    .unwrap();
    let nineteen_months_later = FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(2026, 11, 10, 12, 0, 0)
        .unwrap();
    books.db.set_clock(Clock::Fixed(nineteen_months_later));
    let report = listed(&books);
    assert_eq!(ids(&report), vec![books.patient_id.as_str()]);
    let row = row_for(&report, &books.patient_id);
    assert_eq!(text(&row.cells[1]), "2025-04-10");
    assert_eq!(text(&row.cells[2]), "Dr. Grace");
}

#[test]
fn a_patient_with_any_outreach_stop_is_left_off_and_resuming_lists_them_again() {
    let mut books = opened();
    books.db.set_clock(Clock::Fixed(
        FixedOffset::west_opt(7 * 3600)
            .unwrap()
            .with_ymd_and_hms(2026, 11, 23, 12, 0, 0)
            .unwrap(),
    ));
    complete_at(
        &books,
        "ada-visit",
        &books.patient_id,
        grace(NORTH, OPERATORY),
        "2024-12-01",
        8,
    );
    let stopped = [
        ("moved", "Mia", OutreachReason::Moved),
        ("deceased", "Dara", OutreachReason::Deceased),
        ("do-not-contact", "Nico", OutreachReason::DoNotContact),
        ("declined", "Dee", OutreachReason::DeclinedRecall),
    ];
    let mut resumed_patient = String::new();
    for (index, (key, first, reason)) in stopped.into_iter().enumerate() {
        let (patient_id, _) = patient_at(&books, key, first, "Stopped", NORTH);
        complete_at(
            &books,
            &format!("{key}-visit"),
            &patient_id,
            grace(NORTH, OPERATORY),
            "2024-12-01",
            9 + index as u32,
        );
        outreach::set_outreach_stop(
            &books.db,
            &request(&format!("{key}-stop"), key),
            &patient_id,
            Some(reason),
        )
        .unwrap();
        if reason == OutreachReason::Moved {
            resumed_patient = patient_id;
        }
    }
    assert_eq!(ids(&listed(&books)), vec![books.patient_id.as_str()]);
    outreach::set_outreach_stop(
        &books.db,
        &request("moved-resume", "moved-resume"),
        &resumed_patient,
        None,
    )
    .unwrap();
    assert_eq!(
        ids(&listed(&books)),
        vec![books.patient_id.as_str(), resumed_patient.as_str()]
    );
}
