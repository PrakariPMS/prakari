use crate::common::*;
use chrono::{Datelike, FixedOffset, TimeZone};
use prakari::charges;
use prakari::commands::CommandError;
use prakari::db::Clock;
use prakari::journal::{self, NewEntry, NewLine};
use prakari::local_time::LocalRange;
use prakari::outreach::{self, ContactOutcome, ContactPurpose, OutreachReason};
use prakari::patients::{self, NewPatient, NewPerson, PersonError};
use prakari::permissions::Permission;
use prakari::reports::catalog;
use prakari::reports::model::{Cell, Report, ReportRequest};
use prakari::schedule::{self, BookedAppointment, NewAppointment, ResourceSegment};

const STOPPED_AT: &str = "2026-11-23 19:00:00";
const OPERATION: &str = "record_recall_contact";
const CHECK_FAILED: &str = "CHECK constraint failed";
const IMMUTABLE: &str = "recall contact is immutable";

fn command_row(books: &Books, id: &str) {
    execute(
        &books.db,
        "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, ?3, ?1, 'hash', '', ?4)",
        rusqlite::params![id, PRAKARI_ACTOR, OPERATION, STOPPED_AT],
    );
}

fn insert_contact(
    books: &Books,
    id: &str,
    position: i64,
    purpose: &str,
    outcome: &str,
    patient_id: &str,
    command_id: &str,
) -> rusqlite::Result<usize> {
    books.db.conn().execute(
        "INSERT INTO recall_contact (id, position, patient_id, purpose, outcome, contacted_on, recorded_at, command_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, '2026-11-23', ?6, ?7)",
        rusqlite::params![id, position, patient_id, purpose, outcome, STOPPED_AT, command_id],
    )
}

fn set_stop(books: &Books, reason: Option<&str>, at: Option<&str>) -> rusqlite::Result<usize> {
    books.db.conn().execute(
        "UPDATE patient SET outreach_stop = ?2, outreach_stop_at = ?3 WHERE id = ?1",
        rusqlite::params![books.patient_id, reason, at],
    )
}

fn stored_stop(books: &Books) -> (Option<String>, Option<String>) {
    books
        .db
        .conn()
        .query_row(
            "SELECT outreach_stop, outreach_stop_at FROM patient WHERE id = ?1",
            [&books.patient_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
}

fn contact_count(books: &Books) -> i64 {
    count(&books.db, "SELECT COUNT(*) FROM recall_contact")
}

fn index_columns(books: &Books, index: &str) -> Vec<String> {
    books
        .db
        .conn()
        .prepare(&format!(
            "SELECT name FROM pragma_index_info('{index}') ORDER BY seqno"
        ))
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn a_patient_accepts_each_of_the_four_stop_reasons_and_refuses_any_other() {
    let books = books();
    for reason in ["moved", "deceased", "do_not_contact", "declined_recall"] {
        set_stop(&books, Some(reason), Some(STOPPED_AT)).unwrap();
        assert_eq!(
            stored_stop(&books),
            (Some(reason.to_string()), Some(STOPPED_AT.to_string()))
        );
    }
    let error = set_stop(&books, Some("guessed"), Some(STOPPED_AT)).unwrap_err();
    assert!(error.to_string().contains(CHECK_FAILED), "{error}");
    assert_eq!(
        stored_stop(&books),
        (
            Some("declined_recall".to_string()),
            Some(STOPPED_AT.to_string())
        )
    );
}

#[test]
fn a_patient_stop_reason_and_stop_time_are_both_set_or_both_empty() {
    let books = books();
    for (reason, at) in [(Some("moved"), None), (None, Some(STOPPED_AT))] {
        let error = set_stop(&books, reason, at).unwrap_err();
        assert!(error.to_string().contains(CHECK_FAILED), "{error}");
        assert_eq!(stored_stop(&books), (None, None));
    }
    set_stop(&books, Some("moved"), Some(STOPPED_AT)).unwrap();
    set_stop(&books, None, None).unwrap();
    assert_eq!(stored_stop(&books), (None, None));
}

#[test]
fn a_recall_contact_accepts_each_of_the_five_outcomes_and_refuses_any_other() {
    let books = books();
    command_row(&books, "command-1");
    for (position, outcome) in [
        "will_call",
        "left_message",
        "no_answer",
        "declined",
        "booked",
    ]
    .into_iter()
    .enumerate()
    {
        insert_contact(
            &books,
            &format!("contact-{outcome}"),
            position as i64 + 1,
            "recall",
            outcome,
            &books.patient_id,
            "command-1",
        )
        .unwrap();
    }
    let error = insert_contact(
        &books,
        "contact-guessed",
        6,
        "recall",
        "guessed",
        &books.patient_id,
        "command-1",
    )
    .unwrap_err();
    assert!(error.to_string().contains(CHECK_FAILED), "{error}");
    assert_eq!(contact_count(&books), 5);
}

#[test]
fn a_recall_contact_accepts_each_of_the_three_purposes_and_refuses_any_other() {
    let books = books();
    command_row(&books, "command-1");
    for (position, purpose) in ["recall", "treatment", "reactivation"]
        .into_iter()
        .enumerate()
    {
        insert_contact(
            &books,
            &format!("contact-{purpose}"),
            position as i64 + 1,
            purpose,
            "will_call",
            &books.patient_id,
            "command-1",
        )
        .unwrap();
    }
    let error = insert_contact(
        &books,
        "contact-guessed",
        4,
        "marketing",
        "will_call",
        &books.patient_id,
        "command-1",
    )
    .unwrap_err();
    assert!(error.to_string().contains(CHECK_FAILED), "{error}");
    assert_eq!(contact_count(&books), 3);
}

#[test]
fn a_recall_contact_position_is_at_least_one_and_unique() {
    let books = books();
    command_row(&books, "command-1");
    insert_contact(
        &books,
        "first",
        1,
        "recall",
        "will_call",
        &books.patient_id,
        "command-1",
    )
    .unwrap();
    let zero = insert_contact(
        &books,
        "zero",
        0,
        "recall",
        "will_call",
        &books.patient_id,
        "command-1",
    )
    .unwrap_err();
    assert!(zero.to_string().contains(CHECK_FAILED), "{zero}");
    let repeated = insert_contact(
        &books,
        "repeat",
        1,
        "recall",
        "no_answer",
        &books.patient_id,
        "command-1",
    )
    .unwrap_err();
    assert!(
        repeated
            .to_string()
            .contains("UNIQUE constraint failed: recall_contact.position"),
        "{repeated}"
    );
    assert_eq!(contact_count(&books), 1);
}

#[test]
fn a_recall_contact_names_a_stored_patient_and_a_stored_command() {
    let books = books();
    command_row(&books, "command-1");
    let no_patient = insert_contact(
        &books,
        "a",
        1,
        "recall",
        "will_call",
        "no-such-patient",
        "command-1",
    )
    .unwrap_err();
    assert!(
        no_patient
            .to_string()
            .contains("FOREIGN KEY constraint failed"),
        "{no_patient}"
    );
    let no_command = insert_contact(
        &books,
        "b",
        1,
        "recall",
        "will_call",
        &books.patient_id,
        "no-such-command",
    )
    .unwrap_err();
    assert!(
        no_command
            .to_string()
            .contains("FOREIGN KEY constraint failed"),
        "{no_command}"
    );
    assert_eq!(contact_count(&books), 0);
}

#[test]
fn a_stored_recall_contact_cannot_be_edited_or_deleted() {
    let books = books();
    command_row(&books, "command-1");
    insert_contact(
        &books,
        "kept",
        1,
        "recall",
        "will_call",
        &books.patient_id,
        "command-1",
    )
    .unwrap();
    for sql in [
        "UPDATE recall_contact SET outcome = 'declined' WHERE id = 'kept'",
        "DELETE FROM recall_contact WHERE id = 'kept'",
    ] {
        let error = books.db.conn().execute(sql, []).unwrap_err();
        assert!(error.to_string().contains(IMMUTABLE), "{error}");
    }
    let outcome: String = books
        .db
        .conn()
        .query_row(
            "SELECT outcome FROM recall_contact WHERE id = 'kept'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(outcome, "will_call");
}

#[test]
fn recall_contact_is_indexed_on_patient_command_and_contact_day() {
    let books = books();
    let names: Vec<String> = books
        .db
        .conn()
        .prepare(
            "SELECT name FROM pragma_index_list('recall_contact') WHERE origin = 'c' ORDER BY name",
        )
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        names,
        vec![
            "recall_contact_command".to_string(),
            "recall_contact_contacted_on".to_string(),
            "recall_contact_patient".to_string(),
        ]
    );
    assert_eq!(
        index_columns(&books, "recall_contact_contacted_on"),
        vec!["contacted_on".to_string()]
    );
    assert_eq!(
        index_columns(&books, "recall_contact_patient"),
        vec!["patient_id".to_string()]
    );
    assert_eq!(
        index_columns(&books, "recall_contact_command"),
        vec!["command_id".to_string()]
    );
}

const NORTH: &str = PRAKARI_OFFICE;
const GRACE: &str = PRAKARI_PROVIDER;
const NORTH_CHAIR: &str = "01JA0000000000000000000301";
const OTHER_CALLER: &str = "01JA0000000000000000000281";
const REPORT_NAME: &str = "recall_outreach";
const EFFECTIVENESS_VIEW: &str = "effectiveness";
const FEE: i64 = 12_000;
const WRITE_OFF_CENTS: i64 = 2_000;
const DISCOUNT_CENTS: i64 = 500;
const MORNING_HOUR: u32 = 9;
const AFTERNOON_HOUR: u32 = 14;
const OVERDUE_FOR_HYGIENE: &str = "Overdue for hygiene";
const UNSCHEDULED_TREATMENT: &str = "Unscheduled treatment";
const TOTAL: &str = "Total";

fn open_office(books: &Books, office_id: &str, operatory_id: &str) {
    insert_prakari_operatory(&books.db, operatory_id, office_id);
    insert_prakari_provider_office(&books.db, GRACE, office_id, "2020-01-01", None);
    for weekday in 0..7 {
        for (provider_id, operatory) in [(None, Some(operatory_id)), (Some(GRACE), None)] {
            insert_prakari_availability_rule(
                &books.db,
                &WeeklyRule {
                    office_id,
                    provider_id,
                    operatory_id: operatory,
                    weekday,
                    start_time: "00:00",
                    end_time: "23:59",
                    effective_from: "2020-01-01",
                    effective_to: None,
                },
            );
        }
    }
}

fn outreach_books() -> Books {
    let books = books();
    set_practice_fee(&books.db, FEE);
    insert_user(&books.db, OTHER_CALLER, "Other Caller");
    create_role(
        &books.db,
        OTHER_CALLER,
        "Caller",
        &[
            Permission::PatientView,
            Permission::PatientEdit,
            Permission::ScheduleView,
        ],
    );
    assign_role(&books.db, OTHER_CALLER, OTHER_CALLER, None);
    open_office(&books, NORTH, NORTH_CHAIR);
    books
}

fn at_local(books: &mut Books, on: &str) {
    let day = date(on);
    let instant = FixedOffset::west_opt(6 * 3600)
        .unwrap()
        .with_ymd_and_hms(day.year(), day.month(), day.day(), 12, 0, 0)
        .unwrap();
    books.db.set_clock(Clock::Fixed(instant));
}

fn patient_named(books: &Books, key: &str, first: &str) -> String {
    let person_id = patients::create_person(
        &books.db,
        &request(&format!("{key}-person"), "hash"),
        &NewPerson {
            first_name: first,
            last_name: "Hopper",
            birth_date: None,
            mobile_phone: None,
            email: None,
        },
    )
    .unwrap();
    patients::create_patient(
        &books.db,
        &request(&format!("{key}-patient"), "hash"),
        &NewPatient {
            person_id: &person_id,
            practice_id: PRAKARI_PRACTICE,
            home_office_id: NORTH,
        },
    )
    .unwrap()
}

fn call(
    books: &mut Books,
    on: &str,
    caller: &str,
    patient_id: &str,
    purpose: ContactPurpose,
    outcome: ContactOutcome,
) {
    at_local(books, on);
    let key = format!("{caller}-{patient_id}-{on}-{}", outcome.as_str());
    outreach::record_recall_contact(
        &books.db,
        &request_by(caller, &key, "hash"),
        patient_id,
        purpose,
        outcome,
    )
    .unwrap();
}

fn book_visit_at(
    books: &mut Books,
    patient_id: &str,
    booked_on: &str,
    visit_on: &str,
    hour: u32,
) -> BookedAppointment {
    at_local(books, booked_on);
    let starts = format!("{visit_on}T{hour:02}:00:00");
    let ends = format!("{visit_on}T{:02}:00:00", hour + 1);
    let range = LocalRange {
        starts_local: Some(&starts),
        ends_local: Some(&ends),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    let segment = |resource_id| ResourceSegment { resource_id, range };
    schedule::book_appointment(
        &books.db,
        &request(&format!("book-{patient_id}-{visit_on}-{hour}"), "hash"),
        &NewAppointment {
            patient_id,
            office_id: NORTH,
            visit: range,
            operatory: Some(segment(NORTH_CHAIR)),
            dentist: Some(segment(GRACE)),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap()
}

fn book_visit(
    books: &mut Books,
    patient_id: &str,
    booked_on: &str,
    visit_on: &str,
) -> BookedAppointment {
    book_visit_at(books, patient_id, booked_on, visit_on, MORNING_HOUR)
}

fn mark_completed(books: &Books, booked: &BookedAppointment) {
    execute(
        &books.db,
        "UPDATE appointment SET status = 'completed' WHERE id = ?1",
        [&booked.appointment_id],
    );
}

fn complete_procedure_on(books: &mut Books, patient_id: &str, on: &str) -> String {
    at_local(books, on);
    let chart_id = office_chart(&books.db, patient_id);
    let procedure_id = complete_on(
        &books.db,
        &format!("complete-{patient_id}-{on}"),
        &chart_id,
        CODE,
        date(on),
    );
    charges::post_charge(
        &books.db,
        &request(&format!("charge-{patient_id}-{on}"), "hash"),
        &procedure_id,
    )
    .unwrap();
    procedure_id
}

fn adjust(books: &Books, key: &str, account_id: &str, procedure_id: &str, on: &str, cents: i64) {
    execute(
        &books.db,
        "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES (?1, ?2, 'post_adjustment', ?1, 'hash', '', ?3)",
        rusqlite::params![key, PRAKARI_ACTOR, STOPPED_AT],
    );
    let chart_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT chart_id FROM procedure WHERE id = ?1",
            [procedure_id],
            |row| row.get(0),
        )
        .unwrap();
    journal::post_entry(
        &books.db,
        &NewEntry {
            practice_id: PRAKARI_PRACTICE,
            occurred_on: date(on),
            command_id: key,
            lines: &[
                NewLine {
                    chart_id: Some(&chart_id),
                    procedure_id: Some(procedure_id),
                    responsible_person_id: Some(&books.person_id),
                    ..NewLine::debit(account_id, NORTH, cents)
                },
                NewLine {
                    chart_id: Some(&chart_id),
                    responsible_person_id: Some(&books.person_id),
                    ..NewLine::credit(RECEIVABLE, NORTH, cents)
                },
            ],
        },
    )
    .unwrap();
}

fn effectiveness_for(books: &Books, user_id: Option<&str>) -> Report {
    catalog::run_report(
        &books.db,
        &READER,
        REPORT_NAME,
        &ReportRequest {
            group_by: Some(EFFECTIVENESS_VIEW.to_string()),
            user_id: user_id.map(str::to_string),
            ..ReportRequest::default()
        },
    )
    .unwrap()
}

fn numbers(cells: &[Cell]) -> [i64; 4] {
    let figure = |cell: &Cell| match cell {
        Cell::Number(value) => *value,
        other => panic!("expected a figure, got {other:?}"),
    };
    [
        figure(&cells[1]),
        figure(&cells[2]),
        figure(&cells[3]),
        figure(&cells[4]),
    ]
}

fn shown(report: &Report) -> Vec<(String, [i64; 4])> {
    let label = |cell: &Cell| match cell {
        Cell::Text(text) => text.clone(),
        other => panic!("expected a label, got {other:?}"),
    };
    let mut rows: Vec<(String, [i64; 4])> = report
        .rows
        .iter()
        .map(|row| (label(&row.cells[0]), numbers(&row.cells)))
        .collect();
    rows.extend(
        report
            .totals
            .iter()
            .map(|totals| (TOTAL.to_string(), numbers(totals))),
    );
    rows
}

fn figures(
    recall: [i64; 4],
    treatment: [i64; 4],
    reactivation: [i64; 4],
    total: [i64; 4],
) -> Vec<(String, [i64; 4])> {
    vec![
        (OVERDUE_FOR_HYGIENE.to_string(), recall),
        (UNSCHEDULED_TREATMENT.to_string(), treatment),
        ("Reactivation".to_string(), reactivation),
        (TOTAL.to_string(), total),
    ]
}

#[test]
fn recall_and_treatment_calls_are_counted_against_the_visits_booked_in_the_thirty_days_after_the_first_call_and_the_net_production_of_those_visits_for_last_month_by_staff_member()
 {
    let mut books = outreach_books();
    let ada = books.patient_id.clone();
    let bea = patient_named(&books, "bea", "Bea");
    let cora = patient_named(&books, "cora", "Cora");
    let dana = patient_named(&books, "dana", "Dana");
    let eve = patient_named(&books, "eve", "Eve");
    let fay = patient_named(&books, "fay", "Fay");
    let gus = patient_named(&books, "gus", "Gus");
    let hal = patient_named(&books, "hal", "Hal");
    let ivy = patient_named(&books, "ivy", "Ivy");
    let jon = patient_named(&books, "jon", "Jon");
    let kim = patient_named(&books, "kim", "Kim");
    let (recall, treatment) = (ContactPurpose::Recall, ContactOutcome::LeftMessage);
    let (will_call, no_answer) = (ContactOutcome::WillCall, ContactOutcome::NoAnswer);
    book_visit(&mut books, &gus, "2026-09-01", "2026-10-10");
    call(
        &mut books,
        "2026-09-20",
        PRAKARI_ACTOR,
        &fay,
        recall,
        treatment,
    );
    book_visit(&mut books, &fay, "2026-09-20", "2026-10-05");
    call(
        &mut books,
        "2026-10-03",
        PRAKARI_ACTOR,
        &ada,
        recall,
        will_call,
    );
    call(
        &mut books,
        "2026-10-03",
        PRAKARI_ACTOR,
        &gus,
        recall,
        will_call,
    );
    call(
        &mut books,
        "2026-10-04",
        PRAKARI_ACTOR,
        &dana,
        ContactPurpose::Treatment,
        treatment,
    );
    call(
        &mut books,
        "2026-10-05",
        PRAKARI_ACTOR,
        &bea,
        recall,
        treatment,
    );
    call(
        &mut books,
        "2026-10-05",
        PRAKARI_ACTOR,
        &hal,
        recall,
        will_call,
    );
    book_visit(&mut books, &hal, "2026-10-05", "2026-11-20");
    let dana_visit = book_visit(&mut books, &dana, "2026-10-06", "2026-10-15");
    call(
        &mut books,
        "2026-10-08",
        OTHER_CALLER,
        &cora,
        recall,
        no_answer,
    );
    call(
        &mut books,
        "2026-10-09",
        PRAKARI_ACTOR,
        &eve,
        recall,
        treatment,
    );
    let eve_visit = book_visit(&mut books, &eve, "2026-10-09", "2026-10-22");
    schedule::undo_appointment_event(
        &books.db,
        &request("undo-eve", "hash"),
        &eve_visit.appointment_id,
        &eve_visit.event_id,
    )
    .unwrap();
    call(
        &mut books,
        "2026-10-10",
        PRAKARI_ACTOR,
        &ada,
        recall,
        treatment,
    );
    let ada_visit = book_visit(&mut books, &ada, "2026-10-12", "2026-10-20");
    let ada_second_visit =
        book_visit_at(&mut books, &ada, "2026-10-12", "2026-10-20", AFTERNOON_HOUR);
    call(
        &mut books,
        "2026-10-12",
        PRAKARI_ACTOR,
        &ada,
        recall,
        ContactOutcome::Booked,
    );
    at_local(&mut books, "2026-10-15");
    schedule::mark_no_show(
        &books.db,
        &request("dana-no-show", "hash"),
        &dana_visit.appointment_id,
    )
    .unwrap();
    mark_completed(&books, &ada_visit);
    mark_completed(&books, &ada_second_visit);
    let procedure_id = complete_procedure_on(&mut books, &ada, "2026-10-20");
    adjust(
        &books,
        "ada-write-off",
        WRITE_OFF,
        &procedure_id,
        "2026-10-20",
        WRITE_OFF_CENTS,
    );
    adjust(
        &books,
        "ada-discount",
        DISCOUNT,
        &procedure_id,
        "2026-10-20",
        DISCOUNT_CENTS,
    );
    book_visit(&mut books, &bea, "2026-11-10", "2026-11-21");
    call(
        &mut books,
        "2026-10-05",
        PRAKARI_ACTOR,
        &ivy,
        recall,
        will_call,
    );
    book_visit(&mut books, &ivy, "2026-10-05", "2026-11-26");
    call(
        &mut books,
        "2026-10-03",
        PRAKARI_ACTOR,
        &jon,
        recall,
        will_call,
    );
    book_visit(&mut books, &jon, "2026-11-02", "2026-11-24");
    call(
        &mut books,
        "2026-10-03",
        PRAKARI_ACTOR,
        &kim,
        recall,
        will_call,
    );
    book_visit(&mut books, &kim, "2026-11-03", "2026-11-25");
    at_local(&mut books, "2026-11-12");
    let net = FEE - WRITE_OFF_CENTS - DISCOUNT_CENTS;
    let everyone = effectiveness_for(&books, None);
    assert_eq!(
        shown(&everyone),
        figures([9, 4, 1, net], [1, 1, 0, 0], [0, 0, 0, 0], [10, 5, 1, net])
    );
    let period = everyone.period.as_ref().unwrap();
    assert_eq!(
        (period.from, period.to),
        (date("2026-10-01"), date("2026-10-31"))
    );
    assert_eq!(
        shown(&effectiveness_for(&books, Some(PRAKARI_ACTOR))),
        figures([8, 4, 1, net], [1, 1, 0, 0], [0, 0, 0, 0], [9, 5, 1, net])
    );
    assert_eq!(
        shown(&effectiveness_for(&books, Some(OTHER_CALLER))),
        figures([1, 0, 0, 0], [0, 0, 0, 0], [0, 0, 0, 0], [1, 0, 0, 0])
    );
}

#[test]
fn declined_recall_blocks_reactivation_outreach_and_effectiveness_tracks_reactivation_returns() {
    let mut books = outreach_books();
    let ada = books.patient_id.clone();
    let bea = patient_named(&books, "bea", "Bea");
    outreach::set_outreach_stop(
        &books.db,
        &request("stop-ada", "stop-ada"),
        &ada,
        Some(OutreachReason::DeclinedRecall),
    )
    .unwrap();
    let blocked = outreach::record_recall_contact(
        &books.db,
        &request("call-ada-reac", "call-ada-reac"),
        &ada,
        ContactPurpose::Reactivation,
        ContactOutcome::WillCall,
    );
    assert!(matches!(
        blocked,
        Err(CommandError::Person(PersonError::OutreachStopped {
            reason: OutreachReason::DeclinedRecall,
            ..
        }))
    ));

    at_local(&mut books, "2026-10-05");
    outreach::record_recall_contact(
        &books.db,
        &request("call-bea-reac", "call-bea-reac"),
        &bea,
        ContactPurpose::Reactivation,
        ContactOutcome::Booked,
    )
    .unwrap();
    let bea_visit = book_visit(&mut books, &bea, "2026-10-05", "2026-10-20");
    mark_completed(&books, &bea_visit);
    let bea_person: String = books
        .db
        .conn()
        .query_row("SELECT person_id FROM patient WHERE id = ?1", [&bea], |r| {
            r.get(0)
        })
        .unwrap();
    set_responsible(&books.db, "bea-resp", &bea, &bea_person, "2020-01-01");
    complete_procedure_on(&mut books, &bea, "2026-10-20");

    at_local(&mut books, "2026-11-12");
    let report = effectiveness_for(&books, None);
    assert_eq!(
        shown(&report),
        figures([0, 0, 0, 0], [0, 0, 0, 0], [1, 1, 1, FEE], [1, 1, 1, FEE])
    );
}
