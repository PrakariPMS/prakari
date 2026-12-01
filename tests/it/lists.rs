use crate::common::*;
use chrono::{FixedOffset, NaiveDate, TimeZone};
use prakari::charges;
use prakari::chart_events::{self, StreamType};
use prakari::claims::{
    ClaimError, EobLine, NewClaim, adjudicate_claim, close_claim, create_claim, replay_claim,
    stored_claim, submit_claim_paper,
};
use prakari::clinical_corrections::{self, ClinicalStream};
use prakari::commands::{CommandError, Reader};
use prakari::dates::parse_local_datetime;
use prakari::db::Clock;
use prakari::lab_cases;
use prakari::lists::{self, DueRecall, NextVisit, RecallKind, ShortNoticeItem};
use prakari::local_time::LocalRange;
use prakari::patients::{self, RecallPlan};
use prakari::plans::{self, AppointmentItem, Attachment, PlanTarget, PlanVersion, PlannedItem};
use prakari::receipts::{self, NewAllocation, NewReceipt, ReceiptError};
use prakari::schedule::{self, NewAppointment, Placement, ResourceSegment};

const OPERATORY: &str = "01JA0000000000000000000301";
const SECOND_CODE: &str = "01JA0000000000000000000402";
const SIX_MONTHS: i64 = 6;

struct Desk {
    books: Books,
}

fn desk() -> Desk {
    let books = books();
    insert_prakari_operatory(&books.db, OPERATORY, PRAKARI_OFFICE);
    insert_prakari_provider_office(
        &books.db,
        PRAKARI_PROVIDER,
        PRAKARI_OFFICE,
        "2026-01-01",
        None,
    );
    for weekday in 0..7 {
        for (provider_id, operatory_id) in [(Some(PRAKARI_PROVIDER), None), (None, Some(OPERATORY))]
        {
            insert_prakari_availability_rule(
                &books.db,
                &WeeklyRule {
                    office_id: PRAKARI_OFFICE,
                    provider_id,
                    operatory_id,
                    weekday,
                    start_time: "00:00",
                    end_time: "23:00",
                    effective_from: "2026-01-01",
                    effective_to: None,
                },
            );
        }
    }
    execute(
        &books.db,
        "INSERT INTO recall_setting (practice_id, interval_months) VALUES (?1, ?2)",
        rusqlite::params![PRAKARI_PRACTICE, SIX_MONTHS],
    );
    execute(
        &books.db,
        "INSERT INTO recall_trigger_code (procedure_code_id) VALUES (?1)",
        [CODE],
    );
    Desk { books }
}

fn visit(starts: &'static str, ends: &'static str) -> LocalRange<'static> {
    LocalRange {
        starts_local: Some(starts),
        ends_local: Some(ends),
        start_utc_offset: None,
        end_utc_offset: None,
    }
}

fn book(
    desk: &Desk,
    key: &str,
    chart_id: &str,
    starts: &'static str,
    ends: &'static str,
) -> String {
    let patient_id: String = desk
        .books
        .db
        .conn()
        .query_row(
            "SELECT patient_id FROM chart WHERE id = ?1",
            [chart_id],
            |row| row.get(0),
        )
        .unwrap();
    let range = visit(starts, ends);
    schedule::book_appointment(
        &desk.books.db,
        &request(key, key),
        &NewAppointment {
            patient_id: &patient_id,
            office_id: PRAKARI_OFFICE,
            visit: range,
            operatory: Some(ResourceSegment {
                resource_id: OPERATORY,
                range,
            }),
            dentist: Some(ResourceSegment {
                resource_id: PRAKARI_PROVIDER,
                range,
            }),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap()
    .appointment_id
}

fn visit_on_november_tenth(desk: &Desk, key: &str, chart_id: &str) -> String {
    book(
        desk,
        key,
        chart_id,
        "2026-11-10T09:00:00",
        "2026-11-10T10:00:00",
    )
}

fn cleaning_on(desk: &Desk, key: &str, chart_id: &str, on: &str) -> String {
    complete_on(&desk.books.db, key, chart_id, CODE, date(on))
}

fn enter_in_error(desk: &Desk, key: &str, procedure_id: &str) {
    clinical_corrections::enter_in_error(
        &desk.books.db,
        &request(key, key),
        ClinicalStream::Procedure(procedure_id),
        "charted on the wrong patient",
    )
    .unwrap();
}

fn chart_ids(rows: Vec<DueRecall>) -> Vec<String> {
    rows.into_iter().map(|row| row.chart_id).collect()
}

fn patient_name_of(desk: &Desk) -> String {
    desk.books
        .db
        .conn()
        .query_row(
            "SELECT person.first_name || ' ' || person.last_name FROM patient \
             JOIN person ON person.id = patient.person_id WHERE patient.id = ?1",
            [&desk.books.patient_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn due(desk: &Desk) -> Vec<String> {
    chart_ids(lists::due_recall(&desk.books.db, &READER).unwrap())
}

fn due_unbooked(desk: &Desk) -> Vec<String> {
    chart_ids(lists::due_recall_unbooked(&desk.books.db, &READER).unwrap())
}

fn set_clock_to(desk: &mut Desk, year: i32, month: u32, day: u32, hour: u32, offset_hours: i32) {
    let instant = FixedOffset::east_opt(offset_hours * 3600)
        .unwrap()
        .with_ymd_and_hms(year, month, day, hour, 0, 0)
        .unwrap();
    desk.books.db.set_clock(Clock::Fixed(instant));
}

fn mark_cancelled(desk: &Desk, appointment_id: &str) {
    execute(
        &desk.books.db,
        "UPDATE appointment SET status = 'cancelled' WHERE id = ?1",
        [appointment_id],
    );
}

#[test]
fn patient_whose_recall_interval_has_passed_with_no_later_appointment_is_due_and_unbooked() {
    let desk = desk();
    cleaning_on(&desk, "clean", &desk.books.chart_id, "2026-04-01");
    assert_eq!(due(&desk), std::slice::from_ref(&desk.books.chart_id));
    assert_eq!(
        due_unbooked(&desk),
        std::slice::from_ref(&desk.books.chart_id)
    );
}

#[test]
fn patient_with_a_future_appointment_is_due_but_not_on_the_unbooked_list() {
    let desk = desk();
    cleaning_on(&desk, "clean", &desk.books.chart_id, "2026-04-01");
    visit_on_november_tenth(&desk, "visit", &desk.books.chart_id);
    assert_eq!(due(&desk), std::slice::from_ref(&desk.books.chart_id));
    assert!(due_unbooked(&desk).is_empty());
}

#[test]
fn patient_is_not_due_before_the_interval_has_passed() {
    let desk = desk();
    cleaning_on(&desk, "clean", &desk.books.chart_id, "2026-06-01");
    assert!(due(&desk).is_empty());
    assert!(due_unbooked(&desk).is_empty());
}

#[test]
fn patient_is_due_on_the_day_the_interval_ends() {
    let desk = desk();
    cleaning_on(&desk, "clean", &desk.books.chart_id, "2026-05-03");
    assert_eq!(due(&desk), std::slice::from_ref(&desk.books.chart_id));
}

#[test]
fn patient_is_not_due_the_day_before_the_interval_ends() {
    let desk = desk();
    cleaning_on(&desk, "clean", &desk.books.chart_id, "2026-05-04");
    assert!(due(&desk).is_empty());
}

#[test]
fn due_date_is_judged_on_the_building_local_date_not_the_utc_date() {
    let desk = desk();
    cleaning_on(&desk, "clean", &desk.books.chart_id, "2026-05-04");
    assert_eq!(desk.books.db.now_utc().date(), date("2026-11-04"));
    assert!(due(&desk).is_empty());
}

#[test]
fn patient_becomes_due_when_the_building_local_date_reaches_the_due_date() {
    let mut desk = desk();
    cleaning_on(&desk, "clean", &desk.books.chart_id, "2026-05-04");
    set_clock_to(&mut desk, 2026, 11, 4, 8, -7);
    assert_eq!(due(&desk), std::slice::from_ref(&desk.books.chart_id));
}

#[test]
fn trigger_procedure_entered_in_error_does_not_start_the_interval() {
    let desk = desk();
    let procedure_id = cleaning_on(&desk, "clean", &desk.books.chart_id, "2026-04-01");
    enter_in_error(&desk, "error", &procedure_id);
    assert!(due(&desk).is_empty());
}

#[test]
fn a_later_completed_trigger_procedure_restarts_the_interval() {
    let desk = desk();
    cleaning_on(&desk, "old", &desk.books.chart_id, "2026-04-01");
    cleaning_on(&desk, "new", &desk.books.chart_id, "2026-09-01");
    assert!(due(&desk).is_empty());
}

#[test]
fn an_earlier_completed_trigger_procedure_does_not_hide_the_latest_one_that_is_due() {
    let desk = desk();
    cleaning_on(&desk, "old", &desk.books.chart_id, "2026-01-15");
    cleaning_on(&desk, "new", &desk.books.chart_id, "2026-04-01");
    let rows = lists::due_recall(&desk.books.db, &READER).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].last_trigger_date, date("2026-04-01"));
}

#[test]
fn entered_in_error_latest_trigger_falls_back_to_the_previous_completed_one() {
    let desk = desk();
    cleaning_on(&desk, "old", &desk.books.chart_id, "2026-04-01");
    let newer = cleaning_on(&desk, "new", &desk.books.chart_id, "2026-10-01");
    enter_in_error(&desk, "error", &newer);
    let rows = lists::due_recall(&desk.books.db, &READER).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].last_trigger_date, date("2026-04-01"));
}

#[test]
fn procedure_that_is_not_a_trigger_code_does_not_start_recall() {
    let desk = desk();
    insert_code(&desk.books.db, SECOND_CODE, "T0010");
    complete_on(
        &desk.books.db,
        "other",
        &desk.books.chart_id,
        SECOND_CODE,
        date("2026-04-01"),
    );
    assert!(due(&desk).is_empty());
}

#[test]
fn any_configured_trigger_code_starts_recall() {
    let desk = desk();
    insert_code(&desk.books.db, SECOND_CODE, "T0010");
    execute(
        &desk.books.db,
        "INSERT INTO recall_trigger_code (procedure_code_id) VALUES (?1)",
        [SECOND_CODE],
    );
    complete_on(
        &desk.books.db,
        "exam",
        &desk.books.chart_id,
        SECOND_CODE,
        date("2026-04-01"),
    );
    assert_eq!(due(&desk), std::slice::from_ref(&desk.books.chart_id));
}

#[test]
fn practice_without_recall_configuration_has_nothing_due() {
    let desk = desk();
    cleaning_on(&desk, "clean", &desk.books.chart_id, "2026-04-01");
    execute(&desk.books.db, "DELETE FROM recall_setting", []);
    assert!(due(&desk).is_empty());
}

#[test]
fn patient_without_a_trigger_procedure_is_not_due() {
    let desk = desk();
    assert!(due(&desk).is_empty());
}

#[test]
fn interval_counts_calendar_months_and_clamps_to_the_end_of_a_shorter_month() {
    let mut desk = desk();
    execute(
        &desk.books.db,
        "UPDATE recall_setting SET interval_months = 6",
        [],
    );
    cleaning_on(&desk, "clean", &desk.books.chart_id, "2025-08-31");
    set_clock_to(&mut desk, 2026, 2, 27, 12, -7);
    assert!(due(&desk).is_empty());
    set_clock_to(&mut desk, 2026, 2, 28, 12, -7);
    let rows = lists::due_recall(&desk.books.db, &READER).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].due_date, date("2026-02-28"));
}

#[test]
fn row_carries_chart_patient_last_trigger_date_due_date_and_whole_months_overdue() {
    let desk = desk();
    cleaning_on(&desk, "clean", &desk.books.chart_id, "2026-04-01");
    let rows = lists::due_recall(&desk.books.db, &READER).unwrap();
    assert_eq!(
        rows,
        [DueRecall {
            chart_id: desk.books.chart_id.clone(),
            patient_id: desk.books.patient_id.clone(),
            patient_name: patient_name_of(&desk),
            last_trigger_date: date("2026-04-01"),
            due_date: NaiveDate::from_ymd_opt(2026, 10, 1).unwrap(),
            months_overdue: 1,
            interval_months: 6,
            recall_kind: RecallKind::Prophy,
            counted_from: date("2026-04-01"),
            next_visit: None,
            next_visit_withheld: false,
            bookable: true,
            last_contact: None,
        }]
    );
}

#[test]
fn months_overdue_counts_only_whole_months_since_the_due_date() {
    let desk = desk();
    cleaning_on(&desk, "clean", &desk.books.chart_id, "2026-02-03");
    let rows = lists::due_recall(&desk.books.db, &READER).unwrap();
    assert_eq!(rows[0].due_date, date("2026-08-03"));
    assert_eq!(rows[0].months_overdue, 3);
    cleaning_on(&desk, "later", &desk.books.chart_id, "2026-02-04");
    let rows = lists::due_recall(&desk.books.db, &READER).unwrap();
    assert_eq!(rows[0].due_date, date("2026-08-04"));
    assert_eq!(rows[0].months_overdue, 2);
}

#[test]
fn month_ending_on_the_30th_counts_as_a_whole_month_after_a_due_date_on_the_31st() {
    let mut desk = desk();
    execute(
        &desk.books.db,
        "UPDATE recall_setting SET interval_months = 1",
        [],
    );
    cleaning_on(&desk, "clean", &desk.books.chart_id, "2026-07-31");
    set_clock_to(&mut desk, 2026, 9, 30, 12, -7);
    let rows = lists::due_recall(&desk.books.db, &READER).unwrap();
    assert_eq!(rows[0].due_date, date("2026-08-31"));
    assert_eq!(rows[0].months_overdue, 1);
}

#[test]
fn second_month_after_a_due_date_on_the_31st_is_not_reached_on_the_30th() {
    let mut desk = desk();
    execute(
        &desk.books.db,
        "UPDATE recall_setting SET interval_months = 1",
        [],
    );
    cleaning_on(&desk, "clean", &desk.books.chart_id, "2026-07-31");
    set_clock_to(&mut desk, 2026, 10, 30, 12, -7);
    let rows = lists::due_recall(&desk.books.db, &READER).unwrap();
    assert_eq!(rows[0].due_date, date("2026-08-31"));
    assert_eq!(rows[0].months_overdue, 1);
}

fn enrolled(desk: &Desk, key: &str, first: &str, last: &str) -> (String, String) {
    let (patient_id, _) = new_patient(&desk.books.db, key, first, last);
    let chart_id = office_chart(&desk.books.db, &patient_id);
    (patient_id, chart_id)
}

fn set_interval(desk: &Desk, patient_id: &str, months: Option<i64>) {
    execute(
        &desk.books.db,
        "UPDATE patient SET recall_interval_months = ?2 WHERE id = ?1",
        rusqlite::params![patient_id, months],
    );
}

fn recall_from(desk: &Desk, patient_id: &str) -> Option<String> {
    desk.books
        .db
        .conn()
        .query_row(
            "SELECT recall_from FROM patient WHERE id = ?1",
            [patient_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn set_plan(desk: &Desk, key: &str, patient_id: &str, months: u32, restart: bool) {
    patients::set_recall_plan(
        &desk.books.db,
        &request(key, key),
        &RecallPlan {
            patient_id,
            interval_months: Some(months),
            kind: RecallKind::PerioMaintenance,
            restart,
        },
    )
    .unwrap();
}

#[test]
fn each_patient_is_due_by_their_own_interval_and_the_practice_interval_applies_only_without_one() {
    let mut desk = desk();
    let (healthy_id, healthy_chart) = enrolled(&desk, "helen", "Helen", "Hale");
    let (perio_id, perio_chart) = enrolled(&desk, "petra", "Petra", "Moss");
    let (low_id, low_chart) = enrolled(&desk, "lowell", "Lowell", "Risk");
    cleaning_on(&desk, "helen-clean", &healthy_chart, "2026-02-10");
    cleaning_on(&desk, "petra-clean", &perio_chart, "2026-08-01");
    cleaning_on(&desk, "lowell-clean", &low_chart, "2025-12-15");
    set_interval(&desk, &perio_id, Some(3));
    set_interval(&desk, &low_id, Some(12));
    set_clock_to(&mut desk, 2026, 11, 10, 12, -7);
    let rows = lists::due_recall(&desk.books.db, &READER).unwrap();
    assert_eq!(
        rows.iter()
            .map(|row| row.patient_id.as_str())
            .collect::<Vec<_>>(),
        [healthy_id.as_str(), perio_id.as_str()]
    );
    assert_eq!(rows[0].due_date, date("2026-08-10"));
    assert_eq!(rows[0].months_overdue, 3);
    assert_eq!(rows[0].interval_months, 6);
    assert_eq!(rows[0].counted_from, date("2026-02-10"));
    assert_eq!(rows[0].recall_kind, RecallKind::Prophy);
    assert_eq!(rows[0].last_trigger_date, date("2026-02-10"));
    assert_eq!(rows[1].due_date, date("2026-11-01"));
    assert_eq!(rows[1].months_overdue, 0);
    assert_eq!(rows[1].interval_months, 3);
    assert_eq!(rows[1].counted_from, date("2026-08-01"));
    assert_eq!(rows[1].recall_kind, RecallKind::Prophy);
    assert_eq!(rows[1].last_trigger_date, date("2026-08-01"));
}

#[test]
fn restarting_the_plan_counts_the_due_date_from_that_day_not_from_the_last_prophy() {
    let mut desk = desk();
    cleaning_on(&desk, "clean", &desk.books.chart_id, "2026-06-01");
    set_clock_to(&mut desk, 2026, 11, 10, 12, -7);
    set_plan(&desk, "plan", &desk.books.patient_id, 3, true);
    set_clock_to(&mut desk, 2027, 2, 9, 12, -7);
    assert!(due(&desk).is_empty());
    set_clock_to(&mut desk, 2027, 2, 10, 12, -7);
    let rows = lists::due_recall(&desk.books.db, &READER).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].patient_id, desk.books.patient_id);
    assert_eq!(rows[0].due_date, date("2027-02-10"));
    assert_eq!(rows[0].counted_from, date("2026-11-10"));
    assert_eq!(rows[0].recall_kind, RecallKind::PerioMaintenance);
    assert_eq!(rows[0].interval_months, 3);
    assert_eq!(rows[0].last_trigger_date, date("2026-06-01"));
    assert_eq!(rows[0].months_overdue, 0);
}

#[test]
fn changing_the_interval_without_a_restart_still_counts_from_the_last_recall_visit() {
    let mut desk = desk();
    cleaning_on(&desk, "clean", &desk.books.chart_id, "2026-06-01");
    set_clock_to(&mut desk, 2026, 11, 10, 12, -7);
    set_plan(&desk, "plan", &desk.books.patient_id, 3, false);
    let rows = lists::due_recall(&desk.books.db, &READER).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].due_date, date("2026-09-01"));
    assert_eq!(rows[0].months_overdue, 2);
    assert_eq!(rows[0].counted_from, date("2026-06-01"));
    assert_eq!(rows[0].interval_months, 3);
    assert_eq!(rows[0].recall_kind, RecallKind::PerioMaintenance);
    assert_eq!(rows[0].last_trigger_date, date("2026-06-01"));
    assert_eq!(recall_from(&desk, &desk.books.patient_id), None);
}

#[test]
fn a_recall_visit_after_the_restart_day_becomes_the_base_again() {
    let mut desk = desk();
    cleaning_on(&desk, "clean", &desk.books.chart_id, "2026-06-01");
    set_clock_to(&mut desk, 2026, 11, 10, 12, -7);
    set_plan(&desk, "plan", &desk.books.patient_id, 3, true);
    set_clock_to(&mut desk, 2027, 2, 12, 12, -7);
    cleaning_on(&desk, "later", &desk.books.chart_id, "2027-02-12");
    set_clock_to(&mut desk, 2027, 5, 11, 12, -7);
    assert!(due(&desk).is_empty());
    set_clock_to(&mut desk, 2027, 5, 12, 12, -7);
    let rows = lists::due_recall(&desk.books.db, &READER).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].due_date, date("2027-05-12"));
    assert_eq!(rows[0].counted_from, date("2027-02-12"));
    assert_eq!(rows[0].last_trigger_date, date("2027-02-12"));
    assert_eq!(rows[0].interval_months, 3);
    assert_eq!(rows[0].recall_kind, RecallKind::PerioMaintenance);
    assert_eq!(
        recall_from(&desk, &desk.books.patient_id).as_deref(),
        Some("2026-11-10")
    );
}

#[test]
fn patient_due_today_is_zero_months_overdue() {
    let desk = desk();
    cleaning_on(&desk, "clean", &desk.books.chart_id, "2026-05-03");
    let rows = lists::due_recall(&desk.books.db, &READER).unwrap();
    assert_eq!(rows[0].months_overdue, 0);
}

#[test]
fn due_row_with_a_future_visit_shows_it_and_is_not_bookable() {
    let desk = desk();
    cleaning_on(&desk, "clean", &desk.books.chart_id, "2026-04-01");
    let appointment_id = visit_on_november_tenth(&desk, "visit", &desk.books.chart_id);
    let rows = lists::due_recall(&desk.books.db, &READER).unwrap();
    assert_eq!(rows.len(), 1);
    assert!(!rows[0].bookable);
    let next = rows[0].next_visit.as_ref().unwrap();
    assert_eq!(next.appointment_id, appointment_id);
    assert_eq!(next.date, date("2026-11-10"));
}

#[test]
fn cancelled_visit_leaves_the_due_row_bookable_with_no_next_visit() {
    let desk = desk();
    cleaning_on(&desk, "clean", &desk.books.chart_id, "2026-04-01");
    let appointment_id = visit_on_november_tenth(&desk, "visit", &desk.books.chart_id);
    mark_cancelled(&desk, &appointment_id);
    let rows = lists::due_recall(&desk.books.db, &READER).unwrap();
    assert!(rows[0].bookable);
    assert_eq!(rows[0].next_visit, None);
}

#[test]
fn cancelled_future_appointment_does_not_hide_the_patient() {
    let desk = desk();
    cleaning_on(&desk, "clean", &desk.books.chart_id, "2026-04-01");
    let appointment_id = visit_on_november_tenth(&desk, "visit", &desk.books.chart_id);
    mark_cancelled(&desk, &appointment_id);
    assert_eq!(
        due_unbooked(&desk),
        std::slice::from_ref(&desk.books.chart_id)
    );
}

#[test]
fn no_show_future_appointment_does_not_hide_the_patient() {
    let desk = desk();
    cleaning_on(&desk, "clean", &desk.books.chart_id, "2026-04-01");
    let appointment_id = visit_on_november_tenth(&desk, "visit", &desk.books.chart_id);
    execute(
        &desk.books.db,
        "UPDATE appointment SET status = 'no-show' WHERE id = ?1",
        [&appointment_id],
    );
    assert_eq!(
        due_unbooked(&desk),
        std::slice::from_ref(&desk.books.chart_id)
    );
}

#[test]
fn appointment_already_in_the_past_does_not_hide_the_patient() {
    let desk = desk();
    cleaning_on(&desk, "clean", &desk.books.chart_id, "2026-04-01");
    book(
        &desk,
        "past",
        &desk.books.chart_id,
        "2026-11-03T08:00:00",
        "2026-11-03T09:00:00",
    );
    assert_eq!(
        due_unbooked(&desk),
        std::slice::from_ref(&desk.books.chart_id)
    );
}

#[test]
fn appointment_later_today_hides_the_patient() {
    let desk = desk();
    cleaning_on(&desk, "clean", &desk.books.chart_id, "2026-04-01");
    book(
        &desk,
        "tonight",
        &desk.books.chart_id,
        "2026-11-03T21:00:00",
        "2026-11-03T22:00:00",
    );
    assert!(due_unbooked(&desk).is_empty());
}

#[test]
fn appointment_starting_exactly_now_does_not_hide_the_patient() {
    let desk = desk();
    cleaning_on(&desk, "clean", &desk.books.chart_id, "2026-04-01");
    book(
        &desk,
        "starting-now",
        &desk.books.chart_id,
        "2026-11-03T19:00:00",
        "2026-11-03T20:00:00",
    );
    assert_eq!(
        due_unbooked(&desk),
        std::slice::from_ref(&desk.books.chart_id)
    );
}

#[test]
fn another_patients_future_appointment_does_not_hide_this_patient() {
    let desk = desk();
    let (other_patient, _) = new_patient(&desk.books.db, "grace", "Grace", "Hopper");
    let other_chart = office_chart(&desk.books.db, &other_patient);
    cleaning_on(&desk, "clean", &desk.books.chart_id, "2026-04-01");
    visit_on_november_tenth(&desk, "visit", &other_chart);
    assert_eq!(
        due_unbooked(&desk),
        std::slice::from_ref(&desk.books.chart_id)
    );
}

#[test]
fn patient_entered_in_error_is_not_due() {
    let desk = desk();
    cleaning_on(&desk, "clean", &desk.books.chart_id, "2026-04-01");
    execute(
        &desk.books.db,
        "UPDATE patient SET record_state = 'entered_in_error' WHERE id = ?1",
        [&desk.books.patient_id],
    );
    assert!(due(&desk).is_empty());
}

#[test]
fn due_rows_are_ordered_by_due_date_then_chart() {
    let desk = desk();
    let (other_patient, _) = new_patient(&desk.books.db, "grace", "Grace", "Hopper");
    let other_chart = office_chart(&desk.books.db, &other_patient);
    cleaning_on(&desk, "late", &desk.books.chart_id, "2026-04-01");
    cleaning_on(&desk, "early", &other_chart, "2026-01-01");
    assert_eq!(due(&desk), [other_chart, desk.books.chart_id.clone()]);
}

const SIX_THOUSAND: i64 = 6_000;
const FOUR_THOUSAND: i64 = 4_000;
const TWO_THOUSAND: i64 = 2_000;
const CARRIER: &str = "01JA0000000000000000000200";
const PLAN: &str = "01JA0000000000000000000201";
const COVERAGE: &str = "01JA0000000000000000000202";
const MISSING_ID: &str = "01JA00000000000000000009ZZ";

fn placement(times: (&'static str, &'static str)) -> Placement<'static> {
    let visit = visit(times.0, times.1);
    Placement {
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
    }
}

fn make_asap(desk: &Desk, appointment_id: &str) {
    execute(
        &desk.books.db,
        "UPDATE appointment SET asap = 1 WHERE id = ?1",
        [appointment_id],
    );
}

fn asap_visit(desk: &Desk, key: &str) -> String {
    let appointment_id = visit_on_november_tenth(desk, key, &desk.books.chart_id);
    make_asap(desk, &appointment_id);
    appointment_id
}

fn planned_item(desk: &Desk, key: &str) -> String {
    let items = [PlannedItem {
        procedure_code_id: CODE,
        phase: 1,
        target: None,
        material: None,
        alloy: None,
    }];
    let version_id = plans::save_plan_version(
        &desk.books.db,
        &request(key, key),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &desk.books.chart_id,
            },
            label: "Option A",
            items: &items,
        },
    )
    .unwrap()
    .version_id;
    desk.books
        .db
        .conn()
        .query_row(
            "SELECT id FROM treatment_plan_item WHERE version_id = ?1",
            [&version_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn attach(desk: &Desk, key: &str, appointment_id: &str, item: AppointmentItem) {
    plans::attach_to_appointment(
        &desk.books.db,
        &request(key, key),
        &Attachment {
            appointment_id,
            item,
        },
    )
    .unwrap();
}

fn short_notice_ids(desk: &Desk) -> Vec<String> {
    lists::short_notice(&desk.books.db, &READER)
        .unwrap()
        .into_iter()
        .map(|row| row.appointment_id)
        .collect()
}

fn plan_item_ids(desk: &Desk, appointment_id: &str) -> Vec<Option<String>> {
    let rows = lists::short_notice(&desk.books.db, &READER).unwrap();
    let row = rows
        .into_iter()
        .find(|row| row.appointment_id == appointment_id)
        .unwrap();
    row.items
        .into_iter()
        .map(|item| item.plan_item_id)
        .collect()
}

fn charged_procedure(desk: &Desk, key: &str) -> String {
    let procedure_id = cleaning_on(
        desk,
        &format!("{key}-complete"),
        &desk.books.chart_id,
        "2026-11-03",
    );
    charges::post_charge(&desk.books.db, &request(key, "hash"), &procedure_id).unwrap();
    procedure_id
}

fn receive(desk: &Desk, key: &str, amount_cents: i64, allocations: &[NewAllocation]) -> String {
    receipts::post_receipt(
        &desk.books.db,
        &request(key, "hash"),
        &NewReceipt {
            office_id: PRAKARI_OFFICE,
            payer_person_id: &desk.books.person_id,
            method: "cash",
            source: None,
            amount_cents,
            allocations,
        },
    )
    .unwrap()
}

fn allocation(procedure_id: &str, amount_cents: i64) -> NewAllocation<'_> {
    NewAllocation {
        procedure_id,
        amount_cents,
    }
}

fn apply(
    desk: &Desk,
    key: &str,
    receipt_id: &str,
    allocations: &[NewAllocation],
) -> Result<String, CommandError> {
    receipts::apply_patient_credit(&desk.books.db, &request(key, key), receipt_id, allocations)
}

fn unallocated(desk: &Desk) -> Vec<(String, i64)> {
    lists::unallocated_payments(&desk.books.db, &READER)
        .unwrap()
        .into_iter()
        .map(|row| (row.receipt_id, row.unallocated_cents))
        .collect()
}

fn receipt_with_credit_remainder(desk: &Desk) -> (String, String) {
    let procedure_id = charged_procedure(desk, "charge");
    let receipt_id = receive(
        desk,
        "receipt",
        SIX_THOUSAND,
        &[allocation(&procedure_id, FOUR_THOUSAND)],
    );
    (receipt_id, procedure_id)
}

fn account_balance(desk: &Desk, role: &str) -> i64 {
    count(
        &desk.books.db,
        &format!(
            "SELECT COALESCE(SUM(line.credit_cents - line.debit_cents), 0) FROM journal_line line \
             JOIN account ON account.id = line.account_id WHERE account.role = '{role}'"
        ),
    )
}

fn claim_desk() -> Desk {
    let desk = desk();
    let db = &desk.books.db;
    set_practice_fee(db, 20_000);
    execute(
        db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Delta')",
        [CARRIER, PRAKARI_PRACTICE],
    );
    execute(
        db,
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, deductible_kind, coinsurance_kind, \
          coinsurance_percent, annual_max_kind) \
         VALUES (?1, ?2, ?3, 'PPO', 'unknown', 'percent', 80, 'unlimited')",
        [PLAN, PRAKARI_PRACTICE, CARRIER],
    );
    execute(
        db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, effective_from) \
         VALUES (?1, ?2, ?3, ?4, 'self', 'primary', '2020-01-01')",
        [COVERAGE, &desk.books.chart_id, PLAN, &desk.books.person_id],
    );
    file_billing_identifiers(db);
    desk
}

fn new_claim(desk: &Desk, key: &str) -> String {
    let procedure_id = cleaning_on(
        desk,
        &format!("{key}-complete"),
        &desk.books.chart_id,
        "2026-11-03",
    );
    create_claim(
        &desk.books.db,
        &request(key, "hash"),
        &NewClaim {
            chart_id: &desk.books.chart_id,
            coverage_id: COVERAGE,
            procedure_ids: &[&procedure_id],
        },
    )
    .unwrap()
}

fn submitted_claim(desk: &Desk, key: &str) -> String {
    let claim_id = new_claim(desk, key);
    submit_claim_paper(
        &desk.books.db,
        &request(&format!("{key}-submit"), "hash"),
        &claim_id,
    )
    .unwrap();
    claim_id
}

fn close(desk: &Desk, key: &str, claim_id: &str) -> Result<String, CommandError> {
    close_claim(&desk.books.db, &request(key, key), claim_id)
}

fn open_claim_ids(desk: &Desk) -> Vec<String> {
    lists::open_claims(&desk.books.db, &READER)
        .unwrap()
        .into_iter()
        .map(|row| row.claim_id)
        .collect()
}

#[test]
fn asap_appointment_is_listed_with_its_plan_items() {
    let desk = desk();
    let appointment_id = asap_visit(&desk, "asap");
    let first = planned_item(&desk, "plan");
    attach(
        &desk,
        "attach",
        &appointment_id,
        AppointmentItem::PlanItem(&first),
    );
    assert_eq!(
        short_notice_ids(&desk),
        std::slice::from_ref(&appointment_id)
    );
    assert_eq!(plan_item_ids(&desk, &appointment_id), [Some(first)]);
}

#[test]
fn short_notice_items_keep_plan_items_and_completed_procedures_and_drop_procedures_entered_in_error()
 {
    let desk = desk();
    let appointment_id = asap_visit(&desk, "asap");
    let plan_item = planned_item(&desk, "plan");
    let kept = cleaning_on(&desk, "kept", &desk.books.chart_id, "2026-11-03");
    let withdrawn = cleaning_on(&desk, "withdrawn", &desk.books.chart_id, "2026-11-04");
    enter_in_error(&desk, "withdraw", &withdrawn);
    attach(
        &desk,
        "attach-plan",
        &appointment_id,
        AppointmentItem::PlanItem(&plan_item),
    );
    attach(
        &desk,
        "attach-withdrawn",
        &appointment_id,
        AppointmentItem::Procedure(&withdrawn),
    );
    attach(
        &desk,
        "attach-kept",
        &appointment_id,
        AppointmentItem::Procedure(&kept),
    );
    let items: Vec<(Option<String>, Option<String>)> = lists::short_notice(&desk.books.db, &READER)
        .unwrap()
        .into_iter()
        .find(|row| row.appointment_id == appointment_id)
        .unwrap()
        .items
        .into_iter()
        .map(|item| (item.plan_item_id, item.procedure_id))
        .collect();
    assert_eq!(items, [(Some(plan_item), None), (None, Some(kept))]);
}

#[test]
fn row_carries_chart_office_and_local_start_of_the_asap_appointment() {
    let desk = desk();
    let appointment_id = asap_visit(&desk, "asap");
    let rows = lists::short_notice(&desk.books.db, &READER).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].appointment_id, appointment_id);
    assert_eq!(rows[0].chart_id, desk.books.chart_id);
    assert_eq!(rows[0].office_id, PRAKARI_OFFICE);
    assert_eq!(rows[0].starts_local, "2026-11-10T09:00:00");
    assert!(rows[0].items.is_empty());
}

#[test]
fn rescheduling_an_asap_appointment_keeps_it_listed_with_the_same_items() {
    let desk = desk();
    let appointment_id = asap_visit(&desk, "asap");
    let item = planned_item(&desk, "plan");
    attach(
        &desk,
        "attach",
        &appointment_id,
        AppointmentItem::PlanItem(&item),
    );
    schedule::reschedule_appointment(
        &desk.books.db,
        &request("move", "move"),
        &appointment_id,
        &placement(("2026-11-12T13:00:00", "2026-11-12T14:00:00")),
    )
    .unwrap();
    let rows = lists::short_notice(&desk.books.db, &READER).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].appointment_id, appointment_id);
    assert_eq!(rows[0].starts_local, "2026-11-12T13:00:00");
    assert_eq!(
        rows[0].items,
        [ShortNoticeItem {
            plan_item_id: Some(item),
            procedure_id: None,
        }]
    );
}

#[test]
fn procedure_items_are_listed_beside_plan_items() {
    let desk = desk();
    let appointment_id = asap_visit(&desk, "asap");
    let item = planned_item(&desk, "plan");
    let procedure_id = cleaning_on(&desk, "done", &desk.books.chart_id, "2026-11-03");
    attach(
        &desk,
        "attach-plan",
        &appointment_id,
        AppointmentItem::PlanItem(&item),
    );
    attach(
        &desk,
        "attach-procedure",
        &appointment_id,
        AppointmentItem::Procedure(&procedure_id),
    );
    let rows = lists::short_notice(&desk.books.db, &READER).unwrap();
    assert_eq!(
        rows[0].items,
        [
            ShortNoticeItem {
                plan_item_id: Some(item),
                procedure_id: None,
            },
            ShortNoticeItem {
                plan_item_id: None,
                procedure_id: Some(procedure_id),
            },
        ]
    );
}

#[test]
fn appointment_that_is_not_asap_is_not_on_short_notice() {
    let desk = desk();
    visit_on_november_tenth(&desk, "plain", &desk.books.chart_id);
    assert!(short_notice_ids(&desk).is_empty());
}

#[test]
fn cancelled_asap_appointment_is_not_on_short_notice() {
    let desk = desk();
    let appointment_id = asap_visit(&desk, "asap");
    mark_cancelled(&desk, &appointment_id);
    assert!(short_notice_ids(&desk).is_empty());
}

#[test]
fn short_notice_rows_are_ordered_by_start_then_id() {
    let desk = desk();
    let (other_patient, _) = new_patient(&desk.books.db, "grace", "Grace", "Hopper");
    let other_chart = office_chart(&desk.books.db, &other_patient);
    let later = book(
        &desk,
        "later",
        &desk.books.chart_id,
        "2026-11-11T09:00:00",
        "2026-11-11T10:00:00",
    );
    let earlier = visit_on_november_tenth(&desk, "earlier", &other_chart);
    make_asap(&desk, &later);
    make_asap(&desk, &earlier);
    assert_eq!(short_notice_ids(&desk), [earlier, later]);
}

#[test]
fn receipt_with_a_patient_credit_remainder_is_listed_with_the_unallocated_amount() {
    let desk = desk();
    let (receipt_id, _) = receipt_with_credit_remainder(&desk);
    assert_eq!(unallocated(&desk), [(receipt_id, TWO_THOUSAND)]);
    assert_eq!(account_balance(&desk, "patient_credit"), TWO_THOUSAND);
}

#[test]
fn unallocated_row_carries_office_and_receipt_amount() {
    let desk = desk();
    let (receipt_id, _) = receipt_with_credit_remainder(&desk);
    let rows = lists::unallocated_payments(&desk.books.db, &READER).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].receipt_id, receipt_id);
    assert_eq!(rows[0].office_id, PRAKARI_OFFICE);
    assert_eq!(rows[0].amount_cents, SIX_THOUSAND);
    assert_eq!(rows[0].unallocated_cents, TWO_THOUSAND);
}

#[test]
fn fully_allocated_receipt_is_not_unallocated() {
    let desk = desk();
    let procedure_id = charged_procedure(&desk, "charge");
    receive(
        &desk,
        "receipt",
        FOUR_THOUSAND,
        &[allocation(&procedure_id, FOUR_THOUSAND)],
    );
    assert!(unallocated(&desk).is_empty());
}

#[test]
fn receipt_with_no_allocation_is_unallocated_for_its_whole_amount() {
    let desk = desk();
    let receipt_id = receive(&desk, "receipt", SIX_THOUSAND, &[]);
    assert_eq!(unallocated(&desk), [(receipt_id, SIX_THOUSAND)]);
}

#[test]
fn allocating_the_remainder_removes_the_unallocated_row() {
    let desk = desk();
    let (receipt_id, procedure_id) = receipt_with_credit_remainder(&desk);
    apply(
        &desk,
        "apply",
        &receipt_id,
        &[allocation(&procedure_id, TWO_THOUSAND)],
    )
    .unwrap();
    assert!(unallocated(&desk).is_empty());
}

#[test]
fn allocating_part_of_the_remainder_leaves_the_rest_listed() {
    let desk = desk();
    let (receipt_id, procedure_id) = receipt_with_credit_remainder(&desk);
    apply(
        &desk,
        "apply",
        &receipt_id,
        &[allocation(&procedure_id, 500)],
    )
    .unwrap();
    assert_eq!(unallocated(&desk), [(receipt_id, 1_500)]);
}

#[test]
fn applying_credit_debits_patient_credit_and_credits_receivable_on_the_charge() {
    let desk = desk();
    let (receipt_id, procedure_id) = receipt_with_credit_remainder(&desk);
    let before_receivable = count(
        &desk.books.db,
        "SELECT COALESCE(SUM(debit_cents - credit_cents), 0) FROM journal_line \
         WHERE procedure_id IS NOT NULL",
    );
    apply(
        &desk,
        "apply",
        &receipt_id,
        &[allocation(&procedure_id, TWO_THOUSAND)],
    )
    .unwrap();
    assert_eq!(account_balance(&desk, "patient_credit"), 0);
    let after_receivable = count(
        &desk.books.db,
        "SELECT COALESCE(SUM(debit_cents - credit_cents), 0) FROM journal_line \
         WHERE procedure_id IS NOT NULL",
    );
    assert_eq!(before_receivable - after_receivable, TWO_THOUSAND);
    let (responsible, office, chart): (String, String, String) = desk
        .books
        .db
        .conn()
        .query_row(
            "SELECT line.responsible_person_id, line.office_id, line.chart_id FROM journal_line line \
             JOIN journal_entry entry ON entry.id = line.entry_id \
             JOIN account ON account.id = line.account_id AND account.role = 'accounts_receivable' \
             WHERE line.credit_cents = ?1 AND entry.command_id IN \
                   (SELECT id FROM command WHERE operation = 'apply_patient_credit')",
            [TWO_THOUSAND],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(responsible, desk.books.person_id);
    assert_eq!(office, PRAKARI_OFFICE);
    assert_eq!(chart, desk.books.chart_id);
    assert_eq!(unbalanced_entries(&desk.books.db), 0);
}

struct ApplyLine {
    role: String,
    office_id: String,
    responsible_person_id: Option<String>,
    debit_cents: i64,
    credit_cents: i64,
}

fn apply_entry_lines(desk: &Desk) -> Vec<ApplyLine> {
    let mut statement = desk
        .books
        .db
        .conn()
        .prepare(
            "SELECT account.role, line.office_id, line.responsible_person_id, \
                    line.debit_cents, line.credit_cents \
             FROM journal_line line \
             JOIN journal_entry entry ON entry.id = line.entry_id \
             JOIN account ON account.id = line.account_id \
             JOIN command ON command.id = entry.command_id \
             WHERE command.operation = 'apply_patient_credit'",
        )
        .unwrap();
    statement
        .query_map([], |row| {
            Ok(ApplyLine {
                role: row.get(0)?,
                office_id: row.get(1)?,
                responsible_person_id: row.get(2)?,
                debit_cents: row.get(3)?,
                credit_cents: row.get(4)?,
            })
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn receive_at(
    desk: &Desk,
    key: &str,
    office_id: &str,
    payer_person_id: &str,
    amount_cents: i64,
) -> String {
    receipts::post_receipt(
        &desk.books.db,
        &request(key, "hash"),
        &NewReceipt {
            office_id,
            payer_person_id,
            method: "cash",
            source: None,
            amount_cents,
            allocations: &[],
        },
    )
    .unwrap()
}

#[test]
fn applied_credit_puts_the_charges_responsible_person_on_receivable_and_the_payer_on_patient_credit()
 {
    let desk = desk();
    let procedure_id = charged_procedure(&desk, "charge");
    let guarantor = new_person(&desk.books.db, "guarantor", "Grace");
    set_responsible(
        &desk.books.db,
        "new-party",
        &desk.books.patient_id,
        &guarantor,
        "2026-01-01",
    );
    let receipt_id = receive_at(&desk, "receipt", PRAKARI_OFFICE, &guarantor, SIX_THOUSAND);
    apply(
        &desk,
        "apply",
        &receipt_id,
        &[allocation(&procedure_id, TWO_THOUSAND)],
    )
    .unwrap();
    let lines = apply_entry_lines(&desk);
    let receivable = lines
        .iter()
        .find(|line| line.role == "accounts_receivable")
        .unwrap();
    assert_eq!(receivable.credit_cents, TWO_THOUSAND);
    assert_eq!(
        receivable.responsible_person_id.as_deref(),
        Some(desk.books.person_id.as_str())
    );
    let patient_credit = lines
        .iter()
        .find(|line| line.role == "patient_credit")
        .unwrap();
    assert_eq!(patient_credit.debit_cents, TWO_THOUSAND);
    assert_eq!(
        patient_credit.responsible_person_id.as_deref(),
        Some(guarantor.as_str())
    );
    assert_eq!(unbalanced_entries(&desk.books.db), 0);
}

#[test]
fn applied_credit_taken_at_another_office_debits_patient_credit_there_and_credits_receivable_at_the_charge_office()
 {
    let desk = desk();
    insert_prakari_chicago_office(&desk.books.db);
    let procedure_id = charged_procedure(&desk, "charge");
    let receipt_id = receive_at(
        &desk,
        "receipt",
        PRAKARI_CHICAGO_OFFICE,
        &desk.books.person_id,
        SIX_THOUSAND,
    );
    apply(
        &desk,
        "apply",
        &receipt_id,
        &[allocation(&procedure_id, TWO_THOUSAND)],
    )
    .unwrap();
    let lines = apply_entry_lines(&desk);
    let receivable = lines
        .iter()
        .find(|line| line.role == "accounts_receivable")
        .unwrap();
    assert_eq!(receivable.credit_cents, TWO_THOUSAND);
    assert_eq!(receivable.office_id, PRAKARI_OFFICE);
    let patient_credit = lines
        .iter()
        .find(|line| line.role == "patient_credit")
        .unwrap();
    assert_eq!(patient_credit.debit_cents, TWO_THOUSAND);
    assert_eq!(patient_credit.office_id, PRAKARI_CHICAGO_OFFICE);
    assert_eq!(unbalanced_entries(&desk.books.db), 0);
}

#[test]
fn applying_credit_adds_an_allocation_row_that_shares_the_command_with_the_entry() {
    let desk = desk();
    let (receipt_id, procedure_id) = receipt_with_credit_remainder(&desk);
    apply(
        &desk,
        "apply",
        &receipt_id,
        &[allocation(&procedure_id, TWO_THOUSAND)],
    )
    .unwrap();
    assert_eq!(
        count(
            &desk.books.db,
            "SELECT COUNT(*) FROM allocation allocation \
             JOIN journal_entry entry ON entry.command_id = allocation.command_id \
             WHERE allocation.amount_cents = 2000"
        ),
        1
    );
    assert_eq!(
        count(
            &desk.books.db,
            "SELECT COUNT(*) FROM allocation WHERE receipt_id IS NOT NULL"
        ),
        2
    );
}

#[test]
fn allocating_more_than_the_remainder_is_refused_and_leaves_the_row_unchanged() {
    let desk = desk();
    let (receipt_id, procedure_id) = receipt_with_credit_remainder(&desk);
    let entries_before = count(&desk.books.db, "SELECT COUNT(*) FROM journal_entry");
    let refusal = apply(
        &desk,
        "apply",
        &receipt_id,
        &[allocation(&procedure_id, TWO_THOUSAND + 1)],
    );
    assert!(matches!(
        refusal,
        Err(CommandError::Receipt(
            ReceiptError::AllocationExceedsAvailable {
                available_cents: TWO_THOUSAND,
                allocated_cents: 2_001,
            }
        ))
    ));
    assert_eq!(unallocated(&desk), [(receipt_id, TWO_THOUSAND)]);
    assert_eq!(
        count(&desk.books.db, "SELECT COUNT(*) FROM journal_entry"),
        entries_before
    );
}

#[test]
fn the_same_remainder_cannot_be_spent_twice() {
    let desk = desk();
    let (receipt_id, procedure_id) = receipt_with_credit_remainder(&desk);
    apply(
        &desk,
        "first",
        &receipt_id,
        &[allocation(&procedure_id, TWO_THOUSAND)],
    )
    .unwrap();
    let refusal = apply(
        &desk,
        "second",
        &receipt_id,
        &[allocation(&procedure_id, 1)],
    );
    assert!(matches!(
        refusal,
        Err(CommandError::Receipt(
            ReceiptError::AllocationExceedsAvailable {
                available_cents: 0,
                ..
            }
        ))
    ));
}

#[test]
fn allocating_more_than_the_charge_has_open_is_refused() {
    let desk = desk();
    let procedure_id = charged_procedure(&desk, "charge");
    let receipt_id = receive(
        &desk,
        "receipt",
        PRACTICE_FEE + TWO_THOUSAND,
        &[allocation(&procedure_id, PRACTICE_FEE - 500)],
    );
    let refusal = apply(
        &desk,
        "apply",
        &receipt_id,
        &[allocation(&procedure_id, 501)],
    );
    assert!(matches!(
        refusal,
        Err(CommandError::Receipt(
            ReceiptError::AllocationExceedsOpenBalance {
                open_cents: 500,
                ..
            }
        ))
    ));
    assert_eq!(unallocated(&desk), [(receipt_id, TWO_THOUSAND + 500)]);
}

#[test]
fn applying_credit_to_an_unknown_receipt_is_refused() {
    let desk = desk();
    let procedure_id = charged_procedure(&desk, "charge");
    let refusal = apply(
        &desk,
        "apply",
        MISSING_ID,
        &[allocation(&procedure_id, 100)],
    );
    assert!(matches!(
        refusal,
        Err(CommandError::Receipt(ReceiptError::UnknownReceipt))
    ));
}

#[test]
fn applying_credit_with_no_allocations_is_refused() {
    let desk = desk();
    let (receipt_id, _) = receipt_with_credit_remainder(&desk);
    let refusal = apply(&desk, "apply", &receipt_id, &[]);
    assert!(matches!(
        refusal,
        Err(CommandError::Receipt(ReceiptError::NoAllocations))
    ));
}

#[test]
fn repeating_an_application_with_the_same_key_posts_nothing_new() {
    let desk = desk();
    let (receipt_id, procedure_id) = receipt_with_credit_remainder(&desk);
    let allocations = [allocation(&procedure_id, 500)];
    apply(&desk, "apply", &receipt_id, &allocations).unwrap();
    apply(&desk, "apply", &receipt_id, &allocations).unwrap();
    assert_eq!(unallocated(&desk), [(receipt_id, 1_500)]);
}

#[test]
fn insurer_receipt_remainder_cannot_be_applied_as_patient_credit() {
    let desk = desk();
    let procedure_id = charged_procedure(&desk, "charge");
    execute(
        &desk.books.db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Delta')",
        [CARRIER, PRAKARI_PRACTICE],
    );
    execute(
        &desk.books.db,
        "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES ('01JA0000000000000000000700', ?1, 'seed', 'seed', 'seed', '', '2026-11-04 03:00:00')",
        [PRAKARI_ACTOR],
    );
    execute(
        &desk.books.db,
        "INSERT INTO receipt (id, office_id, payer_kind, payer_carrier_id, method, amount_cents, \
                              received_at, command_id) \
         VALUES ('01JA0000000000000000000701', ?1, 'carrier', ?2, 'check', 3000, \
                 '2026-11-04 03:00:00', '01JA0000000000000000000700')",
        [PRAKARI_OFFICE, CARRIER],
    );
    let refusal = apply(
        &desk,
        "apply",
        "01JA0000000000000000000701",
        &[allocation(&procedure_id, 100)],
    );
    assert!(matches!(
        refusal,
        Err(CommandError::Receipt(ReceiptError::NotAPatientReceipt))
    ));
}

#[test]
fn submitted_claim_with_no_closed_event_is_on_open_claims() {
    let desk = claim_desk();
    let claim_id = submitted_claim(&desk, "claim");
    assert_eq!(open_claim_ids(&desk), [claim_id]);
}

#[test]
fn open_claim_row_carries_chart_carrier_and_submission_time() {
    let desk = claim_desk();
    let claim_id = submitted_claim(&desk, "claim");
    let rows = lists::open_claims(&desk.books.db, &READER).unwrap();
    let stored = stored_claim(&desk.books.db, &READER, &claim_id)
        .unwrap()
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].chart_id, desk.books.chart_id);
    assert_eq!(rows[0].carrier_id, CARRIER);
    assert_eq!(Some(rows[0].submitted_at.clone()), stored.submitted_at);
}

#[test]
fn claim_that_was_created_but_not_submitted_is_not_open() {
    let desk = claim_desk();
    new_claim(&desk, "claim");
    assert!(open_claim_ids(&desk).is_empty());
}

#[test]
fn closing_a_claim_removes_it_from_open_claims() {
    let desk = claim_desk();
    let claim_id = submitted_claim(&desk, "claim");
    close(&desk, "close", &claim_id).unwrap();
    assert!(open_claim_ids(&desk).is_empty());
}

#[test]
fn closing_one_claim_leaves_the_other_open() {
    let desk = claim_desk();
    let first = submitted_claim(&desk, "first");
    let second = submitted_claim(&desk, "second");
    close(&desk, "close", &first).unwrap();
    assert_eq!(open_claim_ids(&desk), [second]);
}

#[test]
fn adjudicated_claim_stays_open_until_it_is_closed() {
    let desk = claim_desk();
    let claim_id = submitted_claim(&desk, "claim");
    let stored = stored_claim(&desk.books.db, &READER, &claim_id)
        .unwrap()
        .unwrap();
    let fee_cents = stored.lines[0].fee_cents;
    charges::post_charge(
        &desk.books.db,
        &request("charge", "hash"),
        &stored.lines[0].procedure_id,
    )
    .unwrap();
    adjudicate_claim(
        &desk.books.db,
        &request("adjudicate", "hash"),
        &claim_id,
        &[EobLine {
            procedure_id: &stored.lines[0].procedure_id,
            allowed_cents: fee_cents,
            write_off_cents: 0,
            insurer_cents: fee_cents,
            patient_cents: 0,
            open_cents: 0,
            reason_codes: &[],
        }],
    )
    .unwrap();
    assert_eq!(open_claim_ids(&desk), [claim_id]);
}

#[test]
fn closing_appends_a_closed_event_and_the_projection_matches_a_replay() {
    let desk = claim_desk();
    let claim_id = submitted_claim(&desk, "claim");
    let event_id = close(&desk, "close", &claim_id).unwrap();
    let events = chart_events::read_stream(&desk.books.db, StreamType::Claim, &claim_id).unwrap();
    let last = events.last().unwrap();
    assert_eq!(last.event_type, "closed");
    assert_eq!(last.id, event_id);
    let stored = stored_claim(&desk.books.db, &READER, &claim_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.status, "closed");
    assert_eq!(stored.last_event_id, event_id);
    assert_eq!(
        replay_claim(&desk.books.db, &READER, &claim_id).unwrap(),
        Some(stored)
    );
}

#[test]
fn closing_a_claim_posts_no_money() {
    let desk = claim_desk();
    let claim_id = submitted_claim(&desk, "claim");
    let entries = count(&desk.books.db, "SELECT COUNT(*) FROM journal_entry");
    close(&desk, "close", &claim_id).unwrap();
    assert_eq!(
        count(&desk.books.db, "SELECT COUNT(*) FROM journal_entry"),
        entries
    );
}

#[test]
fn claim_that_was_never_submitted_cannot_be_closed() {
    let desk = claim_desk();
    let claim_id = new_claim(&desk, "claim");
    assert!(matches!(
        close(&desk, "close", &claim_id),
        Err(CommandError::Claim(ClaimError::NotSubmitted))
    ));
}

#[test]
fn a_closed_claim_cannot_be_closed_again() {
    let desk = claim_desk();
    let claim_id = submitted_claim(&desk, "claim");
    close(&desk, "close", &claim_id).unwrap();
    assert!(matches!(
        close(&desk, "close-again", &claim_id),
        Err(CommandError::Claim(ClaimError::AlreadyClosed))
    ));
}

#[test]
fn closing_an_unknown_claim_is_refused() {
    let desk = claim_desk();
    assert!(matches!(
        close(&desk, "close", MISSING_ID),
        Err(CommandError::Claim(ClaimError::UnknownClaim))
    ));
}

#[test]
fn a_closed_claim_cannot_be_adjudicated() {
    let desk = claim_desk();
    let claim_id = submitted_claim(&desk, "claim");
    close(&desk, "close", &claim_id).unwrap();
    let stored = stored_claim(&desk.books.db, &READER, &claim_id)
        .unwrap()
        .unwrap();
    let fee_cents = stored.lines[0].fee_cents;
    let refusal = adjudicate_claim(
        &desk.books.db,
        &request("adjudicate", "hash"),
        &claim_id,
        &[EobLine {
            procedure_id: &stored.lines[0].procedure_id,
            allowed_cents: fee_cents,
            write_off_cents: 0,
            insurer_cents: fee_cents,
            patient_cents: 0,
            open_cents: 0,
            reason_codes: &[],
        }],
    );
    assert!(matches!(
        refusal,
        Err(CommandError::Claim(ClaimError::AlreadyClosed))
    ));
    assert!(open_claim_ids(&desk).is_empty());
}

#[test]
fn repeating_a_close_with_the_same_key_returns_the_stored_result() {
    let desk = claim_desk();
    let claim_id = submitted_claim(&desk, "claim");
    let first = close(&desk, "close", &claim_id).unwrap();
    let second = close(&desk, "close", &claim_id).unwrap();
    assert_eq!(first, second);
    let events = chart_events::read_stream(&desk.books.db, StreamType::Claim, &claim_id).unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|event| event.event_type == "closed")
            .count(),
        1
    );
}

const LAB_CASE: &str = "01JA0000000000000000000901";
const SECOND_LAB_CASE: &str = "01JA0000000000000000000902";

const LAB_DUE_ON: &str = "2026-11-20";

fn planned_item_on(desk: &Desk, key: &str, chart_id: &str) -> (String, String) {
    let version_id = plans::save_plan_version(
        &desk.books.db,
        &request(key, key),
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
    .unwrap()
    .version_id;
    desk.books
        .db
        .conn()
        .query_row(
            "SELECT id, last_event_id FROM treatment_plan_item WHERE version_id = ?1",
            [version_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
}

fn insert_lab_case(
    desk: &Desk,
    id: &str,
    chart_id: &str,
    appointment_id: &str,
) -> rusqlite::Result<usize> {
    let (_, event) = planned_item_on(desk, &format!("plan-{id}"), chart_id);
    let lab_id = lab_named(&desk.books.db, "Dental Arts");
    desk.books.db.conn().execute(
        "INSERT INTO lab_case (id, chart_id, lab_id, provider_id, appointment_id, material, \
                               impression_on, impression_method, due_on, stage, sent_on, \
                               last_event_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, 'Zirconia', '2026-11-01', 'impression', ?6, 'sent', \
                 '2026-11-03', ?7)",
        [
            id,
            chart_id,
            &lab_id,
            PRAKARI_PROVIDER,
            appointment_id,
            LAB_DUE_ON,
            &event,
        ],
    )
}

fn lab_case_link(desk: &Desk, id: &str) -> (String, String) {
    desk.books
        .db
        .conn()
        .query_row(
            "SELECT chart_id, appointment_id FROM lab_case WHERE id = ?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
}

fn second_patient_chart(desk: &Desk) -> String {
    let (patient_id, _) = new_patient(&desk.books.db, "grace", "Grace", "Hopper");
    office_chart(&desk.books.db, &patient_id)
}

fn lab_case_ids(desk: &Desk) -> Vec<String> {
    lists::lab_cases_by_delivery_date(&desk.books.db, &READER)
        .unwrap()
        .into_iter()
        .map(|row| row.lab_case_id)
        .collect()
}

#[test]
fn lab_case_names_the_chart_and_the_delivery_appointment() {
    let desk = desk();
    let appointment_id = visit_on_november_tenth(&desk, "visit", &desk.books.chart_id);
    insert_lab_case(&desk, LAB_CASE, &desk.books.chart_id, &appointment_id).unwrap();
    assert_eq!(
        lab_case_link(&desk, LAB_CASE),
        (desk.books.chart_id.clone(), appointment_id.clone())
    );
    let rows = lists::lab_cases_by_delivery_date(&desk.books.db, &READER).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].lab_case_id, LAB_CASE);
    assert_eq!(rows[0].chart_id, desk.books.chart_id);
    assert_eq!(rows[0].appointment_id, Some(appointment_id));
    assert_eq!(
        rows[0].delivery_starts_local.as_deref(),
        Some("2026-11-10T09:00:00")
    );
    assert_eq!(rows[0].appointment_status.as_deref(), Some("scheduled"));
    assert_eq!(rows[0].due_on, date(LAB_DUE_ON));
    assert_eq!(rows[0].stage, "sent");
}

#[test]
fn rescheduling_the_delivery_appointment_keeps_the_lab_case_link_and_moves_its_listed_time() {
    let desk = desk();
    let appointment_id = visit_on_november_tenth(&desk, "visit", &desk.books.chart_id);
    insert_lab_case(&desk, LAB_CASE, &desk.books.chart_id, &appointment_id).unwrap();
    schedule::reschedule_appointment(
        &desk.books.db,
        &request("move", "move"),
        &appointment_id,
        &placement(("2026-11-12T13:00:00", "2026-11-12T14:00:00")),
    )
    .unwrap();
    assert_eq!(
        lab_case_link(&desk, LAB_CASE),
        (desk.books.chart_id.clone(), appointment_id.clone())
    );
    let rows = lists::lab_cases_by_delivery_date(&desk.books.db, &READER).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].appointment_id, Some(appointment_id));
    assert_eq!(
        rows[0].delivery_starts_local.as_deref(),
        Some("2026-11-12T13:00:00")
    );
}

#[test]
fn lab_case_whose_chart_differs_from_the_appointments_chart_is_refused() {
    let desk = desk();
    let appointment_id = visit_on_november_tenth(&desk, "visit", &desk.books.chart_id);
    let other_chart = second_patient_chart(&desk);
    let refusal = insert_lab_case(&desk, LAB_CASE, &other_chart, &appointment_id).unwrap_err();
    assert!(refusal.to_string().contains("lab case chart"));
    assert!(lab_case_ids(&desk).is_empty());
}

#[test]
fn lab_case_cannot_be_repointed_to_an_appointment_on_another_chart() {
    let desk = desk();
    let appointment_id = visit_on_november_tenth(&desk, "visit", &desk.books.chart_id);
    let other_chart = second_patient_chart(&desk);
    let other_appointment = book(
        &desk,
        "other-visit",
        &other_chart,
        "2026-11-11T09:00:00",
        "2026-11-11T10:00:00",
    );
    insert_lab_case(&desk, LAB_CASE, &desk.books.chart_id, &appointment_id).unwrap();
    let refusal = desk
        .books
        .db
        .conn()
        .execute(
            "UPDATE lab_case SET appointment_id = ?1 WHERE id = ?2",
            [&other_appointment, LAB_CASE],
        )
        .unwrap_err();
    assert!(refusal.to_string().contains("lab case chart"));
    assert_eq!(
        lab_case_link(&desk, LAB_CASE),
        (desk.books.chart_id.clone(), appointment_id)
    );
}

#[test]
fn lab_case_may_drop_its_delivery_appointment_and_stay_on_its_chart() {
    let desk = desk();
    let appointment_id = visit_on_november_tenth(&desk, "visit", &desk.books.chart_id);
    insert_lab_case(&desk, LAB_CASE, &desk.books.chart_id, &appointment_id).unwrap();
    execute(
        &desk.books.db,
        "UPDATE lab_case SET appointment_id = NULL WHERE id = ?1",
        [LAB_CASE],
    );
    let rows = lists::lab_cases_by_delivery_date(&desk.books.db, &READER).unwrap();
    assert_eq!(rows[0].appointment_id, None);
}

#[test]
fn lab_case_cannot_be_moved_to_another_chart_while_its_appointment_stays() {
    let desk = desk();
    let appointment_id = visit_on_november_tenth(&desk, "visit", &desk.books.chart_id);
    let other_chart = second_patient_chart(&desk);
    insert_lab_case(&desk, LAB_CASE, &desk.books.chart_id, &appointment_id).unwrap();
    let refusal = desk
        .books
        .db
        .conn()
        .execute(
            "UPDATE lab_case SET chart_id = ?1 WHERE id = ?2",
            [&other_chart, LAB_CASE],
        )
        .unwrap_err();
    assert!(refusal.to_string().contains("lab case chart"));
}

#[test]
fn appointment_cannot_move_to_another_chart_while_a_lab_case_is_delivered_at_it() {
    let desk = desk();
    let appointment_id = visit_on_november_tenth(&desk, "visit", &desk.books.chart_id);
    let other_chart = second_patient_chart(&desk);
    insert_lab_case(&desk, LAB_CASE, &desk.books.chart_id, &appointment_id).unwrap();
    let refusal = desk
        .books
        .db
        .conn()
        .execute(
            "UPDATE appointment SET chart_id = ?1 WHERE id = ?2",
            [&other_chart, &appointment_id],
        )
        .unwrap_err();
    assert!(refusal.to_string().contains("lab case chart"));
}

#[test]
fn lab_case_for_an_unknown_appointment_is_refused() {
    let desk = desk();
    assert!(
        insert_lab_case(
            &desk,
            LAB_CASE,
            &desk.books.chart_id,
            "01JA0000000000000000000999"
        )
        .is_err()
    );
}

#[test]
fn lab_cases_are_ordered_by_delivery_start_then_id() {
    let desk = desk();
    let later = book(
        &desk,
        "later",
        &desk.books.chart_id,
        "2026-11-12T09:00:00",
        "2026-11-12T10:00:00",
    );
    let earlier = visit_on_november_tenth(&desk, "earlier", &desk.books.chart_id);
    insert_lab_case(&desk, LAB_CASE, &desk.books.chart_id, &later).unwrap();
    insert_lab_case(&desk, SECOND_LAB_CASE, &desk.books.chart_id, &earlier).unwrap();
    assert_eq!(lab_case_ids(&desk), [SECOND_LAB_CASE, LAB_CASE]);
}

#[test]
fn several_lab_cases_may_share_one_delivery_appointment() {
    let desk = desk();
    let appointment_id = visit_on_november_tenth(&desk, "visit", &desk.books.chart_id);
    insert_lab_case(&desk, LAB_CASE, &desk.books.chart_id, &appointment_id).unwrap();
    insert_lab_case(
        &desk,
        SECOND_LAB_CASE,
        &desk.books.chart_id,
        &appointment_id,
    )
    .unwrap();
    assert_eq!(lab_case_ids(&desk), [LAB_CASE, SECOND_LAB_CASE]);
}

#[test]
fn rebooking_leaves_the_lab_case_on_the_cancelled_appointment_and_lists_it_as_cancelled() {
    let desk = desk();
    let old_id = visit_on_november_tenth(&desk, "visit", &desk.books.chart_id);
    insert_lab_case(&desk, LAB_CASE, &desk.books.chart_id, &old_id).unwrap();
    let new_id = schedule::rebook_appointment(
        &desk.books.db,
        &request("rebook", "rebook"),
        &old_id,
        &placement(("2026-11-12T13:00:00", "2026-11-12T14:00:00")),
    )
    .unwrap()
    .appointment_id;
    assert_ne!(new_id, old_id);
    let rows = lists::lab_cases_by_delivery_date(&desk.books.db, &READER).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].appointment_id, Some(old_id));
    assert_eq!(rows[0].appointment_status.as_deref(), Some("cancelled"));
}

const NORTH_DESK: &str = "01JA0000000000000000000390";
const NORTH_ONLY: Reader = Reader {
    user_id: NORTH_DESK,
};
const SOUTH_LAB_CASE: &str = "01JA0000000000000000000902";

struct TwoOffices {
    desk: Desk,
    south_chart_id: String,
}

fn two_offices() -> TwoOffices {
    let desk = desk();
    let db = &desk.books.db;
    insert_prakari_chicago_office(db);
    insert_user(db, NORTH_DESK, "North Front Desk");
    assign_template(db, NORTH_DESK, "fd", Some(PRAKARI_OFFICE));
    let (south_patient_id, _) = new_patient(db, "grace", "Grace", "Hopper");
    execute(
        db,
        "UPDATE patient SET home_office_id = ?1 WHERE id = ?2",
        [PRAKARI_CHICAGO_OFFICE, &south_patient_id],
    );
    let south_chart_id = office_chart(db, &south_patient_id);
    TwoOffices {
        desk,
        south_chart_id,
    }
}

fn visits_at_each_office(offices: &TwoOffices) -> (String, String) {
    let desk = &offices.desk;
    let north = visit_on_november_tenth(desk, "north", &desk.books.chart_id);
    let south = book(
        desk,
        "south",
        &offices.south_chart_id,
        "2026-11-10T11:00:00",
        "2026-11-10T12:00:00",
    );
    execute(
        &desk.books.db,
        "UPDATE appointment SET office_id = ?1 WHERE id = ?2",
        [PRAKARI_CHICAGO_OFFICE, &south],
    );
    (north, south)
}

fn appointment_ids_on_short_notice(desk: &Desk, reader: &Reader) -> Vec<String> {
    lists::short_notice(&desk.books.db, reader)
        .unwrap()
        .into_iter()
        .map(|row| row.appointment_id)
        .collect()
}

#[test]
fn due_recall_drops_patients_whose_home_office_the_user_lacks() {
    let offices = two_offices();
    let desk = &offices.desk;
    cleaning_on(desk, "north", &desk.books.chart_id, "2026-04-01");
    cleaning_on(desk, "south", &offices.south_chart_id, "2026-04-01");
    assert_eq!(due(desk).len(), 2);
    assert_eq!(due_unbooked(desk).len(), 2);
    let north_only = vec![desk.books.chart_id.clone()];
    assert_eq!(
        chart_ids(lists::due_recall(&desk.books.db, &NORTH_ONLY).unwrap()),
        north_only
    );
    assert_eq!(
        chart_ids(lists::due_recall_unbooked(&desk.books.db, &NORTH_ONLY).unwrap()),
        north_only
    );
}

#[test]
fn a_due_row_booked_at_an_office_the_reader_lacks_is_unbookable_with_its_visit_withheld() {
    let offices = two_offices();
    let desk = &offices.desk;
    cleaning_on(desk, "north", &desk.books.chart_id, "2026-04-01");
    let south_visit = visit_on_november_tenth(desk, "south-visit", &desk.books.chart_id);
    execute(
        &desk.books.db,
        "UPDATE appointment SET office_id = ?1 WHERE id = ?2",
        [PRAKARI_CHICAGO_OFFICE, &south_visit],
    );
    book(
        desk,
        "later-north",
        &desk.books.chart_id,
        "2026-11-15T14:00:00",
        "2026-11-15T15:00:00",
    );
    let rows = lists::due_recall(&desk.books.db, &NORTH_ONLY).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].chart_id, desk.books.chart_id);
    assert!(!rows[0].bookable);
    assert_eq!(rows[0].next_visit, None);
    assert!(rows[0].next_visit_withheld);
    assert!(
        lists::due_recall_unbooked(&desk.books.db, &NORTH_ONLY)
            .unwrap()
            .is_empty()
    );
    assign_template(
        &desk.books.db,
        NORTH_DESK,
        "fd",
        Some(PRAKARI_CHICAGO_OFFICE),
    );
    let rows = lists::due_recall(&desk.books.db, &NORTH_ONLY).unwrap();
    assert_eq!(rows.len(), 1);
    assert!(!rows[0].bookable);
    assert!(!rows[0].next_visit_withheld);
    assert_eq!(
        rows[0].next_visit,
        Some(NextVisit {
            appointment_id: south_visit,
            office_id: PRAKARI_CHICAGO_OFFICE.to_string(),
            date: date("2026-11-10"),
            starts_local: parse_local_datetime("2026-11-10T09:00:00").unwrap(),
        })
    );
}

#[test]
fn a_due_row_with_no_visit_is_not_withheld() {
    let offices = two_offices();
    let desk = &offices.desk;
    cleaning_on(desk, "north", &desk.books.chart_id, "2026-04-01");
    let rows = lists::due_recall(&desk.books.db, &NORTH_ONLY).unwrap();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].bookable);
    assert_eq!(rows[0].next_visit, None);
    assert!(!rows[0].next_visit_withheld);
    let unbooked = lists::due_recall_unbooked(&desk.books.db, &NORTH_ONLY).unwrap();
    assert_eq!(unbooked.len(), 1);
    assert!(unbooked[0].bookable);
    assert_eq!(unbooked[0].next_visit, None);
    assert!(!unbooked[0].next_visit_withheld);
}

#[test]
fn short_notice_drops_appointments_at_offices_the_user_lacks() {
    let offices = two_offices();
    let desk = &offices.desk;
    let (north, south) = visits_at_each_office(&offices);
    make_asap(desk, &north);
    make_asap(desk, &south);
    assert_eq!(short_notice_ids(desk), vec![north.clone(), south]);
    assert_eq!(
        appointment_ids_on_short_notice(desk, &NORTH_ONLY),
        vec![north]
    );
}

fn send_without_a_visit(desk: &Desk, key: &str, due_on: &str) -> String {
    let (item, _) = planned_item_on(desk, key, &desk.books.chart_id);
    send_lab_case_to(
        &desk.books.db,
        &request(key, key),
        &desk.books.chart_id,
        &item,
        None,
        "Dental Arts",
        date(due_on),
    )
    .unwrap()
}

#[test]
fn a_lab_case_with_no_delivery_visit_is_listed_with_its_due_date_and_stage_and_no_visit_columns() {
    let desk = desk();
    let id = send_without_a_visit(&desk, "unscheduled", "2026-11-18");
    lab_cases::receive_lab_case(
        &desk.books.db,
        &request("receive", "receive"),
        &desk.books.chart_id,
        &id,
    )
    .unwrap();
    let rows = lists::lab_cases_by_delivery_date(&desk.books.db, &READER).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].lab_case_id, id);
    assert_eq!(rows[0].appointment_id, None);
    assert_eq!(rows[0].delivery_starts_local, None);
    assert_eq!(rows[0].appointment_status, None);
    assert_eq!(rows[0].due_on, date("2026-11-18"));
    assert_eq!(rows[0].stage, "received");
}

#[test]
fn lab_cases_with_no_visit_are_ordered_by_due_date_among_the_scheduled_ones() {
    let desk = desk();
    let visit = visit_on_november_tenth(&desk, "visit", &desk.books.chart_id);
    insert_lab_case(&desk, LAB_CASE, &desk.books.chart_id, &visit).unwrap();
    let later = send_without_a_visit(&desk, "later", "2026-11-25");
    let earlier = send_without_a_visit(&desk, "earlier", "2026-11-05");
    assert_eq!(lab_case_ids(&desk), [earlier, LAB_CASE.to_string(), later]);
}

#[test]
fn lab_cases_with_no_visit_drop_when_the_users_lacks_the_patients_home_office() {
    let offices = two_offices();
    let desk = &offices.desk;
    let (item, _) = planned_item_on(desk, "south", &offices.south_chart_id);
    send_lab_case_to(
        &desk.books.db,
        &request("south", "south"),
        &offices.south_chart_id,
        &item,
        None,
        "Dental Arts",
        date("2026-11-18"),
    )
    .unwrap();
    let north = send_without_a_visit(desk, "north", "2026-11-18");
    assert_eq!(lab_case_ids(desk).len(), 2);
    let north_only: Vec<String> = lists::lab_cases_by_delivery_date(&desk.books.db, &NORTH_ONLY)
        .unwrap()
        .into_iter()
        .map(|row| row.lab_case_id)
        .collect();
    assert_eq!(north_only, vec![north]);
}

#[test]
fn lab_cases_drop_deliveries_at_offices_the_user_lacks() {
    let offices = two_offices();
    let desk = &offices.desk;
    let (north, south) = visits_at_each_office(&offices);
    insert_lab_case(desk, LAB_CASE, &desk.books.chart_id, &north).unwrap();
    insert_lab_case(desk, SOUTH_LAB_CASE, &offices.south_chart_id, &south).unwrap();
    assert_eq!(lab_case_ids(desk).len(), 2);
    let north_only: Vec<String> = lists::lab_cases_by_delivery_date(&desk.books.db, &NORTH_ONLY)
        .unwrap()
        .into_iter()
        .map(|row| row.lab_case_id)
        .collect();
    assert_eq!(north_only, vec![LAB_CASE.to_string()]);
}

#[test]
fn the_cancelled_list_drops_appointments_at_offices_the_user_lacks() {
    let offices = two_offices();
    let desk = &offices.desk;
    let (north, south) = visits_at_each_office(&offices);
    mark_cancelled(desk, &north);
    mark_cancelled(desk, &south);
    assert_eq!(
        schedule::cancelled_list(&desk.books.db, &READER).unwrap(),
        vec![north.clone(), south]
    );
    assert_eq!(
        schedule::cancelled_list(&desk.books.db, &NORTH_ONLY).unwrap(),
        vec![north]
    );
}

#[test]
fn unallocated_payments_drop_receipts_at_offices_the_user_lacks() {
    let offices = two_offices();
    let desk = &offices.desk;
    let north = receive_at(desk, "north", PRAKARI_OFFICE, &desk.books.person_id, 1_000);
    receive_at(
        desk,
        "south",
        PRAKARI_CHICAGO_OFFICE,
        &desk.books.person_id,
        2_000,
    );
    assert_eq!(unallocated(desk).len(), 2);
    let north_only: Vec<String> = lists::unallocated_payments(&desk.books.db, &NORTH_ONLY)
        .unwrap()
        .into_iter()
        .map(|row| row.receipt_id)
        .collect();
    assert_eq!(north_only, vec![north]);
}

#[test]
fn opening_a_list_writes_one_read_audit_however_many_rows_it_shows() {
    let desk = desk();
    receive_at(&desk, "first", PRAKARI_OFFICE, &desk.books.person_id, 1_000);
    receive_at(
        &desk,
        "second",
        PRAKARI_OFFICE,
        &desk.books.person_id,
        2_000,
    );
    assert_eq!(unallocated(&desk).len(), 2);
    let audits: Vec<(String, String, String, Option<String>, String)> = desk
        .books
        .db
        .conn()
        .prepare(
            "SELECT action, target_table, target_id, patient_id, outcome FROM audit_event \
             WHERE command_id IS NULL ORDER BY position",
        )
        .unwrap()
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        audits,
        vec![(
            "unallocated_payments".to_string(),
            "query".to_string(),
            "unallocated_payments".to_string(),
            None,
            "success".to_string(),
        )]
    );
}
