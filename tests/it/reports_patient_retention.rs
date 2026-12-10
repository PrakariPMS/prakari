use crate::common::*;
use chrono::{FixedOffset, TimeZone};
use prakari::commands::Reader;
use prakari::db::Clock;
use prakari::local_time::LocalRange;
use prakari::outreach::{self, OutreachReason};
use prakari::patients::{self, NewPatient, NewPerson};
use prakari::permissions::Permission;
use prakari::reports::catalog;
use prakari::reports::model::{AppliedFilter, Cell, Report, ReportError, ReportRequest};
use prakari::schedule::{self, NewAppointment, ResourceSegment};

const NORTH: &str = PRAKARI_OFFICE;
const SOUTH: &str = PRAKARI_CHICAGO_OFFICE;
const DR_A: &str = PRAKARI_PROVIDER;
const DR_B: &str = PRAKARI_OTHER_PROVIDER;
const NORTH_CHAIR: &str = "01JA0000000000000000000601";
const SOUTH_CHAIR: &str = "01JA0000000000000000000602";
const NORTH_ONLY: &str = "01JA0000000000000000000691";
const SCHEDULE_ONLY: &str = "01JA0000000000000000000692";

fn retention_books() -> Books {
    let mut books = books();
    let noon = FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(2026, 11, 15, 12, 0, 0)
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

fn patient_at(books: &Books, key: &str, first: &str, last: &str, office_id: &str) -> String {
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
    patients::create_patient(
        &books.db,
        &request(&format!("{key}-pt"), key),
        &NewPatient {
            person_id: &person_id,
            practice_id: PRAKARI_PRACTICE,
            home_office_id: office_id,
        },
    )
    .unwrap()
}

#[allow(clippy::too_many_arguments)]
fn visit(
    books: &Books,
    key: &str,
    patient_id: &str,
    office_id: &str,
    operatory_id: &str,
    provider_id: &str,
    day: &str,
    completed: bool,
) -> String {
    let starts = format!("{day}T09:00:00");
    let ends = format!("{day}T10:00:00");
    let range = LocalRange {
        starts_local: Some(&starts),
        ends_local: Some(&ends),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    let appt_id = schedule::book_appointment(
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
            [&appt_id],
        );
    }
    appt_id
}

fn run_retention(books: &Books, reader: &Reader, request: &ReportRequest) -> Report {
    catalog::run_report(&books.db, reader, "patient_retention", request).unwrap()
}

#[test]
fn patient_retention_segments_non_overlapping_cohorts_departures_and_provider_switches() {
    let books = retention_books();

    // Today is 2026-11-15:
    // Active cutoff: 2025-11-15; Danger cutoff: 2025-05-15.
    // 1. Active & provider switch (prior DR_A 2025-10-01, latest DR_B 2026-10-10 + future visit)
    let switched_pat = patient_at(&books, "sw", "Alice", "Switch", NORTH);
    visit(
        &books,
        "sw-1",
        &switched_pat,
        NORTH,
        NORTH_CHAIR,
        DR_A,
        "2025-10-01",
        true,
    );
    visit(
        &books,
        "sw-2",
        &switched_pat,
        NORTH,
        NORTH_CHAIR,
        DR_B,
        "2026-10-10",
        true,
    );
    visit(
        &books,
        "sw-fut",
        &switched_pat,
        NORTH,
        NORTH_CHAIR,
        DR_B,
        "2026-12-01",
        false,
    );

    // 2. Active boundary (exact 12m ago: 2025-11-15) with DeclinedRecall — NOT departed!
    let declined_pat = patient_at(&books, "dec", "Bob", "Decliner", NORTH);
    visit(
        &books,
        "dec-1",
        &declined_pat,
        NORTH,
        NORTH_CHAIR,
        DR_A,
        "2025-11-15",
        true,
    );
    outreach::set_outreach_stop(
        &books.db,
        &request("dec-stop", "dec-stop"),
        &declined_pat,
        Some(OutreachReason::DeclinedRecall),
    )
    .unwrap();

    // 3. Danger zone (2025-07-01: between 12 and 18 months ago)
    let danger_pat = patient_at(&books, "dng", "Cara", "Danger", NORTH);
    visit(
        &books,
        "dng-1",
        &danger_pat,
        NORTH,
        NORTH_CHAIR,
        DR_A,
        "2025-07-01",
        true,
    );

    // 4. Lapsed (>18 months: 2025-02-01)
    let lapsed_pat = patient_at(&books, "lap", "Dan", "Lapsed", NORTH);
    visit(
        &books,
        "lap-1",
        &lapsed_pat,
        NORTH,
        NORTH_CHAIR,
        DR_A,
        "2025-02-01",
        true,
    );

    // 5. Confirmed departure (Moved) — excluded from active/danger/lapsed even with recent visit.
    let moved_pat = patient_at(&books, "mov", "Eve", "Moved", NORTH);
    visit(
        &books,
        "mov-1",
        &moved_pat,
        NORTH,
        NORTH_CHAIR,
        DR_A,
        "2026-09-01",
        true,
    );
    outreach::set_outreach_stop(
        &books.db,
        &request("mov-stop", "mov-stop"),
        &moved_pat,
        Some(OutreachReason::Moved),
    )
    .unwrap();

    // 6. Merged / entered-in-error / never-seen living patients & South office patient excluded from North.
    let err_pat = patient_at(&books, "err", "Err", "Patient", NORTH);
    visit(
        &books,
        "err-1",
        &err_pat,
        NORTH,
        NORTH_CHAIR,
        DR_A,
        "2026-09-05",
        true,
    );
    execute(
        &books.db,
        "UPDATE patient SET record_state = 'entered_in_error' WHERE id = ?1",
        [&err_pat],
    );
    let _never_pat = patient_at(&books, "nev", "Ned", "NeverSeen", NORTH);
    let south_pat = patient_at(&books, "sth", "Sam", "South", SOUTH);
    visit(
        &books,
        "sth-1",
        &south_pat,
        SOUTH,
        SOUTH_CHAIR,
        DR_A,
        "2026-09-10",
        true,
    );

    let north_req = ReportRequest {
        office_id: Some(NORTH.to_string()),
        ..ReportRequest::default()
    };
    let report = run_retention(&books, &READER, &north_req);
    assert_eq!(report.rows.len(), 5);
    assert_eq!(
        report.rows[0].cells,
        vec![
            Cell::Text("Active (0–12 mo)".to_string()),
            Cell::Number(2),
            Cell::Number(5000),
            Cell::Number(1),
        ]
    );
    assert_eq!(
        report.rows[1].cells,
        vec![
            Cell::Text("Due / danger zone (12–18 mo)".to_string()),
            Cell::Number(1),
            Cell::Number(2500),
            Cell::Number(0),
        ]
    );
    assert_eq!(
        report.rows[2].cells,
        vec![
            Cell::Text("Lapsed (>18 mo)".to_string()),
            Cell::Number(1),
            Cell::Number(2500),
            Cell::Number(0),
        ]
    );
    assert_eq!(
        report.rows[3].cells,
        vec![
            Cell::Text("Confirmed departures".to_string()),
            Cell::Number(1),
            Cell::Empty,
            Cell::Number(0),
        ]
    );
    assert_eq!(
        report.rows[4].cells,
        vec![
            Cell::Text("Intra-practice provider switch".to_string()),
            Cell::Number(1),
            Cell::Empty,
            Cell::Number(1),
        ]
    );
    assert_eq!(
        report.totals,
        Some(vec![
            Cell::Empty,
            Cell::Number(4),
            Cell::Number(10_000),
            Cell::Number(1),
        ])
    );

    // Drill into active verifies DeclinedRecall status note & future visit date.
    let active_drill = run_retention(
        &books,
        &READER,
        &ReportRequest {
            drill: Some("bucket:active".to_string()),
            ..north_req.clone()
        },
    );
    assert!(active_drill.drilled);
    assert_eq!(active_drill.rows.len(), 2);
    let dec_row = active_drill
        .rows
        .iter()
        .find(|r| r.key == declined_pat)
        .unwrap();
    assert_eq!(dec_row.cells[5], Cell::Text("Declined recall".to_string()));
    let sw_row = active_drill
        .rows
        .iter()
        .find(|r| r.key == switched_pat)
        .unwrap();
    assert_eq!(sw_row.cells[4], Cell::Text("2026-12-01".to_string()));

    // Provider filter narrows to latest completed visit with DR_B -> only switched_pat.
    let dr_b_report = run_retention(
        &books,
        &READER,
        &ReportRequest {
            provider_id: Some(DR_B.to_string()),
            ..north_req.clone()
        },
    );
    assert_eq!(
        dr_b_report.filters,
        vec![AppliedFilter {
            name: "provider_id".to_string(),
            value: DR_B.to_string(),
            label: "Dr. Other".to_string(),
        }]
    );
    assert_eq!(dr_b_report.rows[0].cells[1], Cell::Number(1));
    assert_eq!(dr_b_report.rows[1].cells[1], Cell::Number(0));
    assert_eq!(dr_b_report.rows[2].cells[1], Cell::Number(0));

    // Unknown drill token and missing permission refused.
    let bad_drill = catalog::run_report(
        &books.db,
        &READER,
        "patient_retention",
        &ReportRequest {
            drill: Some("bucket:unknown".to_string()),
            ..ReportRequest::default()
        },
    );
    assert!(matches!(bad_drill, Err(ReportError::Invalid("drill"))));

    insert_user(&books.db, SCHEDULE_ONLY, "Schedule Only");
    create_role(
        &books.db,
        SCHEDULE_ONLY,
        "Schedule Only",
        &[Permission::ScheduleView],
    );
    assign_role(&books.db, SCHEDULE_ONLY, SCHEDULE_ONLY, None);
    let denied = catalog::run_report(
        &books.db,
        &Reader {
            user_id: SCHEDULE_ONLY,
        },
        "patient_retention",
        &ReportRequest::default(),
    );
    assert!(denied.is_err());

    insert_user(&books.db, NORTH_ONLY, "North Only");
    create_role(
        &books.db,
        NORTH_ONLY,
        "North Only",
        &[Permission::ReportProduction],
    );
    assign_role(&books.db, NORTH_ONLY, NORTH_ONLY, Some(NORTH));
    let north_only_report = run_retention(
        &books,
        &Reader {
            user_id: NORTH_ONLY,
        },
        &ReportRequest::default(),
    );
    assert_eq!(north_only_report.rows[0].cells[1], Cell::Number(2));
}
