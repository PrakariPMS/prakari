use crate::common::*;
use chrono::{NaiveDate, NaiveDateTime, TimeZone};
use chrono_tz::America::Denver;
use prakari::clinical::{self, CompletedProcedure};
use prakari::commands::{CommandError, CommandRequest};
use prakari::day_book::{self, DayBook};
use prakari::db::Db;
use prakari::journal;
use prakari::notes::{self, NewRevision, RevisionDetails};
use prakari::schedule::{self, BookingError, TypedBooking, TypedMove};
use prakari::visit_state::{VisitAction, VisitFlow};

const EMERGENCY: &str = "01JA0000000000000000000C01";
const OTHER_CODE: &str = "01JA0000000000000000000C02";
const OTHER_CODE_TEXT: &str = "T0771";
const CHAIR: &str = PRAKARI_OPERATORY;
const MEMBER: &str = PRAKARI_PROVIDER;
const CLINICIAN: &str = "01JA0000000000000000000C31";
const DAY_BEFORE: &str = "2027-05-09";
const DAY_ONE: &str = "2027-05-10";
const DAY_TWO: &str = "2027-05-11";
const DAY_THREE: &str = "2027-05-12";
const BOOKING_CLOCK: &str = "23:30:00";
const EVENING_START: &str = "23:40:00";
const CROSSING_MINUTES: i64 = 30;

fn office() -> Books {
    let books = books();
    let db = &books.db;
    insert_prakari_operatory(db, CHAIR, PRAKARI_OFFICE);
    insert_prakari_provider_office(db, MEMBER, PRAKARI_OFFICE, "2020-01-01", None);
    execute(
        db,
        "INSERT INTO appointment_type (id, practice_id, name, color, is_emergency) \
         VALUES (?1, ?2, 'Emergency', '#336699', 1)",
        rusqlite::params![EMERGENCY, PRAKARI_PRACTICE],
    );
    insert_code(db, OTHER_CODE, OTHER_CODE_TEXT);
    insert_user_with_template(db, CLINICIAN, "Dr. Closed", "dds");
    assign_template(db, CLINICIAN, "fd", None);
    execute(
        db,
        "UPDATE provider SET user_id = ?1 WHERE id = ?2",
        [CLINICIAN, MEMBER],
    );
    books
}

fn as_clinician<'a>(key: &'a str) -> CommandRequest<'a> {
    request_by(CLINICIAN, key, key)
}

fn clock_at(books: &mut Books, day: &str, time: &str) {
    let naive =
        NaiveDateTime::parse_from_str(&format!("{day}T{time}"), "%Y-%m-%dT%H:%M:%S").unwrap();
    books.db.set_clock(prakari::db::Clock::Fixed(
        Denver
            .from_local_datetime(&naive)
            .single()
            .unwrap()
            .fixed_offset(),
    ));
}

fn book_at(books: &mut Books, key: &str, (day, time): (&str, &str), minutes: i64) -> String {
    clock_at(books, DAY_ONE, BOOKING_CLOCK);
    schedule::book_typed_appointment(
        &books.db,
        &request(key, key),
        &TypedBooking {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            appointment_type_id: EMERGENCY,
            starts_local: &format!("{day}T{time}"),
            minutes,
            operatory_id: CHAIR,
            provider_id: MEMBER,
            exam_dentist_id: None,
            double_booking_override: None,
        },
    )
    .unwrap()
    .appointment_id
}

fn crossing() -> (Books, String) {
    let mut books = office();
    let id = book_at(
        &mut books,
        "crossing",
        (DAY_ONE, EVENING_START),
        CROSSING_MINUTES,
    );
    (books, id)
}

fn chosen(books: &Books) -> Option<String> {
    day_book::todays_visit(&books.db, &READER, &books.chart_id)
        .unwrap()
        .map(|found| found.appointment_id)
}

fn read_book(books: &Books, day: &str) -> DayBook {
    day_book::day_book(&books.db, &READER, PRAKARI_OFFICE, date(day)).unwrap()
}

fn card(books: &Books, day: &str, id: &str) -> day_book::DayAppointment {
    read_book(books, day)
        .appointments
        .into_iter()
        .find(|card| card.appointment_id == id)
        .unwrap()
}

fn offered(books: &Books, day: &str, id: &str) -> Vec<VisitAction> {
    card(books, day, id).allowed_actions
}

fn complete_with(
    books: &Books,
    key: &str,
    code: &str,
    on: NaiveDate,
    appointment_id: Option<&str>,
) -> String {
    clinical::complete_procedure(
        &books.db,
        &as_clinician(key),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: code,
            service_date: on,
            provider_id: MEMBER,
            office_id: PRAKARI_OFFICE,
            target: whole_mouth(),
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id,
        },
    )
    .unwrap()
    .procedure_id
}

fn complete(books: &Books, key: &str, on: &str, appointment_id: Option<&str>) -> String {
    complete_with(books, key, CODE, date(on), appointment_id)
}

fn linked_procedures(db: &Db, id: &str) -> Vec<String> {
    db.conn()
        .prepare(
            "SELECT procedure_id FROM appointment_item WHERE appointment_id = ?1 ORDER BY position",
        )
        .unwrap()
        .query_map([id], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

type Step = fn(&Db, &CommandRequest, &str) -> Result<String, CommandError>;

fn run_step(books: &Books, id: &str, step: Step, key: &str) -> Result<String, CommandError> {
    step(&books.db, &as_clinician(key), id)
}

fn refused_as_not_today(outcome: Result<String, CommandError>) -> bool {
    match outcome {
        Ok(_) => false,
        Err(CommandError::Booking(BookingError::AppointmentNotToday)) => true,
        Err(other) => panic!("unexpected refusal {other:?}"),
    }
}

const THE_FOUR_MOMENTS: [(&str, &str, bool); 4] = [
    (DAY_ONE, "23:59:59", true),
    (DAY_TWO, "00:10:00", true),
    (DAY_TWO, "08:00:00", true),
    (DAY_THREE, "00:00:00", false),
];

#[test]
fn a_visit_booked_across_midnight_is_the_charts_visit_through_the_end_day_and_not_from_the_day_after()
 {
    let (mut books, id) = crossing();
    for (day, time, found) in THE_FOUR_MOMENTS {
        clock_at(&mut books, day, time);
        assert_eq!(chosen(&books), found.then(|| id.clone()), "{day} {time}");
    }
}

#[test]
fn the_charts_visit_after_midnight_reports_the_booked_range_across_both_days() {
    let (mut books, id) = crossing();
    clock_at(&mut books, DAY_TWO, "00:10:00");
    let visit = day_book::todays_visit(&books.db, &READER, &books.chart_id)
        .unwrap()
        .unwrap();
    assert_eq!(visit.appointment_id, id);
    assert_eq!(
        visit.starts_local.to_string(),
        format!("{DAY_ONE} {EVENING_START}")
    );
    assert_eq!(visit.ends_local.to_string(), format!("{DAY_TWO} 00:10:00"));
}

fn flow_checks(step: Step, action: VisitAction, before: &[Step]) {
    for (day, time, accepted) in THE_FOUR_MOMENTS {
        let (mut books, id) = crossing();
        clock_at(&mut books, DAY_ONE, "23:50:00");
        for (index, earlier) in before.iter().enumerate() {
            run_step(&books, &id, *earlier, &format!("earlier-{index}")).unwrap();
        }
        clock_at(&mut books, day, time);
        assert_eq!(
            offered(&books, DAY_ONE, &id).contains(&action),
            accepted,
            "offered {action:?} at {day} {time}"
        );
        let outcome = run_step(&books, &id, step, "step");
        assert_eq!(
            refused_as_not_today(outcome),
            !accepted,
            "{action:?} at {day} {time}"
        );
    }
}

#[test]
fn arriving_a_visit_across_midnight_is_accepted_and_offered_through_the_end_day_and_refused_after()
{
    flow_checks(schedule::mark_arrived, VisitAction::Arrive, &[]);
}

#[test]
fn seating_a_visit_across_midnight_is_accepted_and_offered_through_the_end_day_and_refused_after() {
    flow_checks(schedule::seat_patient, VisitAction::Seat, &[]);
}

#[test]
fn checking_out_a_visit_seated_before_midnight_is_accepted_and_offered_through_the_end_day_and_refused_after()
 {
    flow_checks(
        schedule::check_out,
        VisitAction::CheckOut,
        &[schedule::seat_patient],
    );
}

#[test]
fn marking_a_visit_across_midnight_no_show_is_accepted_and_offered_through_the_end_day_and_refused_after()
 {
    flow_checks(schedule::mark_no_show, VisitAction::NoShow, &[]);
}

#[test]
fn a_step_refused_after_the_end_day_changes_nothing_and_the_card_offers_no_flow_step() {
    let (mut books, id) = crossing();
    clock_at(&mut books, DAY_ONE, "23:50:00");
    run_step(&books, &id, schedule::seat_patient, "seat").unwrap();
    clock_at(&mut books, DAY_THREE, "00:00:00");
    assert!(refused_as_not_today(run_step(
        &books,
        &id,
        schedule::check_out,
        "late"
    )));
    let after = card(&books, DAY_ONE, &id);
    assert_eq!(after.flow, Some(VisitFlow::Seated));
    for step in [
        VisitAction::Arrive,
        VisitAction::Seat,
        VisitAction::CheckOut,
        VisitAction::NoShow,
    ] {
        assert!(!after.allowed_actions.contains(&step), "{step:?}");
    }
}

#[test]
fn a_completion_dated_the_second_day_and_carrying_the_visit_links_and_the_visit_lists_its_code() {
    let (mut books, id) = crossing();
    clock_at(&mut books, DAY_TWO, "00:10:00");
    let first_day = complete_with(&books, "first", OTHER_CODE, date(DAY_ONE), Some(&id));
    let second_day = complete(&books, "second", DAY_TWO, Some(&id));
    assert_eq!(linked_procedures(&books.db, &id), [first_day, second_day]);
    assert_eq!(
        card(&books, DAY_ONE, &id).procedure_codes,
        [OTHER_CODE_TEXT, "T0002"]
    );
    let visit = day_book::todays_visit(&books.db, &READER, &books.chart_id)
        .unwrap()
        .unwrap();
    assert_eq!(visit.procedure_codes, [OTHER_CODE_TEXT, "T0002"]);
}

#[test]
fn a_completion_dated_the_first_day_and_carrying_the_visit_links_after_midnight() {
    let (mut books, id) = crossing();
    clock_at(&mut books, DAY_TWO, "08:00:00");
    let procedure = complete(&books, "first-day", DAY_ONE, Some(&id));
    assert_eq!(linked_procedures(&books.db, &id), [procedure]);
}

#[test]
fn a_completion_dated_the_day_after_the_last_minute_carrying_the_visit_completes_unlinked() {
    let (mut books, id) = crossing();
    clock_at(&mut books, DAY_THREE, "00:00:00");
    complete(&books, "third-day", DAY_THREE, Some(&id));
    assert_eq!(linked_procedures(&books.db, &id), Vec::<String>::new());
}

#[test]
fn a_completion_dated_the_day_before_the_start_carrying_the_visit_completes_unlinked() {
    let (mut books, id) = crossing();
    clock_at(&mut books, DAY_TWO, "00:10:00");
    complete(&books, "before", DAY_BEFORE, Some(&id));
    assert_eq!(linked_procedures(&books.db, &id), Vec::<String>::new());
}

#[test]
fn a_completion_dated_the_day_a_midnight_visit_ends_is_not_linked_to_that_visit() {
    let mut books = office();
    let id = book_at(&mut books, "late", (DAY_ONE, "23:55:00"), 5);
    clock_at(&mut books, DAY_TWO, "00:10:00");
    complete(&books, "next-day", DAY_TWO, Some(&id));
    assert_eq!(linked_procedures(&books.db, &id), Vec::<String>::new());
}

fn note_snapshot(books: &Books, key: &str, id: &str) -> Vec<String> {
    notes::add_note_revision(
        &books.db,
        &request(key, key),
        &NewRevision::First {
            chart_id: &books.chart_id,
            body: "Seen overnight.",
        },
        &RevisionDetails {
            appointment_id: Some(id),
            ..RevisionDetails::default()
        },
    )
    .unwrap();
    notes::chart_notes(&books.db, &READER, &books.chart_id)
        .unwrap()
        .into_iter()
        .find(|note| note.appointment_id.as_deref() == Some(id))
        .unwrap()
        .procedure_ids
}

#[test]
fn the_note_snapshot_lists_unlinked_work_dated_any_day_the_visit_touches_and_nothing_outside() {
    let (mut books, id) = crossing();
    clock_at(&mut books, DAY_TWO, "00:10:00");
    let linked = complete(&books, "linked", DAY_TWO, Some(&id));
    let first_day = complete(&books, "first-day", DAY_ONE, None);
    let second_day = complete(&books, "second-day", DAY_TWO, None);
    complete(&books, "before", DAY_BEFORE, None);
    clock_at(&mut books, DAY_THREE, "00:00:00");
    complete(&books, "third-day", DAY_THREE, None);
    assert_eq!(
        note_snapshot(&books, "note", &id),
        [linked, first_day, second_day]
    );
}

#[test]
fn a_linked_procedure_dated_the_second_day_is_listed_once_in_the_note_snapshot() {
    let (mut books, id) = crossing();
    clock_at(&mut books, DAY_TWO, "00:10:00");
    let linked = complete(&books, "linked", DAY_TWO, Some(&id));
    assert_eq!(note_snapshot(&books, "note", &id), [linked]);
}

#[test]
fn work_dated_the_second_day_is_listed_under_the_crossing_visit_and_the_visit_that_starts_that_day()
{
    let (mut books, crossing_id) = crossing();
    clock_at(&mut books, DAY_TWO, "00:30:00");
    let next = schedule::book_typed_appointment(
        &books.db,
        &request("next", "next"),
        &TypedBooking {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            appointment_type_id: EMERGENCY,
            starts_local: &format!("{DAY_TWO}T09:00:00"),
            minutes: 30,
            operatory_id: CHAIR,
            provider_id: MEMBER,
            exam_dentist_id: None,
            double_booking_override: None,
        },
    )
    .unwrap()
    .appointment_id;
    let work = complete(&books, "work", DAY_TWO, None);
    assert_eq!(
        note_snapshot(&books, "crossing-note", &crossing_id),
        std::slice::from_ref(&work)
    );
    assert_eq!(note_snapshot(&books, "next-note", &next), [work]);
}

#[test]
fn a_visit_ending_exactly_at_midnight_is_not_the_charts_visit_after_midnight_and_its_steps_are_refused()
 {
    let mut books = office();
    let id = book_at(&mut books, "late", (DAY_ONE, "23:55:00"), 5);
    clock_at(&mut books, DAY_ONE, "23:59:59");
    assert_eq!(chosen(&books), Some(id.clone()));
    clock_at(&mut books, DAY_TWO, "00:10:00");
    assert_eq!(chosen(&books), None);
    assert!(refused_as_not_today(run_step(
        &books,
        &id,
        schedule::mark_arrived,
        "arrive"
    )));
    assert!(!offered(&books, DAY_ONE, &id).contains(&VisitAction::Arrive));
}

#[test]
fn a_visit_booked_to_end_before_midnight_but_still_seated_after_it_is_not_the_charts_visit_and_cannot_be_checked_out()
 {
    let mut books = office();
    let id = book_at(&mut books, "evening", (DAY_ONE, "22:00:00"), 60);
    clock_at(&mut books, DAY_ONE, "22:30:00");
    run_step(&books, &id, schedule::seat_patient, "seat").unwrap();
    assert_eq!(chosen(&books), Some(id.clone()));
    clock_at(&mut books, DAY_TWO, "00:10:00");
    assert_eq!(chosen(&books), None);
    assert!(refused_as_not_today(run_step(
        &books,
        &id,
        schedule::check_out,
        "check-out"
    )));
    assert!(!offered(&books, DAY_ONE, &id).contains(&VisitAction::CheckOut));
}

fn book_another(books: &Books, key: &str, (day, time): (&str, &str), minutes: i64) -> String {
    schedule::book_typed_appointment(
        &books.db,
        &request(key, key),
        &TypedBooking {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            appointment_type_id: EMERGENCY,
            starts_local: &format!("{day}T{time}"),
            minutes,
            operatory_id: CHAIR,
            provider_id: MEMBER,
            exam_dentist_id: None,
            double_booking_override: None,
        },
    )
    .unwrap()
    .appointment_id
}

#[test]
fn a_seated_visit_can_be_lengthened_past_midnight_and_is_then_the_charts_visit_and_can_be_checked_out()
 {
    let mut books = office();
    let id = book_at(&mut books, "evening", (DAY_ONE, "22:00:00"), 60);
    clock_at(&mut books, DAY_ONE, "22:30:00");
    run_step(&books, &id, schedule::seat_patient, "seat").unwrap();
    schedule::reschedule_typed_appointment(
        &books.db,
        &as_clinician("lengthen"),
        &id,
        &TypedMove {
            starts_local: &format!("{DAY_ONE}T22:00:00"),
            minutes: 180,
            operatory_id: CHAIR,
            provider_id: MEMBER,
            exam_dentist_id: None,
            double_booking_override: None,
        },
    )
    .unwrap();
    clock_at(&mut books, DAY_TWO, "00:10:00");
    assert_eq!(chosen(&books), Some(id.clone()));
    assert_eq!(card(&books, DAY_ONE, &id).flow, Some(VisitFlow::Seated));
    run_step(&books, &id, schedule::check_out, "check-out").unwrap();
}

fn set_end(books: &Books, id: &str, ends_local: &str) {
    execute(
        &books.db,
        "UPDATE appointment SET ends_local = ?1 WHERE id = ?2",
        [ends_local, id],
    );
}

fn seat_at(books: &mut Books, id: &str, (day, time): (&str, &str)) {
    clock_at(books, day, time);
    run_step(books, id, schedule::seat_patient, "seat").unwrap();
}

#[test]
fn a_seated_visit_still_inside_its_booked_range_after_midnight_outranks_a_scheduled_visit_starting_after_it()
 {
    let (mut books, crossing_id) = crossing();
    seat_at(&mut books, &crossing_id, (DAY_ONE, "23:50:00"));
    clock_at(&mut books, DAY_TWO, "00:05:00");
    book_another(&books, "after", (DAY_TWO, "00:15:00"), 30);
    assert_eq!(chosen(&books), Some(crossing_id));
}

#[test]
fn a_visit_from_yesterday_past_its_booked_end_loses_to_a_visit_that_starts_today() {
    let (mut books, crossing_id) = crossing();
    seat_at(&mut books, &crossing_id, (DAY_ONE, "23:50:00"));
    clock_at(&mut books, DAY_TWO, "00:05:00");
    let after = book_another(&books, "after", (DAY_TWO, "00:15:00"), 30);
    clock_at(&mut books, DAY_TWO, "00:20:00");
    assert_eq!(chosen(&books), Some(after));
}

#[test]
fn a_forgotten_seated_visit_from_last_night_does_not_take_this_mornings_visit_or_its_work() {
    let (mut books, forgotten) = crossing();
    seat_at(&mut books, &forgotten, (DAY_ONE, "23:50:00"));
    clock_at(&mut books, DAY_TWO, "07:00:00");
    let morning = book_another(&books, "morning", (DAY_TWO, "08:30:00"), 30);
    clock_at(&mut books, DAY_TWO, "08:00:00");
    assert_eq!(chosen(&books), Some(morning.clone()));
    let work = complete(&books, "work", DAY_TWO, chosen(&books).as_deref());
    assert_eq!(linked_procedures(&books.db, &morning), [work]);
    assert_eq!(
        linked_procedures(&books.db, &forgotten),
        Vec::<String>::new()
    );
    assert!(offered(&books, DAY_ONE, &forgotten).contains(&VisitAction::CheckOut));
    run_step(&books, &forgotten, schedule::check_out, "close").unwrap();
}

#[test]
fn a_forgotten_visit_from_last_night_is_todays_visit_when_nothing_else_starts_today() {
    let (mut books, forgotten) = crossing();
    seat_at(&mut books, &forgotten, (DAY_ONE, "23:50:00"));
    clock_at(&mut books, DAY_TWO, "08:00:00");
    assert_eq!(chosen(&books), Some(forgotten));
}

#[test]
fn two_visits_from_yesterday_past_their_end_keep_the_ranking_between_them_when_none_starts_today() {
    let (mut books, later) = crossing();
    clock_at(&mut books, DAY_ONE, "20:00:00");
    let earlier = book_another(&books, "earlier", (DAY_ONE, "20:00:00"), 30);
    set_end(&books, &earlier, &format!("{DAY_TWO}T00:40:00"));
    clock_at(&mut books, DAY_TWO, "08:00:00");
    assert_eq!(chosen(&books), Some(later));
    seat_at(&mut books, &earlier, (DAY_ONE, "20:10:00"));
    clock_at(&mut books, DAY_TWO, "08:00:00");
    assert_eq!(chosen(&books), Some(earlier));
}

#[test]
fn a_multi_day_visit_still_inside_its_range_on_the_second_day_ranks_normally() {
    let mut books = office();
    let long = book_at(&mut books, "long", (DAY_ONE, "22:00:00"), 60);
    set_end(&books, &long, &format!("{DAY_THREE}T02:00:00"));
    seat_at(&mut books, &long, (DAY_ONE, "22:30:00"));
    clock_at(&mut books, DAY_TWO, "07:00:00");
    book_another(&books, "morning", (DAY_TWO, "08:30:00"), 30);
    clock_at(&mut books, DAY_TWO, "08:00:00");
    assert_eq!(chosen(&books), Some(long));
}

#[test]
fn a_seated_visit_past_its_end_the_same_day_still_outranks_a_later_scheduled_visit() {
    let mut books = office();
    let seated = book_at(&mut books, "seated", (DAY_ONE, "09:00:00"), 60);
    book_another(&books, "later", (DAY_ONE, "11:00:00"), 30);
    seat_at(&mut books, &seated, (DAY_ONE, "09:30:00"));
    clock_at(&mut books, DAY_ONE, "10:30:00");
    assert_eq!(chosen(&books), Some(seated));
}

#[test]
fn the_second_days_book_does_not_list_the_visit_and_the_first_days_book_still_does() {
    let (mut books, id) = crossing();
    clock_at(&mut books, DAY_TWO, "00:10:00");
    let second = read_book(&books, DAY_TWO);
    assert_eq!(
        second
            .appointments
            .iter()
            .map(|card| card.appointment_id.clone())
            .collect::<Vec<_>>(),
        Vec::<String>::new()
    );
    let first = read_book(&books, DAY_ONE);
    assert_eq!(
        first
            .appointments
            .iter()
            .map(|card| card.appointment_id.clone())
            .collect::<Vec<_>>(),
        [id]
    );
}

#[test]
fn a_no_show_marked_after_midnight_is_listed_on_the_start_day_only() {
    let (mut books, id) = crossing();
    clock_at(&mut books, DAY_TWO, "00:10:00");
    run_step(&books, &id, schedule::mark_no_show, "no-show").unwrap();
    assert_eq!(card(&books, DAY_ONE, &id).status, "no-show");
    assert!(read_book(&books, DAY_TWO).appointments.is_empty());
}

#[test]
fn closing_the_books_through_the_first_day_is_unaffected_by_the_open_crossing_visit() {
    let (mut books, id) = crossing();
    clock_at(&mut books, DAY_TWO, "00:10:00");
    journal::close_the_books(&books.db, &request("close", "close"), date(DAY_ONE)).unwrap();
    let closed: Option<String> = books
        .db
        .conn()
        .query_row(
            "SELECT closed_through FROM practice WHERE id = ?1",
            [PRAKARI_PRACTICE],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(closed.as_deref(), Some(DAY_ONE));
    assert_eq!(card(&books, DAY_ONE, &id).flow, None);
    assert!(
        offered(&books, DAY_ONE, &id).contains(&VisitAction::CheckOut),
        "the open visit can still be closed"
    );
}

#[test]
fn a_seat_recorded_at_ten_to_midnight_can_be_undone_that_night_and_not_after_midnight() {
    let (mut books, id) = crossing();
    clock_at(&mut books, DAY_ONE, "23:50:00");
    run_step(&books, &id, schedule::seat_patient, "seat").unwrap();
    clock_at(&mut books, DAY_ONE, "23:55:00");
    let event = schedule::offered_undo(&books.db, CLINICIAN, &id).unwrap();
    assert!(event.is_some());
    clock_at(&mut books, DAY_TWO, "00:05:00");
    assert_eq!(
        schedule::offered_undo(&books.db, CLINICIAN, &id).unwrap(),
        None
    );
    let refused = schedule::undo_appointment_event(
        &books.db,
        &as_clinician("undo"),
        &id,
        event.as_deref().unwrap(),
    );
    assert!(
        matches!(
            refused,
            Err(CommandError::Booking(BookingError::UndoNotOnEventDay))
        ),
        "{refused:?}"
    );
}

const HYGIENIST: &str = "01JA0000000000000000000C32";
const HYGIENE_EMERGENCY: &str = "01JA0000000000000000000C03";

fn hygiene_visit_with_exam_after_midnight() -> (Books, String) {
    let mut books = office();
    insert_prakari_provider(&books.db, HYGIENIST);
    insert_prakari_provider_office(&books.db, HYGIENIST, PRAKARI_OFFICE, "2020-01-01", None);
    execute(
        &books.db,
        "UPDATE provider SET provider_role = 'hygienist' WHERE id = ?1",
        [HYGIENIST],
    );
    execute(
        &books.db,
        "UPDATE provider SET provider_role = 'dentist' WHERE id = ?1",
        [MEMBER],
    );
    execute(
        &books.db,
        "INSERT INTO appointment_type \
         (id, practice_id, name, color, is_emergency, provider_role, exam_minutes) \
         VALUES (?1, ?2, 'Hygiene emergency', '#336699', 1, 'hygienist', 15)",
        rusqlite::params![HYGIENE_EMERGENCY, PRAKARI_PRACTICE],
    );
    clock_at(&mut books, DAY_ONE, BOOKING_CLOCK);
    let id = schedule::book_typed_appointment(
        &books.db,
        &request("hygiene", "hygiene"),
        &TypedBooking {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            appointment_type_id: HYGIENE_EMERGENCY,
            starts_local: &format!("{DAY_ONE}T23:30:00"),
            minutes: 60,
            operatory_id: CHAIR,
            provider_id: HYGIENIST,
            exam_dentist_id: Some(MEMBER),
            double_booking_override: None,
        },
    )
    .unwrap()
    .appointment_id;
    (books, id)
}

#[test]
fn the_day_book_lists_a_hygiene_visit_on_each_day_where_one_of_its_reservations_starts() {
    let (mut books, id) = hygiene_visit_with_exam_after_midnight();
    clock_at(&mut books, DAY_TWO, "00:10:00");
    for day in [DAY_ONE, DAY_TWO] {
        let listed: Vec<String> = read_book(&books, day)
            .appointments
            .into_iter()
            .map(|card| card.appointment_id)
            .collect();
        assert_eq!(listed, std::slice::from_ref(&id), "{day}");
    }
    assert!(offered(&books, DAY_TWO, &id).contains(&VisitAction::Arrive));
    assert!(read_book(&books, DAY_THREE).appointments.is_empty());
}
