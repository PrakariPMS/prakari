use crate::common::*;
use chrono::{FixedOffset, TimeZone};
use prakari::charges;
use prakari::clinical::{self, CompletedProcedure};
use prakari::db::Clock;
use prakari::local_time::LocalRange;
use prakari::patients::{self, NewPatient, NewPerson};
use prakari::referral_sources::{self, ReferralSourceInput};
use prakari::reports::catalog;
use prakari::reports::model::{Cell, Report, ReportError, ReportRequest};
use prakari::schedule::{self, NewAppointment, ResourceSegment};

const NORTH: &str = PRAKARI_OFFICE;
const SOUTH: &str = PRAKARI_CHICAGO_OFFICE;
const DR_A: &str = PRAKARI_PROVIDER;
const DR_B: &str = PRAKARI_OTHER_PROVIDER;
const NORTH_CHAIR: &str = "01JA0000000000000000000701";
const SOUTH_CHAIR: &str = "01JA0000000000000000000702";

fn setup_np_books() -> Books {
    let mut books = books();
    let noon = FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(2026, 11, 20, 12, 0, 0)
        .unwrap();
    books.db.set_clock(Clock::Fixed(noon));
    insert_prakari_provider(&books.db, DR_B);
    execute(
        &books.db,
        "UPDATE provider SET name = 'Dr. Other' WHERE id = ?1",
        [DR_B],
    );
    insert_prakari_chicago_office(&books.db);
    insert_prakari_operatory(&books.db, NORTH_CHAIR, NORTH);
    insert_prakari_operatory(&books.db, SOUTH_CHAIR, SOUTH);
    for (office_id, provider_id) in [(NORTH, DR_A), (NORTH, DR_B), (SOUTH, DR_A)] {
        insert_prakari_provider_office(&books.db, provider_id, office_id, "2020-01-01", None);
        for weekday in 0..7 {
            insert_prakari_availability_rule(
                &books.db,
                &WeeklyRule {
                    office_id,
                    provider_id: Some(provider_id),
                    operatory_id: None,
                    weekday,
                    start_time: "00:00",
                    end_time: "23:00",
                    effective_from: "2020-01-01",
                    effective_to: None,
                },
            );
        }
    }
    for (office_id, operatory_id) in [(NORTH, NORTH_CHAIR), (SOUTH, SOUTH_CHAIR)] {
        for weekday in 0..7 {
            insert_prakari_availability_rule(
                &books.db,
                &WeeklyRule {
                    office_id,
                    provider_id: None,
                    operatory_id: Some(operatory_id),
                    weekday,
                    start_time: "00:00",
                    end_time: "23:00",
                    effective_from: "2020-01-01",
                    effective_to: None,
                },
            );
        }
    }
    books
}

fn patient_with_source(
    books: &Books,
    key: &str,
    first: &str,
    last: &str,
    office_id: &str,
    source_id: Option<&str>,
) -> (String, String) {
    let person_id = patients::create_person(
        &books.db,
        &request(&format!("{key}-p"), key),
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
        &request(&format!("{key}-pt"), key),
        &NewPatient {
            person_id: &person_id,
            practice_id: PRAKARI_PRACTICE,
            home_office_id: office_id,
        },
    )
    .unwrap();
    if let Some(src) = source_id {
        referral_sources::set_patient_referral(
            &books.db,
            &request(&format!("{key}-ref"), key),
            &patient_id,
            Some(src),
            None,
        )
        .unwrap();
    }
    set_responsible(
        &books.db,
        &format!("{key}-resp"),
        &patient_id,
        &person_id,
        "2020-01-01",
    );
    let chart_id = office_chart(&books.db, &patient_id);
    (patient_id, chart_id)
}

#[allow(clippy::too_many_arguments)]
fn book_at(
    books: &Books,
    key: &str,
    patient_id: &str,
    office_id: &str,
    operatory_id: &str,
    provider_id: &str,
    day: &str,
    hour: u32,
    completed: bool,
) -> String {
    let starts = format!("{day}T{hour:02}:00:00");
    let ends = format!("{day}T{:02}:00:00", hour + 1);
    let range = LocalRange {
        starts_local: Some(&starts),
        ends_local: Some(&ends),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    let id = schedule::book_appointment(
        &books.db,
        &request(key, key),
        &NewAppointment {
            patient_id,
            office_id,
            visit: range,
            operatory: Some(ResourceSegment {
                resource_id: operatory_id,
                range,
            }),
            dentist: Some(ResourceSegment {
                resource_id: provider_id,
                range,
            }),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap()
    .appointment_id;
    if completed {
        execute(
            &books.db,
            "UPDATE appointment SET status = 'completed' WHERE id = ?1",
            [&id],
        );
    }
    id
}

fn post_fee(
    books: &Books,
    key: &str,
    chart_id: &str,
    office_id: &str,
    provider_id: &str,
    on: &str,
    fee_cents: i64,
) {
    execute(
        &books.db,
        "UPDATE fee SET amount_cents = ?1 WHERE fee_schedule_id = ?2 AND procedure_code_id = ?3",
        rusqlite::params![fee_cents, PRACTICE_SCHEDULE, CODE],
    );
    let proc_id = clinical::complete_procedure(
        &books.db,
        &request(&format!("{key}-comp"), key),
        &CompletedProcedure {
            chart_id,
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
    charges::post_charge(&books.db, &request(&format!("{key}-chg"), key), &proc_id).unwrap();
}

fn run_np(books: &Books, request: &ReportRequest) -> Report {
    catalog::run_report(&books.db, &READER, "new_patients", request).unwrap()
}

#[test]
fn new_patients_reports_production_avg_pre_appointment_and_group_by_provider() {
    let mut books = setup_np_books();
    let web_src_id = referral_sources::set_referral_source(
        &books.db,
        &request("src-web", "src-web"),
        &ReferralSourceInput {
            id: None,
            name: "Web Search",
            retired: false,
        },
    )
    .unwrap();

    // Returning patient (first completed in Oct, 2nd visit in Nov) -> NOT a Nov new patient!
    let (ret_id, ret_chart) =
        patient_with_source(&books, "ret", "Ray", "Return", NORTH, Some(&web_src_id));
    book_at(
        &books,
        "ret-oct",
        &ret_id,
        NORTH,
        NORTH_CHAIR,
        DR_A,
        "2026-10-05",
        9,
        true,
    );
    book_at(
        &books,
        "ret-nov",
        &ret_id,
        NORTH,
        NORTH_CHAIR,
        DR_A,
        "2026-11-10",
        9,
        true,
    );
    post_fee(
        &books,
        "ret-fee",
        &ret_chart,
        NORTH,
        DR_A,
        "2026-11-10",
        50_000,
    );

    // New patient 1: Web Search, DR_A, first visit 2026-11-05, pre-appointed on 2026-11-05, $200 net.
    let (np1_id, np1_chart) =
        patient_with_source(&books, "np1", "Nina", "One", NORTH, Some(&web_src_id));
    books.db.set_clock(Clock::Fixed(
        FixedOffset::west_opt(7 * 3600)
            .unwrap()
            .with_ymd_and_hms(2026, 11, 5, 10, 0, 0)
            .unwrap(),
    ));
    book_at(
        &books,
        "np1-v1",
        &np1_id,
        NORTH,
        NORTH_CHAIR,
        DR_A,
        "2026-11-05",
        9,
        true,
    );
    book_at(
        &books,
        "np1-fu",
        &np1_id,
        NORTH,
        NORTH_CHAIR,
        DR_A,
        "2026-12-10",
        9,
        false,
    );
    post_fee(
        &books,
        "np1-fee",
        &np1_chart,
        NORTH,
        DR_A,
        "2026-11-05",
        20_000,
    );

    // New patient 2: Web Search, DR_B, first visit 2026-11-06, follow-up booked LATER on 2026-11-12 -> NOT pre-appointed, $100 net.
    let (np2_id, np2_chart) =
        patient_with_source(&books, "np2", "Noah", "Two", NORTH, Some(&web_src_id));
    books.db.set_clock(Clock::Fixed(
        FixedOffset::west_opt(7 * 3600)
            .unwrap()
            .with_ymd_and_hms(2026, 11, 6, 10, 0, 0)
            .unwrap(),
    ));
    book_at(
        &books,
        "np2-v1",
        &np2_id,
        NORTH,
        NORTH_CHAIR,
        DR_B,
        "2026-11-06",
        9,
        true,
    );
    post_fee(
        &books,
        "np2-fee",
        &np2_chart,
        NORTH,
        DR_B,
        "2026-11-06",
        10_000,
    );
    books.db.set_clock(Clock::Fixed(
        FixedOffset::west_opt(7 * 3600)
            .unwrap()
            .with_ymd_and_hms(2026, 11, 12, 10, 0, 0)
            .unwrap(),
    ));
    book_at(
        &books,
        "np2-fu",
        &np2_id,
        NORTH,
        NORTH_CHAIR,
        DR_B,
        "2026-12-15",
        9,
        false,
    );

    // New patient 3: No source, DR_A, $150 net, not pre-appointed.
    let (np3_id, np3_chart) = patient_with_source(&books, "np3", "Nora", "None", NORTH, None);
    books.db.set_clock(Clock::Fixed(
        FixedOffset::west_opt(7 * 3600)
            .unwrap()
            .with_ymd_and_hms(2026, 11, 8, 10, 0, 0)
            .unwrap(),
    ));
    book_at(
        &books,
        "np3-v1",
        &np3_id,
        NORTH,
        NORTH_CHAIR,
        DR_A,
        "2026-11-08",
        9,
        true,
    );
    post_fee(
        &books,
        "np3-fee",
        &np3_chart,
        NORTH,
        DR_A,
        "2026-11-08",
        15_000,
    );

    // South office newcomer excluded when filtering to NORTH.
    let (sth_id, _) = patient_with_source(&books, "sth", "Sam", "South", SOUTH, Some(&web_src_id));
    book_at(
        &books,
        "sth-v1",
        &sth_id,
        SOUTH,
        SOUTH_CHAIR,
        DR_A,
        "2026-11-09",
        9,
        true,
    );

    let req = ReportRequest {
        from: Some(date("2026-11-01")),
        to: Some(date("2026-11-30")),
        office_id: Some(NORTH.to_string()),
        ..ReportRequest::default()
    };
    let by_source = run_np(&books, &req);
    assert_eq!(by_source.rows.len(), 2);
    assert_eq!(
        by_source.rows[0].cells,
        vec![
            Cell::Text("Web Search".to_string()),
            Cell::Number(2),
            Cell::Number(30_000),
            Cell::Number(15_000),
            Cell::Number(1),
            Cell::Number(5_000),
        ]
    );
    assert_eq!(
        by_source.rows[1].cells,
        vec![
            Cell::Text("Not recorded".to_string()),
            Cell::Number(1),
            Cell::Number(15_000),
            Cell::Number(15_000),
            Cell::Number(0),
            Cell::Number(0),
        ]
    );
    assert_eq!(
        by_source.totals,
        Some(vec![
            Cell::Empty,
            Cell::Number(3),
            Cell::Number(45_000),
            Cell::Number(15_000),
            Cell::Number(1),
            Cell::Number(3_333),
        ])
    );

    // Group by provider + drill.
    let by_prov = run_np(
        &books,
        &ReportRequest {
            group_by: Some("provider".to_string()),
            ..req.clone()
        },
    );
    assert_eq!(by_prov.rows.len(), 2);
    let dra_row = by_prov.rows.iter().find(|r| r.key == DR_A).unwrap();
    assert_eq!(dra_row.cells[1], Cell::Number(2));
    assert_eq!(dra_row.cells[2], Cell::Number(35_000));
    assert_eq!(dra_row.cells[4], Cell::Number(1));

    let drilled_prov = run_np(
        &books,
        &ReportRequest {
            group_by: Some("provider".to_string()),
            drill: Some(format!("provider:{DR_B}")),
            ..req.clone()
        },
    );
    assert!(drilled_prov.drilled);
    assert_eq!(drilled_prov.rows.len(), 1);
    assert_eq!(
        drilled_prov.rows[0].cells[2],
        Cell::Text("Dr. Other".to_string())
    );
    assert_eq!(drilled_prov.rows[0].cells[3], Cell::Number(10_000));
    assert_eq!(drilled_prov.rows[0].cells[4], Cell::Text("No".to_string()));

    let bad_group = catalog::run_report(
        &books.db,
        &READER,
        "new_patients",
        &ReportRequest {
            group_by: Some("bogus".to_string()),
            ..req
        },
    );
    assert!(matches!(bad_group, Err(ReportError::Invalid("group_by"))));
}
