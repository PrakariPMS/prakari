use crate::common::*;
use chrono::{Duration, NaiveDateTime};
use prakari::commands::Reader;
use prakari::db::Clock;
use prakari::local_time::LocalRange;
use prakari::permissions::Permission;
use prakari::reports::catalog;
use prakari::reports::model::{
    Cell, Column, ColumnKind, Definition, Period, Report, ReportRequest, Row,
};
use prakari::schedule::{self, NewAppointment, Placement, ResourceSegment};

const CHAIR_ONE: &str = "01JA0000000000000000000302";
const CHAIR_TWO: &str = "01JA0000000000000000000301";
const CHICAGO_CHAIR: &str = "01JA0000000000000000000303";
const URGENT: &str = "01JA0000000000000000000201";
const EXAM: &str = "01JA0000000000000000000202";
const MISNAMED: &str = "01JA0000000000000000000203";
const HYGIENIST: &str = "01JA0000000000000000000251";
const NORTH: &str = PRAKARI_OFFICE;
const SOUTH: &str = PRAKARI_CHICAGO_OFFICE;
const GRACE: &str = PRAKARI_PROVIDER;
const RAO: &str = PRAKARI_OTHER_PROVIDER;
const NORTH_ONLY: &str = "01JA0000000000000000000293";
const NOV_3: &str = "2026-11-03";
const NOV_4: &str = "2026-11-04";
const NOV_30: &str = "2026-11-30";
const DEC_1: &str = "2026-12-01";
const DEC_5: &str = "2026-12-05";
const EMERGENCY_TERM: &str = "Emergency visit";
const EMERGENCY_TEXT: &str = "A visit whose appointment type is flagged as an emergency; ordinary scheduled work is not listed.";
const PERIOD_TERM: &str = "Period";
const PERIOD_TEXT: &str = "By the office-local date the visit starts.";
const LEFT_OUT_TERM: &str = "Left out";
const LEFT_OUT_TEXT: &str = "Cancelled visits and visits replaced by a rebooking.";

struct Clinic {
    books: Books,
}

struct Booked<'a> {
    key: &'a str,
    patient_id: &'a str,
    office_id: &'a str,
    chair: &'a str,
    dentist_id: &'a str,
    hygienist_id: Option<&'a str>,
    start: String,
    end: String,
    appointment_type_id: Option<&'a str>,
}

fn clinic() -> Clinic {
    let books = books();
    let db = &books.db;
    insert_prakari_provider(db, RAO);
    execute(
        db,
        "UPDATE provider SET name = 'Dr. Rao' WHERE id = ?1",
        [RAO],
    );
    insert_prakari_provider(db, HYGIENIST);
    execute(
        db,
        "UPDATE provider SET name = 'Hyg Maya', provider_role = 'hygienist' WHERE id = ?1",
        [HYGIENIST],
    );
    for provider_id in [GRACE, RAO, HYGIENIST] {
        insert_prakari_provider_office(db, provider_id, NORTH, "2026-01-01", None);
    }
    insert_prakari_chicago_office(db);
    for provider_id in [GRACE, RAO] {
        insert_prakari_provider_office(db, provider_id, SOUTH, "2026-01-01", None);
    }
    for (id, office_id, name) in [
        (CHAIR_ONE, NORTH, "Chair 1"),
        (CHAIR_TWO, NORTH, "Chair 2"),
        (CHICAGO_CHAIR, SOUTH, "Chicago 1"),
    ] {
        insert_prakari_operatory(db, id, office_id);
        execute(
            db,
            "UPDATE operatory SET name = ?1 WHERE id = ?2",
            [name, id],
        );
    }
    for (office_id, provider_id, operatory_id) in [
        (NORTH, Some(GRACE), None),
        (NORTH, Some(RAO), None),
        (NORTH, Some(HYGIENIST), None),
        (NORTH, None, Some(CHAIR_ONE)),
        (NORTH, None, Some(CHAIR_TWO)),
        (SOUTH, Some(GRACE), None),
        (SOUTH, Some(RAO), None),
        (SOUTH, None, Some(CHICAGO_CHAIR)),
    ] {
        for weekday in 0..7 {
            insert_prakari_availability_rule(
                db,
                &WeeklyRule {
                    office_id,
                    provider_id,
                    operatory_id,
                    weekday,
                    start_time: "00:00",
                    end_time: "23:59",
                    effective_from: "2026-01-01",
                    effective_to: None,
                },
            );
        }
    }
    for (id, name, flagged) in [
        (URGENT, "Urgent care", 1),
        (EXAM, "Exam", 0),
        (MISNAMED, "Emergency", 0),
    ] {
        execute(
            db,
            "INSERT INTO appointment_type (id, practice_id, name, color, is_emergency) \
             VALUES (?1, ?2, ?3, '#fde8ea', ?4)",
            rusqlite::params![id, PRAKARI_PRACTICE, name, flagged],
        );
    }
    Clinic { books }
}

fn wall(day: &str, time: &str) -> String {
    format!("{day}T{time}:00")
}

fn range<'a>(start: &'a str, end: &'a str) -> LocalRange<'a> {
    LocalRange {
        starts_local: Some(start),
        ends_local: Some(end),
        start_utc_offset: None,
        end_utc_offset: None,
    }
}

fn segment<'a>(resource_id: &'a str, start: &'a str, end: &'a str) -> ResourceSegment<'a> {
    ResourceSegment {
        resource_id,
        range: range(start, end),
    }
}

fn book(clinic: &Clinic, booked: Booked<'_>) -> String {
    schedule::book_appointment(
        &clinic.books.db,
        &request(booked.key, booked.key),
        &NewAppointment {
            patient_id: booked.patient_id,
            office_id: booked.office_id,
            visit: range(&booked.start, &booked.end),
            operatory: Some(segment(booked.chair, &booked.start, &booked.end)),
            dentist: Some(segment(booked.dentist_id, &booked.start, &booked.end)),
            hygienist: booked
                .hygienist_id
                .map(|id| segment(id, &booked.start, &booked.end)),
            appointment_type_id: booked.appointment_type_id,
        },
    )
    .unwrap()
    .appointment_id
}

fn place<'a>(chair: &'a str, provider_id: &'a str, start: &'a str, end: &'a str) -> Placement<'a> {
    Placement {
        visit: range(start, end),
        operatory: Some(segment(chair, start, end)),
        dentist: Some(segment(provider_id, start, end)),
        hygienist: None,
    }
}

fn run(clinic: &Clinic, reader: &Reader, request: ReportRequest) -> Report {
    catalog::run_report(&clinic.books.db, reader, "emergency_visits", &request).unwrap()
}

fn stored_local(db: &prakari::db::Db, appointment_id: &str) -> String {
    db.conn()
        .query_row(
            "SELECT starts_local FROM appointment WHERE id = ?1",
            [appointment_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn stored_start_utc(db: &prakari::db::Db, appointment_id: &str) -> NaiveDateTime {
    let text: String = db
        .conn()
        .query_row(
            "SELECT starts_local || start_utc_offset FROM appointment WHERE id = ?1",
            [appointment_id],
            |row| row.get(0),
        )
        .unwrap();
    chrono::DateTime::parse_from_rfc3339(&text)
        .unwrap()
        .naive_utc()
}

fn utc(text: &str) -> NaiveDateTime {
    NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S").unwrap()
}

fn text(value: &str) -> Cell {
    Cell::Text(value.to_string())
}

fn column(key: &str, label: &str, kind: ColumnKind, phi: bool) -> Column {
    Column {
        key: key.to_string(),
        label: label.to_string(),
        kind,
        basis: None,
        phi,
    }
}

fn row(appointment_id: &str, patient_id: &str, cells: Vec<Cell>) -> Row {
    Row {
        key: appointment_id.to_string(),
        cells,
        drill: None,
        patient_id: Some(patient_id.to_string()),
    }
}

fn expected_totals(count: i64) -> Option<Vec<Cell>> {
    Some(vec![
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
        Cell::Empty,
        Cell::Number(count),
    ])
}

#[test]
fn only_visits_of_a_flagged_type_are_listed_and_a_type_named_emergency_but_not_flagged_is_not() {
    let clinic = clinic();
    let ada = clinic.books.patient_id.clone();
    let (bea, _) = new_patient(&clinic.books.db, "bea", "Bea", "Hopper");
    let (carl, _) = new_patient(&clinic.books.db, "carl", "Carl", "Gauss");
    let flagged = book(
        &clinic,
        Booked {
            key: "flagged",
            patient_id: &ada,
            office_id: NORTH,
            chair: CHAIR_ONE,
            dentist_id: GRACE,
            hygienist_id: None,
            start: wall(NOV_4, "09:30"),
            end: wall(NOV_4, "10:00"),
            appointment_type_id: Some(URGENT),
        },
    );
    book(
        &clinic,
        Booked {
            key: "ordinary",
            patient_id: &bea,
            office_id: NORTH,
            chair: CHAIR_TWO,
            dentist_id: RAO,
            hygienist_id: None,
            start: wall(NOV_4, "10:15"),
            end: wall(NOV_4, "10:45"),
            appointment_type_id: Some(EXAM),
        },
    );
    book(
        &clinic,
        Booked {
            key: "misnamed",
            patient_id: &carl,
            office_id: NORTH,
            chair: CHAIR_ONE,
            dentist_id: GRACE,
            hygienist_id: None,
            start: wall(NOV_4, "11:00"),
            end: wall(NOV_4, "11:30"),
            appointment_type_id: Some(MISNAMED),
        },
    );
    let report = run(&clinic, &READER, ReportRequest::default());
    assert_eq!(report.name, "emergency_visits");
    assert_eq!(report.title, "Emergency visits");
    assert_eq!(report.generated_at, clinic.books.db.now_utc());
    assert_eq!(
        report.period,
        Some(Period {
            from: date("2026-11-01"),
            to: date("2026-11-30"),
            label: "Nov 1 to Nov 30, 2026".to_string(),
        })
    );
    assert_eq!(report.office_id, None);
    assert!(report.filters.is_empty());
    assert_eq!(
        report.columns,
        vec![
            column("date", "Date", ColumnKind::Date, false),
            column("time", "Time", ColumnKind::Text, false),
            column("patient", "Patient", ColumnKind::Text, true),
            column("provider", "Provider", ColumnKind::Text, false),
            column("chair", "Chair", ColumnKind::Text, false),
            column("status", "Status", ColumnKind::Text, false),
            column("visits", "Visits", ColumnKind::Count, false),
        ]
    );
    assert_eq!(
        report.rows,
        vec![row(
            &flagged,
            &ada,
            vec![
                text(NOV_4),
                text("9:30 AM"),
                text("Ada Lovelace"),
                text("Dr. Grace"),
                text("Chair 1"),
                text("Scheduled"),
                Cell::Number(1),
            ],
        )]
    );
    assert_eq!(report.totals, expected_totals(1));
    assert_eq!(report.totals_drill, None);
    assert_eq!(
        report.definitions,
        vec![
            Definition {
                term: EMERGENCY_TERM.to_string(),
                text: EMERGENCY_TEXT.to_string(),
            },
            Definition {
                term: PERIOD_TERM.to_string(),
                text: PERIOD_TEXT.to_string(),
            },
            Definition {
                term: LEFT_OUT_TERM.to_string(),
                text: LEFT_OUT_TEXT.to_string(),
            },
        ]
    );
    assert!(!report.drilled);
}

#[test]
fn cancelled_and_replaced_emergency_visits_are_left_out_and_a_no_show_reads_no_show() {
    let clinic = clinic();
    let db = &clinic.books.db;
    let ada = clinic.books.patient_id.clone();
    let (bea, _) = new_patient(db, "bea", "Bea", "Hopper");
    let (carl, _) = new_patient(db, "carl", "Carl", "Gauss");
    let (dana, _) = new_patient(db, "dana", "Dana", "Curie");
    let (eli, _) = new_patient(db, "eli", "Eli", "Noether");
    let scheduled = book(
        &clinic,
        Booked {
            key: "scheduled",
            patient_id: &ada,
            office_id: NORTH,
            chair: CHAIR_ONE,
            dentist_id: GRACE,
            hygienist_id: None,
            start: wall(NOV_4, "09:00"),
            end: wall(NOV_4, "09:30"),
            appointment_type_id: Some(URGENT),
        },
    );
    let completed = book(
        &clinic,
        Booked {
            key: "completed",
            patient_id: &bea,
            office_id: NORTH,
            chair: CHAIR_TWO,
            dentist_id: RAO,
            hygienist_id: None,
            start: wall(NOV_4, "10:00"),
            end: wall(NOV_4, "10:30"),
            appointment_type_id: Some(URGENT),
        },
    );
    let no_show = book(
        &clinic,
        Booked {
            key: "no-show",
            patient_id: &carl,
            office_id: NORTH,
            chair: CHAIR_ONE,
            dentist_id: GRACE,
            hygienist_id: None,
            start: wall(NOV_3, "20:00"),
            end: wall(NOV_3, "20:30"),
            appointment_type_id: Some(URGENT),
        },
    );
    let cancelled = book(
        &clinic,
        Booked {
            key: "cancelled",
            patient_id: &dana,
            office_id: NORTH,
            chair: CHAIR_TWO,
            dentist_id: RAO,
            hygienist_id: None,
            start: wall(NOV_4, "13:00"),
            end: wall(NOV_4, "13:30"),
            appointment_type_id: Some(URGENT),
        },
    );
    let replaced = book(
        &clinic,
        Booked {
            key: "replaced",
            patient_id: &eli,
            office_id: NORTH,
            chair: CHAIR_ONE,
            dentist_id: GRACE,
            hygienist_id: None,
            start: wall(NOV_4, "14:00"),
            end: wall(NOV_4, "14:30"),
            appointment_type_id: Some(URGENT),
        },
    );
    execute(
        db,
        "UPDATE appointment SET status = 'completed' WHERE id = ?1",
        [&completed],
    );
    schedule::mark_no_show(db, &request("mark-no-show", "hash"), &no_show).unwrap();
    schedule::cancel_appointment(db, &request("cancel", "hash"), &cancelled).unwrap();
    let moved_start = wall(DEC_5, "09:00");
    let moved_end = wall(DEC_5, "09:30");
    schedule::rebook_appointment(
        db,
        &request("rebook", "hash"),
        &replaced,
        &place(CHAIR_ONE, GRACE, &moved_start, &moved_end),
    )
    .unwrap();
    execute(
        db,
        "UPDATE appointment SET status = 'scheduled' WHERE id = ?1",
        [&replaced],
    );
    let report = run(&clinic, &READER, ReportRequest::default());
    assert_eq!(
        report.rows,
        vec![
            row(
                &no_show,
                &carl,
                vec![
                    text(NOV_3),
                    text("8:00 PM"),
                    text("Carl Gauss"),
                    text("Dr. Grace"),
                    text("Chair 1"),
                    text("No-show"),
                    Cell::Number(1),
                ],
            ),
            row(
                &scheduled,
                &ada,
                vec![
                    text(NOV_4),
                    text("9:00 AM"),
                    text("Ada Lovelace"),
                    text("Dr. Grace"),
                    text("Chair 1"),
                    text("Scheduled"),
                    Cell::Number(1),
                ],
            ),
            row(
                &completed,
                &bea,
                vec![
                    text(NOV_4),
                    text("10:00 AM"),
                    text("Bea Hopper"),
                    text("Dr. Rao"),
                    text("Chair 2"),
                    text("Completed"),
                    Cell::Number(1),
                ],
            ),
        ]
    );
    assert_eq!(report.totals, expected_totals(3));
}

#[test]
fn the_period_is_the_office_local_start_date() {
    let clinic = clinic();
    let db = &clinic.books.db;
    let ada = clinic.books.patient_id.clone();
    let (bea, _) = new_patient(db, "bea", "Bea", "Hopper");
    let late_nov = book(
        &clinic,
        Booked {
            key: "late-nov",
            patient_id: &ada,
            office_id: NORTH,
            chair: CHAIR_ONE,
            dentist_id: GRACE,
            hygienist_id: None,
            start: wall(NOV_30, "23:30"),
            end: wall(NOV_30, "23:55"),
            appointment_type_id: Some(URGENT),
        },
    );
    let early_dec = book(
        &clinic,
        Booked {
            key: "early-dec",
            patient_id: &bea,
            office_id: NORTH,
            chair: CHAIR_TWO,
            dentist_id: RAO,
            hygienist_id: None,
            start: wall(DEC_1, "00:15"),
            end: wall(DEC_1, "00:45"),
            appointment_type_id: Some(URGENT),
        },
    );
    assert_eq!(stored_local(db, &late_nov), "2026-11-30T23:30:00");
    assert_eq!(stored_start_utc(db, &late_nov), utc("2026-12-01T06:30:00"));
    assert_eq!(stored_local(db, &early_dec), "2026-12-01T00:15:00");
    assert_eq!(stored_start_utc(db, &early_dec), utc("2026-12-01T07:15:00"));
    let november = run(
        &clinic,
        &READER,
        ReportRequest {
            from: Some(date("2026-11-01")),
            to: Some(date("2026-11-30")),
            ..ReportRequest::default()
        },
    );
    assert_eq!(
        november.rows,
        vec![row(
            &late_nov,
            &ada,
            vec![
                text(NOV_30),
                text("11:30 PM"),
                text("Ada Lovelace"),
                text("Dr. Grace"),
                text("Chair 1"),
                text("Scheduled"),
                Cell::Number(1),
            ],
        )]
    );
    assert_eq!(november.totals, expected_totals(1));
    let december = run(
        &clinic,
        &READER,
        ReportRequest {
            from: Some(date("2026-12-01")),
            to: Some(date("2026-12-31")),
            ..ReportRequest::default()
        },
    );
    assert_eq!(
        december.rows,
        vec![row(
            &early_dec,
            &bea,
            vec![
                text(DEC_1),
                text("12:15 AM"),
                text("Bea Hopper"),
                text("Dr. Rao"),
                text("Chair 2"),
                text("Scheduled"),
                Cell::Number(1),
            ],
        )]
    );
    assert_eq!(december.totals, expected_totals(1));
}

#[test]
fn the_total_counts_the_rows() {
    let clinic = clinic();
    let db = &clinic.books.db;
    let ada = clinic.books.patient_id.clone();
    let (bea, _) = new_patient(db, "bea", "Bea", "Hopper");
    let (carl, _) = new_patient(db, "carl", "Carl", "Gauss");
    let (dana, _) = new_patient(db, "dana", "Dana", "Curie");
    let first = book(
        &clinic,
        Booked {
            key: "first",
            patient_id: &ada,
            office_id: NORTH,
            chair: CHAIR_ONE,
            dentist_id: GRACE,
            hygienist_id: Some(HYGIENIST),
            start: wall(NOV_4, "09:00"),
            end: wall(NOV_4, "09:30"),
            appointment_type_id: Some(URGENT),
        },
    );
    let second = book(
        &clinic,
        Booked {
            key: "second",
            patient_id: &bea,
            office_id: NORTH,
            chair: CHAIR_TWO,
            dentist_id: RAO,
            hygienist_id: None,
            start: wall(NOV_4, "12:00"),
            end: wall(NOV_4, "12:30"),
            appointment_type_id: Some(URGENT),
        },
    );
    let third = book(
        &clinic,
        Booked {
            key: "third",
            patient_id: &carl,
            office_id: NORTH,
            chair: CHAIR_ONE,
            dentist_id: GRACE,
            hygienist_id: None,
            start: wall(NOV_4, "15:15"),
            end: wall(NOV_4, "15:45"),
            appointment_type_id: Some(URGENT),
        },
    );
    book(
        &clinic,
        Booked {
            key: "unlisted",
            patient_id: &dana,
            office_id: NORTH,
            chair: CHAIR_TWO,
            dentist_id: RAO,
            hygienist_id: None,
            start: wall(NOV_4, "16:00"),
            end: wall(NOV_4, "16:30"),
            appointment_type_id: Some(EXAM),
        },
    );
    let total_appointments: i64 = db
        .conn()
        .query_row("SELECT COUNT(*) FROM appointment", [], |row| row.get(0))
        .unwrap();
    assert_eq!(total_appointments, 4);
    let report = run(&clinic, &READER, ReportRequest::default());
    assert_eq!(
        report.rows,
        vec![
            row(
                &first,
                &ada,
                vec![
                    text(NOV_4),
                    text("9:00 AM"),
                    text("Ada Lovelace"),
                    text("Dr. Grace, Hyg Maya"),
                    text("Chair 1"),
                    text("Scheduled"),
                    Cell::Number(1),
                ],
            ),
            row(
                &second,
                &bea,
                vec![
                    text(NOV_4),
                    text("12:00 PM"),
                    text("Bea Hopper"),
                    text("Dr. Rao"),
                    text("Chair 2"),
                    text("Scheduled"),
                    Cell::Number(1),
                ],
            ),
            row(
                &third,
                &carl,
                vec![
                    text(NOV_4),
                    text("3:15 PM"),
                    text("Carl Gauss"),
                    text("Dr. Grace"),
                    text("Chair 1"),
                    text("Scheduled"),
                    Cell::Number(1),
                ],
            ),
        ]
    );
    assert_eq!(report.totals, expected_totals(3));
}

#[test]
fn a_visit_at_an_office_the_reader_does_not_hold_is_absent_and_the_office_filter_picks_one_office()
{
    let clinic = clinic();
    let db = &clinic.books.db;
    let (nia, _) = new_patient(db, "nia", "Nia", "North");
    let (sid, _) = new_patient(db, "sid", "Sid", "South");
    let north = book(
        &clinic,
        Booked {
            key: "north",
            patient_id: &nia,
            office_id: NORTH,
            chair: CHAIR_ONE,
            dentist_id: GRACE,
            hygienist_id: None,
            start: wall(NOV_4, "10:00"),
            end: wall(NOV_4, "10:30"),
            appointment_type_id: Some(URGENT),
        },
    );
    let south = book(
        &clinic,
        Booked {
            key: "south",
            patient_id: &sid,
            office_id: SOUTH,
            chair: CHICAGO_CHAIR,
            dentist_id: RAO,
            hygienist_id: None,
            start: wall(NOV_4, "10:30"),
            end: wall(NOV_4, "11:00"),
            appointment_type_id: Some(URGENT),
        },
    );
    insert_user(db, NORTH_ONLY, "North desk");
    create_role(db, NORTH_ONLY, "North desk", &[Permission::ScheduleView]);
    assign_role(db, NORTH_ONLY, NORTH_ONLY, Some(NORTH));
    let north_only = Reader {
        user_id: NORTH_ONLY,
    };
    let held = run(&clinic, &north_only, ReportRequest::default());
    assert_eq!(held.office_id, None);
    assert_eq!(
        held.rows,
        vec![row(
            &north,
            &nia,
            vec![
                text(NOV_4),
                text("10:00 AM"),
                text("Nia North"),
                text("Dr. Grace"),
                text("Chair 1"),
                text("Scheduled"),
                Cell::Number(1),
            ],
        )]
    );
    assert_eq!(held.totals, expected_totals(1));
    let filtered = run(
        &clinic,
        &north_only,
        ReportRequest {
            office_id: Some(NORTH.to_string()),
            ..ReportRequest::default()
        },
    );
    assert_eq!(filtered.office_id.as_deref(), Some(NORTH));
    assert_eq!(
        filtered
            .rows
            .iter()
            .map(|row| row.key.as_str())
            .collect::<Vec<_>>(),
        vec![north.as_str()]
    );
    assert_eq!(filtered.totals, expected_totals(1));
    let unheld = run(
        &clinic,
        &north_only,
        ReportRequest {
            office_id: Some(SOUTH.to_string()),
            ..ReportRequest::default()
        },
    );
    assert_eq!(unheld.office_id.as_deref(), Some(SOUTH));
    assert!(unheld.rows.is_empty());
    assert_eq!(unheld.totals, expected_totals(0));
    let south_only = run(
        &clinic,
        &READER,
        ReportRequest {
            office_id: Some(SOUTH.to_string()),
            ..ReportRequest::default()
        },
    );
    assert_eq!(south_only.office_id.as_deref(), Some(SOUTH));
    assert_eq!(
        south_only.rows,
        vec![row(
            &south,
            &sid,
            vec![
                text(NOV_4),
                text("10:30 AM"),
                text("Sid South"),
                text("Dr. Rao"),
                text("Chicago 1"),
                text("Scheduled"),
                Cell::Number(1),
            ],
        )]
    );
    assert_eq!(south_only.totals, expected_totals(1));
    let both = run(&clinic, &READER, ReportRequest::default());
    assert_eq!(
        both.rows
            .iter()
            .map(|row| row.key.as_str())
            .collect::<Vec<_>>(),
        vec![north.as_str(), south.as_str()]
    );
    assert_eq!(both.totals, expected_totals(2));
}

#[test]
fn rows_are_ordered_by_start_then_id() {
    let mut clinic = clinic();
    let base = local_evening_of_service_date_when_utc_is_already_the_next_day();
    let ada = clinic.books.patient_id.clone();
    let (bea, _) = new_patient(&clinic.books.db, "bea", "Bea", "Hopper");
    let (carl, _) = new_patient(&clinic.books.db, "carl", "Carl", "Gauss");
    let (dana, _) = new_patient(&clinic.books.db, "dana", "Dana", "Curie");
    let at = |clinic: &mut Clinic, millis: i64| {
        clinic
            .books
            .db
            .set_clock(Clock::Fixed(base + Duration::milliseconds(millis)));
    };
    at(&mut clinic, 1);
    let tie_high = book(
        &clinic,
        Booked {
            key: "tie-high",
            patient_id: &bea,
            office_id: NORTH,
            chair: CHAIR_TWO,
            dentist_id: RAO,
            hygienist_id: None,
            start: wall(NOV_4, "12:00"),
            end: wall(NOV_4, "12:30"),
            appointment_type_id: Some(URGENT),
        },
    );
    at(&mut clinic, 0);
    let tie_low = book(
        &clinic,
        Booked {
            key: "tie-low",
            patient_id: &ada,
            office_id: NORTH,
            chair: CHAIR_ONE,
            dentist_id: GRACE,
            hygienist_id: None,
            start: wall(NOV_4, "12:00"),
            end: wall(NOV_4, "12:30"),
            appointment_type_id: Some(URGENT),
        },
    );
    let mid = book(
        &clinic,
        Booked {
            key: "mid",
            patient_id: &carl,
            office_id: NORTH,
            chair: CHAIR_ONE,
            dentist_id: GRACE,
            hygienist_id: None,
            start: wall(NOV_4, "11:00"),
            end: wall(NOV_4, "11:30"),
            appointment_type_id: Some(URGENT),
        },
    );
    at(&mut clinic, 2);
    let early = book(
        &clinic,
        Booked {
            key: "early",
            patient_id: &dana,
            office_id: NORTH,
            chair: CHAIR_TWO,
            dentist_id: RAO,
            hygienist_id: None,
            start: wall(NOV_4, "10:00"),
            end: wall(NOV_4, "10:30"),
            appointment_type_id: Some(URGENT),
        },
    );
    at(&mut clinic, 0);
    assert!(early > tie_high, "{early} {tie_high}");
    assert!(tie_high > tie_low, "{tie_high} {tie_low}");
    let report = run(&clinic, &READER, ReportRequest::default());
    assert_eq!(
        report
            .rows
            .iter()
            .map(|row| row.key.as_str())
            .collect::<Vec<_>>(),
        vec![
            early.as_str(),
            mid.as_str(),
            tie_low.as_str(),
            tie_high.as_str()
        ]
    );
    assert_eq!(report.totals, expected_totals(4));
}
