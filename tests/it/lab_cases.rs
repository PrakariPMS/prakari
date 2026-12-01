use crate::common::*;
use chrono::{FixedOffset, TimeZone};
use prakari::chart_events::{self, StreamType};
use prakari::chart_summary::{self, SummaryLabCaseItem};
use prakari::clinical::{self, AnatomicalTargetInput, ClinicalError, CompletedProcedure};
use prakari::clinical_corrections::{self, ClinicalStream};
use prakari::commands::{CommandError, Reader};
use prakari::db::Clock;
use prakari::lab_cases::{
    self, ImpressionMethod, LabCaseAction, LabCaseAdvance, LabCaseEvent, LabCaseProjection,
    LabCaseRefusal, LabCaseState, NewLabCase, transition,
};
use prakari::local_time::LocalRange;
use prakari::permissions::Permission;
use prakari::plans::{
    self, ExpectedFigures, PlanTarget, PlanVersion, PlannedItem, save_plan_version,
};
use prakari::schedule::{self, NewAppointment};

const LAB: &str = "Dental Arts";
const SECOND_LAB: &str = "Precision Ceramics";
const OFFICE_TODAY: &str = "2026-11-03";
const UTC_TODAY: &str = "2026-11-04";
const CHART_ONLY_USER: &str = "01JA0000000000000000000078";

fn plan_item_on(books: &Books, key: &str, chart_id: &str) -> String {
    save_plan_version(
        &books.db,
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
    .unwrap();
    books
        .db
        .conn()
        .query_row(
            "SELECT item.id FROM treatment_plan_item item \
             JOIN treatment_plan_version version ON version.id = item.version_id \
             JOIN treatment_plan plan ON plan.id = version.plan_id \
             WHERE plan.chart_id = ?1",
            [chart_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn planned_item(books: &Books) -> String {
    plan_item_on(books, "plan", &books.chart_id)
}

fn send_with(
    books: &Books,
    key: &str,
    item: &str,
    appointment_id: Option<&str>,
    lab_name: &str,
    due: &str,
) -> Result<String, CommandError> {
    send_lab_case_to(
        &books.db,
        &request(key, key),
        &books.chart_id,
        item,
        appointment_id,
        lab_name,
        date(due),
    )
}

fn send(books: &Books, key: &str, item: &str, due: &str) -> Result<String, CommandError> {
    send_with(books, key, item, None, LAB, due)
}

fn send_earlier(books: &Books, key: &str, item: &str, due: &str) -> Result<String, CommandError> {
    books
        .db
        .at_instant(an_office_day_before_the_fixture_day(), |_| {
            send(books, key, item, due)
        })
}

fn receive(books: &Books, key: &str, lab_case_id: &str) -> Result<String, CommandError> {
    lab_cases::receive_lab_case(&books.db, &request(key, key), &books.chart_id, lab_case_id)
}

fn advance(
    books: &Books,
    key: &str,
    lab_case_id: &str,
    stage: LabCaseAdvance,
) -> Result<String, CommandError> {
    lab_cases::advance_lab_case(
        &books.db,
        &request(key, key),
        &books.chart_id,
        lab_case_id,
        stage,
    )
}

fn refusal(outcome: Result<String, CommandError>) -> ClinicalError {
    match outcome {
        Err(CommandError::Clinical(refusal)) => refusal,
        other => panic!("expected a clinical refusal, got {other:?}"),
    }
}

fn stored(books: &Books, lab_case_id: &str) -> LabCaseProjection {
    lab_cases::stored_lab_case(&books.db, &READER, lab_case_id)
        .unwrap()
        .unwrap()
}

fn replayed(books: &Books, lab_case_id: &str) -> LabCaseProjection {
    lab_cases::replay_lab_case(&books.db, &READER, lab_case_id)
        .unwrap()
        .unwrap()
}

fn event_types(books: &Books, lab_case_id: &str) -> Vec<String> {
    chart_events::read_stream(&books.db, StreamType::LabCase, lab_case_id)
        .unwrap()
        .into_iter()
        .map(|event| event.event_type)
        .collect()
}

fn set_day(books: &mut Books, day: u32) {
    let instant = FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(2026, 11, day, 12, 0, 0)
        .unwrap();
    books.db.set_clock(Clock::Fixed(instant));
}

fn summary_cases(books: &Books) -> Vec<chart_summary::SummaryLabCase> {
    chart_summary::chart_summary(&books.db, &READER, &books.chart_id)
        .unwrap()
        .lab_cases
}

fn book_visit(books: &Books, key: &str, patient_id: &str, day: &str) -> String {
    let starts = format!("{day}T09:00:00");
    let ends = format!("{day}T10:00:00");
    schedule::book_appointment(
        &books.db,
        &request(key, key),
        &NewAppointment {
            patient_id,
            office_id: PRAKARI_OFFICE,
            visit: LocalRange {
                starts_local: Some(&starts),
                ends_local: Some(&ends),
                start_utc_offset: None,
                end_utc_offset: None,
            },
            operatory: None,
            dentist: None,
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap()
    .appointment_id
}

fn complete_item(books: &Books, key: &str, item: &str) -> String {
    clinical::complete_procedure(
        &books.db,
        &request(key, key),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: CODE,
            service_date: service_date(),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: whole_mouth(),
            plan_item_id: Some(item),
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id
}

fn lab_case_rows(books: &Books) -> i64 {
    count(&books.db, "SELECT COUNT(*) FROM lab_case")
}

fn chart_event_rows(books: &Books) -> i64 {
    count(&books.db, "SELECT COUNT(*) FROM chart_event")
}

#[test]
fn every_state_and_event_pair_has_the_documented_outcome() {
    use LabCaseEvent::{Acknowledge, Receive, Send, Ship};
    use LabCaseRefusal::{LabCaseAlreadyBack, LabCaseAlreadyOut, LabCaseAlreadyReached, NoLabCase};
    use LabCaseState::{AtLab, Received, Sent, Shipped};
    let table = [
        (None, Send, Ok(Sent)),
        (None, Acknowledge, Err(NoLabCase)),
        (None, Ship, Err(NoLabCase)),
        (None, Receive, Err(NoLabCase)),
        (Some(Sent), Send, Err(LabCaseAlreadyOut)),
        (Some(Sent), Acknowledge, Ok(AtLab)),
        (Some(Sent), Ship, Ok(Shipped)),
        (Some(Sent), Receive, Ok(Received)),
        (Some(AtLab), Send, Err(LabCaseAlreadyOut)),
        (Some(AtLab), Acknowledge, Err(LabCaseAlreadyReached)),
        (Some(AtLab), Ship, Ok(Shipped)),
        (Some(AtLab), Receive, Ok(Received)),
        (Some(Shipped), Send, Err(LabCaseAlreadyOut)),
        (Some(Shipped), Acknowledge, Err(LabCaseAlreadyReached)),
        (Some(Shipped), Ship, Err(LabCaseAlreadyReached)),
        (Some(Shipped), Receive, Ok(Received)),
        (Some(Received), Send, Ok(Sent)),
        (Some(Received), Acknowledge, Err(LabCaseAlreadyBack)),
        (Some(Received), Ship, Err(LabCaseAlreadyBack)),
        (Some(Received), Receive, Err(LabCaseAlreadyBack)),
    ];
    for (state, event, expected) in table {
        assert_eq!(transition(state, event), expected, "{state:?} {event:?}");
    }
    let states = [None, Some(Sent), Some(AtLab), Some(Shipped), Some(Received)];
    assert_eq!(table.len(), states.len() * LabCaseEvent::ALL.len());
}

#[test]
fn sending_a_lab_case_records_the_lab_the_due_date_and_the_office_day_it_went_out() {
    let books = books();
    let item = planned_item(&books);
    let id = send(&books, "send", &item, "2026-11-20").unwrap();
    let case = stored(&books, &id);
    assert_eq!(case.chart_id, books.chart_id);
    assert_eq!(case.plan_item_ids, [item]);
    assert_eq!(case.appointment_id, None);
    assert_eq!(case.lab_id, lab_named(&books.db, LAB));
    assert_eq!(case.provider_id, PRAKARI_PROVIDER);
    assert_eq!(case.material, LAB_MATERIAL);
    assert_eq!(case.shade, None);
    assert_eq!(case.impression_on, date("2020-01-01"));
    assert_eq!(case.impression_method, ImpressionMethod::Impression);
    assert_eq!(case.due_on, date("2026-11-20"));
    assert_eq!(case.stage, "sent");
    assert_eq!(case.sent_on, date(OFFICE_TODAY));
    assert_eq!(case.at_lab_on, None);
    assert_eq!(case.shipped_on, None);
    assert_eq!(case.received_on, None);
    assert_eq!(event_types(&books, &id), ["sent"]);
}

#[test]
fn sending_names_the_delivery_visit_when_one_is_given() {
    let books = books();
    let item = planned_item(&books);
    let visit = book_visit(&books, "visit", &books.patient_id, "2026-11-20");
    let id = send_with(&books, "send", &item, Some(&visit), LAB, "2026-11-18").unwrap();
    assert_eq!(stored(&books, &id).appointment_id, Some(visit));
}

#[test]
fn receiving_a_lab_case_marks_it_received_on_the_office_day() {
    let mut books = books();
    let item = planned_item(&books);
    let id = send(&books, "send", &item, "2026-11-20").unwrap();
    set_day(&mut books, 9);
    receive(&books, "receive", &id).unwrap();
    let case = stored(&books, &id);
    assert_eq!(case.stage, "received");
    assert_eq!(case.received_on, Some(date("2026-11-09")));
    assert_eq!(case.sent_on, date(OFFICE_TODAY));
    assert_eq!(event_types(&books, &id), ["sent", "received"]);
}

#[test]
fn a_late_evening_send_is_dated_the_office_day_not_the_utc_day() {
    let books = books();
    let item = planned_item(&books);
    let id = send(&books, "send", &item, "2026-11-20").unwrap();
    let utc_day: String = books
        .db
        .conn()
        .query_row(
            "SELECT substr(recorded_at, 1, 10) FROM chart_event WHERE stream_id = ?1",
            [&id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(utc_day, UTC_TODAY);
    assert_eq!(stored(&books, &id).sent_on, date(OFFICE_TODAY));
}

#[test]
fn sending_again_after_receipt_is_a_remake_on_the_same_case() {
    let mut books = books();
    let item = planned_item(&books);
    let id = send(&books, "send", &item, "2026-11-10").unwrap();
    set_day(&mut books, 9);
    receive(&books, "receive", &id).unwrap();
    set_day(&mut books, 12);
    let remade = send_with(&books, "remake", &item, None, SECOND_LAB, "2026-11-19").unwrap();
    assert_eq!(remade, id);
    let case = stored(&books, &id);
    assert_eq!(case.stage, "sent");
    assert_eq!(case.lab_id, lab_named(&books.db, SECOND_LAB));
    assert_eq!(case.due_on, date("2026-11-19"));
    assert_eq!(case.sent_on, date("2026-11-12"));
    assert_eq!(case.received_on, None);
    assert_eq!(lab_case_rows(&books), 1);
    assert_eq!(event_types(&books, &id), ["sent", "received", "sent"]);
}

#[test]
fn replaying_the_stream_gives_the_stored_row_after_every_step() {
    let mut books = books();
    let item = planned_item(&books);
    let id = send(&books, "send", &item, "2026-11-10").unwrap();
    assert_eq!(replayed(&books, &id), stored(&books, &id));
    set_day(&mut books, 6);
    lab_cases::record_lab_invoice(
        &books.db,
        &request("invoice", "invoice"),
        &books.chart_id,
        &id,
        78_000,
        Some("DA-5531"),
    )
    .unwrap();
    let invoiced = stored(&books, &id);
    assert_eq!(invoiced.invoice_cents, Some(78_000));
    assert_eq!(invoiced.invoice_number.as_deref(), Some("DA-5531"));
    assert_eq!(invoiced.invoiced_on, Some(date("2026-11-06")));
    assert_eq!(replayed(&books, &id), invoiced);
    set_day(&mut books, 9);
    receive(&books, "receive", &id).unwrap();
    assert_eq!(replayed(&books, &id), stored(&books, &id));
    set_day(&mut books, 12);
    send_with(&books, "remake", &item, None, SECOND_LAB, "2026-11-19").unwrap();
    let remade = stored(&books, &id);
    assert_eq!(remade.invoice_cents, Some(78_000));
    assert_eq!(remade.invoice_number.as_deref(), Some("DA-5531"));
    assert_eq!(remade.invoiced_on, Some(date("2026-11-06")));
    assert_eq!(replayed(&books, &id), remade);
    set_day(&mut books, 15);
    lab_cases::record_lab_invoice(
        &books.db,
        &request("invoice-revised", "invoice-revised"),
        &books.chart_id,
        &id,
        82_500,
        None,
    )
    .unwrap();
    let revised = stored(&books, &id);
    assert_eq!(revised.invoice_cents, Some(82_500));
    assert_eq!(revised.invoice_number, None);
    assert_eq!(revised.invoiced_on, Some(date("2026-11-15")));
    assert_eq!(
        event_types(&books, &id),
        [
            "sent",
            "lab_case_invoiced",
            "received",
            "sent",
            "lab_case_invoiced"
        ]
    );
    assert_eq!(replayed(&books, &id), revised);
}

#[test]
fn receiving_with_no_lab_case_is_refused_and_writes_nothing() {
    let books = books();
    let events = chart_event_rows(&books);
    let outcome = receive(&books, "receive", "01JA0000000000000000000999");
    assert!(matches!(refusal(outcome), ClinicalError::NoLabCase));
    assert_eq!(chart_event_rows(&books), events);
}

#[test]
fn sending_a_case_that_is_already_out_is_refused_and_writes_nothing() {
    let books = books();
    let item = planned_item(&books);
    let id = send(&books, "send", &item, "2026-11-20").unwrap();
    let events = chart_event_rows(&books);
    let outcome = send_with(&books, "again", &item, None, SECOND_LAB, "2026-11-25");
    assert!(matches!(refusal(outcome), ClinicalError::LabCaseAlreadyOut));
    assert_eq!(chart_event_rows(&books), events);
    assert_eq!(stored(&books, &id).lab_id, lab_named(&books.db, LAB));
}

#[test]
fn receiving_a_case_that_is_already_back_is_refused_and_writes_nothing() {
    let books = books();
    let item = planned_item(&books);
    let id = send(&books, "send", &item, "2026-11-20").unwrap();
    receive(&books, "receive", &id).unwrap();
    let events = chart_event_rows(&books);
    let outcome = receive(&books, "again", &id);
    assert!(matches!(
        refusal(outcome),
        ClinicalError::LabCaseAlreadyBack
    ));
    assert_eq!(chart_event_rows(&books), events);
}

#[test]
fn a_refused_lifecycle_step_leaves_a_failed_audit_row() {
    let books = books();
    let outcome = receive(&books, "receive", "01JA0000000000000000000999");
    assert!(outcome.is_err());
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM audit_event \
             WHERE action = 'receive_lab_case' AND outcome = 'failed'"
        ),
        1
    );
}

#[test]
fn a_plan_item_with_a_live_procedure_cannot_be_sent() {
    let books = books();
    let item = planned_item(&books);
    complete_item(&books, "complete", &item);
    let outcome = send(&books, "send", &item, "2026-11-20");
    assert!(matches!(
        refusal(outcome),
        ClinicalError::PlanItemAlreadyCompleted
    ));
    assert_eq!(lab_case_rows(&books), 0);
}

#[test]
fn a_case_already_out_can_still_be_received_after_its_item_is_completed() {
    let books = books();
    let item = planned_item(&books);
    let id = send(&books, "send", &item, "2026-11-20").unwrap();
    complete_item(&books, "complete", &item);
    receive(&books, "receive", &id).unwrap();
    assert_eq!(stored(&books, &id).stage, "received");
}

#[test]
fn a_plan_item_whose_procedure_was_entered_in_error_can_be_sent() {
    let books = books();
    let item = planned_item(&books);
    let procedure = complete_item(&books, "complete", &item);
    clinical_corrections::enter_in_error(
        &books.db,
        &request("error", "error"),
        ClinicalStream::Procedure(&procedure),
        "wrong tooth",
    )
    .unwrap();
    assert!(send(&books, "send", &item, "2026-11-20").is_ok());
}

#[test]
fn a_plan_item_on_another_chart_cannot_be_sent_from_this_chart() {
    let books = books();
    let (other_patient, _) = new_patient(&books.db, "grace", "Grace", "Hopper");
    let other_chart = office_chart(&books.db, &other_patient);
    let elsewhere = plan_item_on(&books, "other-plan", &other_chart);
    let outcome = send(&books, "send", &elsewhere, "2026-11-20");
    assert!(matches!(
        refusal(outcome),
        ClinicalError::PlanItemNotOnChart
    ));
    assert_eq!(lab_case_rows(&books), 0);
}

#[test]
fn an_unknown_plan_item_cannot_be_sent() {
    let books = books();
    let outcome = send(&books, "send", "01JA0000000000000000000999", "2026-11-20");
    assert!(matches!(refusal(outcome), ClinicalError::UnknownPlanItem));
}

#[test]
fn a_delivery_visit_on_another_chart_is_refused() {
    let books = books();
    let item = planned_item(&books);
    let (other_patient, _) = new_patient(&books.db, "grace", "Grace", "Hopper");
    let elsewhere = book_visit(&books, "visit", &other_patient, "2026-11-20");
    let outcome = send_with(&books, "send", &item, Some(&elsewhere), LAB, "2026-11-18");
    assert!(matches!(
        refusal(outcome),
        ClinicalError::UnknownAppointment
    ));
    assert_eq!(lab_case_rows(&books), 0);
}

#[test]
fn a_case_on_another_chart_cannot_be_received_from_this_chart() {
    let books = books();
    let (other_patient, _) = new_patient(&books.db, "grace", "Grace", "Hopper");
    let other_chart = office_chart(&books.db, &other_patient);
    let elsewhere = plan_item_on(&books, "other-plan", &other_chart);
    let other_case = send_lab_case_to(
        &books.db,
        &request("other-send", "other-send"),
        &other_chart,
        &elsewhere,
        None,
        LAB,
        date("2026-11-20"),
    )
    .unwrap();
    let outcome = receive(&books, "receive", &other_case);
    assert!(matches!(refusal(outcome), ClinicalError::NoLabCase));
    assert_eq!(stored(&books, &other_case).stage, "sent");
}

#[test]
fn a_reader_without_chart_record_cannot_send_or_receive() {
    let books = books();
    let item = planned_item(&books);
    let id = send(&books, "send", &item, "2026-11-20").unwrap();
    insert_user_with_template(&books.db, CHART_ONLY_USER, "Front Desk", "fd");
    let desk = |key| prakari::commands::CommandRequest {
        user_id: CHART_ONLY_USER,
        idempotency_key: key,
        request_hash: key,
    };
    let events = chart_event_rows(&books);
    let received = lab_cases::receive_lab_case(&books.db, &desk("r"), &books.chart_id, &id);
    assert!(matches!(
        received,
        Err(CommandError::Forbidden {
            permission: Permission::ChartRecord
        })
    ));
    let advanced = lab_cases::advance_lab_case(
        &books.db,
        &desk("a"),
        &books.chart_id,
        &id,
        LabCaseAdvance::AtLab,
    );
    assert!(matches!(
        advanced,
        Err(CommandError::Forbidden {
            permission: Permission::ChartRecord
        })
    ));
    let sent = send_lab_case_to(
        &books.db,
        &desk("s"),
        &books.chart_id,
        &item,
        None,
        LAB,
        date("2026-11-20"),
    );
    assert!(matches!(
        sent,
        Err(CommandError::Forbidden {
            permission: Permission::ChartRecord
        })
    ));
    assert_eq!(chart_event_rows(&books), events);
}

#[test]
fn the_summary_lists_a_case_with_its_item_lab_dates_and_delivery_visit() {
    let mut books = books();
    let item = planned_item(&books);
    let visit = book_visit(&books, "visit", &books.patient_id, "2026-11-20");
    let id = send_with(&books, "send", &item, Some(&visit), LAB, "2026-11-18").unwrap();
    set_day(&mut books, 9);
    receive(&books, "receive", &id).unwrap();
    let cases = summary_cases(&books);
    assert_eq!(cases.len(), 1);
    assert_eq!(cases[0].id, id);
    assert_eq!(
        cases[0].items,
        [SummaryLabCaseItem {
            plan_item_id: item,
            item_text: "T0002 T0002".to_string()
        }]
    );
    assert_eq!(cases[0].lab_name, LAB);
    assert_eq!(cases[0].stage, "received");
    assert_eq!(cases[0].due_on, date("2026-11-18"));
    assert_eq!(cases[0].sent_on, date(OFFICE_TODAY));
    assert_eq!(cases[0].received_on, Some(date("2026-11-09")));
    assert_eq!(cases[0].visit_date, Some(date("2026-11-20")));
    assert!(!cases[0].overdue);
}

#[test]
fn a_case_without_a_delivery_visit_has_no_visit_date() {
    let books = books();
    let item = planned_item(&books);
    send(&books, "send", &item, "2026-11-20").unwrap();
    assert_eq!(summary_cases(&books)[0].visit_date, None);
}

#[test]
fn a_cancelled_delivery_visit_leaves_the_case_listed_with_no_visit_date() {
    let books = books();
    let item = planned_item(&books);
    let visit = book_visit(&books, "visit", &books.patient_id, "2026-11-20");
    send_with(&books, "send", &item, Some(&visit), LAB, "2026-11-18").unwrap();
    schedule::cancel_appointment(&books.db, &request("cancel", "cancel"), &visit).unwrap();
    let cases = summary_cases(&books);
    assert_eq!(cases.len(), 1);
    assert_eq!(cases[0].visit_date, None);
}

#[test]
fn another_charts_case_is_not_in_this_charts_summary() {
    let books = books();
    let (other_patient, _) = new_patient(&books.db, "grace", "Grace", "Hopper");
    let other_chart = office_chart(&books.db, &other_patient);
    let elsewhere = plan_item_on(&books, "other-plan", &other_chart);
    send_lab_case_to(
        &books.db,
        &request("other-send", "other-send"),
        &other_chart,
        &elsewhere,
        None,
        LAB,
        date("2026-11-20"),
    )
    .unwrap();
    assert!(summary_cases(&books).is_empty());
}

#[test]
fn the_summary_orders_cases_by_due_date() {
    let books = books();
    let first = planned_item(&books);
    let first_id = send(&books, "send-first", &first, "2026-11-25").unwrap();
    let version = save_plan_version(
        &books.db,
        &request("more", "more"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &books.chart_id,
            },
            label: "more",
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
    let second: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM treatment_plan_item WHERE version_id = ?1",
            [version],
            |row| row.get(0),
        )
        .unwrap();
    let second_id = send(&books, "send-second", &second, "2026-11-12").unwrap();
    let ids: Vec<String> = summary_cases(&books)
        .into_iter()
        .map(|case| case.id)
        .collect();
    assert_eq!(ids, [second_id, first_id]);
}

#[test]
fn a_sent_case_due_today_by_the_office_calendar_is_overdue_though_the_utc_date_is_later() {
    let books = books();
    let item = planned_item(&books);
    send(&books, "send", &item, OFFICE_TODAY).unwrap();
    assert!(summary_cases(&books)[0].overdue);
}

#[test]
fn a_sent_case_due_on_the_utc_date_but_after_the_office_day_is_not_overdue() {
    let books = books();
    let item = planned_item(&books);
    send(&books, "send", &item, UTC_TODAY).unwrap();
    assert!(!summary_cases(&books)[0].overdue);
}

#[test]
fn a_sent_case_due_before_today_is_overdue() {
    let books = books();
    let item = planned_item(&books);
    send_earlier(&books, "send", &item, "2026-11-02").unwrap();
    assert!(summary_cases(&books)[0].overdue);
}

#[test]
fn a_received_case_is_never_overdue() {
    let books = books();
    let item = planned_item(&books);
    let id = send_earlier(&books, "send", &item, "2026-11-02").unwrap();
    receive(&books, "receive", &id).unwrap();
    assert!(!summary_cases(&books)[0].overdue);
}

#[test]
fn a_remade_case_is_overdue_again_when_its_new_due_date_is_today() {
    let books = books();
    let item = planned_item(&books);
    let id = send(&books, "send", &item, "2026-11-20").unwrap();
    receive(&books, "receive", &id).unwrap();
    send(&books, "remake", &item, OFFICE_TODAY).unwrap();
    assert!(summary_cases(&books)[0].overdue);
}

#[test]
fn a_reader_with_only_chart_view_sees_the_charts_lab_cases() {
    let books = books();
    let item = planned_item(&books);
    send(&books, "send", &item, "2026-11-20").unwrap();
    insert_user(&books.db, CHART_ONLY_USER, "Chart Only");
    create_role(
        &books.db,
        "chart-only",
        "Chart only",
        &[Permission::ChartView],
    );
    assign_role(&books.db, CHART_ONLY_USER, "chart-only", None);
    let reader = Reader {
        user_id: CHART_ONLY_USER,
    };
    let seen = chart_summary::chart_summary(&books.db, &reader, &books.chart_id).unwrap();
    assert_eq!(seen.lab_cases.len(), 1);
}

#[test]
fn a_completed_item_whose_case_is_still_out_is_refused_as_completed_not_as_already_out() {
    let books = books();
    let item = planned_item(&books);
    send(&books, "send", &item, "2026-11-20").unwrap();
    complete_item(&books, "complete", &item);
    let outcome = send(&books, "again", &item, "2026-11-25");
    assert!(matches!(
        refusal(outcome),
        ClinicalError::PlanItemAlreadyCompleted
    ));
}

#[test]
fn a_plan_entry_whose_item_has_a_lab_case_is_not_undoable_and_undo_is_refused_writing_nothing() {
    let books = books();
    let item = planned_item(&books);
    send(&books, "send", &item, "2026-11-20").unwrap();
    let command: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM command WHERE idempotency_key = 'plan' AND operation = 'save_plan_version'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(!plans::reader_can_undo_plan_entry(&books.db, PRAKARI_ACTOR, &command).unwrap());
    let events = chart_event_rows(&books);
    let outcome = plans::undo_plan_entry(&books.db, &request("undo", "undo"), &command, "mistake");
    assert!(matches!(
        refusal(outcome),
        ClinicalError::PlanItemHasLabCase
    ));
    assert_eq!(chart_event_rows(&books), events);
    assert_eq!(lab_case_rows(&books), 1);
}

#[test]
fn a_later_plan_entry_that_only_carries_the_item_over_can_still_be_undone() {
    let books = books();
    let item = planned_item(&books);
    send(&books, "send", &item, "2026-11-20").unwrap();
    plans::add_chart_plan_items(
        &books.db,
        &request("more", "more"),
        &books.chart_id,
        "more",
        &[PlannedItem {
            procedure_code_id: CODE,
            phase: 1,
            target: None,
            material: None,
            alloy: None,
        }],
    )
    .unwrap();
    let command: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM command WHERE idempotency_key = 'more'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(plans::reader_can_undo_plan_entry(&books.db, PRAKARI_ACTOR, &command).unwrap());
    plans::undo_plan_entry(&books.db, &request("undo", "undo"), &command, "mistake").unwrap();
    assert_eq!(lab_case_rows(&books), 1);
}

#[test]
fn a_declined_item_refuses_lab_work_and_only_writes_a_failed_audit() {
    let books = books();
    let item = planned_item(&books);
    plans::decline_plan_item(
        &books.db,
        &request("decline", "decline"),
        &item,
        None,
        None,
        &ExpectedFigures::default(),
    )
    .unwrap();
    let commands = count(&books.db, "SELECT COUNT(*) FROM command");
    let events = chart_event_rows(&books);
    let outcome = send(&books, "send", &item, "2026-11-20");
    assert!(matches!(refusal(outcome), ClinicalError::PlanItemDeclined));
    assert_eq!(lab_case_rows(&books), 0);
    assert_eq!(chart_event_rows(&books), events);
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM audit_event WHERE action = 'send_lab_case' AND outcome = 'failed'"
        ),
        1
    );
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM command"), commands);
}

#[test]
fn proposed_and_accepted_items_remain_sendable_to_the_lab() {
    for accepted in [false, true] {
        let books = books();
        let item = planned_item(&books);
        if accepted {
            plans::accept_plan_item(
                &books.db,
                &request("accept", "accept"),
                &item,
                &ExpectedFigures::default(),
            )
            .unwrap();
        }
        let id = send(&books, "send", &item, "2026-11-20").unwrap();
        assert_eq!(stored(&books, &id).stage, "sent");
        assert_eq!(stored(&books, &id).plan_item_ids, [item]);
    }
}

#[test]
fn completed_refusal_wins_over_declined_when_sending_lab_work() {
    let books = books();
    let item = planned_item(&books);
    plans::decline_plan_item(
        &books.db,
        &request("decline", "decline"),
        &item,
        None,
        None,
        &ExpectedFigures::default(),
    )
    .unwrap();
    complete_item(&books, "complete", &item);
    assert!(matches!(
        refusal(send(&books, "send", &item, "2026-11-20")),
        ClinicalError::PlanItemAlreadyCompleted
    ));
    assert_eq!(lab_case_rows(&books), 0);
}

const RETAINER_CODE: &str = "01JA0000000000000000000601";
const PONTIC_CODE: &str = "01JA0000000000000000000602";
const ABERNATHY: &str = "01JA0000000000000000000610";
const RAW_CASE: &str = "01JA0000000000000000000900";
const CHECK_FAILURE: &str = "CHECK constraint failed";
const CHART_TRIGGER_FAILURE: &str = "lab case chart must be the appointment chart";

fn bridge_items(books: &Books) -> Vec<String> {
    for (id, code, text) in [
        (RETAINER_CODE, "D6750", "Crown retainer"),
        (PONTIC_CODE, "D6240", "Pontic"),
    ] {
        execute(
            &books.db,
            "INSERT INTO procedurecode (id, practice_id, code) VALUES (?1, ?2, ?3)",
            [id, PRAKARI_PRACTICE, code],
        );
        insert_code_editions(&books.db, id, text);
    }
    let units = [
        ("12", RETAINER_CODE),
        ("13", PONTIC_CODE),
        ("14", RETAINER_CODE),
    ];
    let items: Vec<PlannedItem> = units
        .iter()
        .map(|(tooth, code)| PlannedItem {
            procedure_code_id: code,
            phase: 1,
            target: Some(AnatomicalTargetInput {
                numbering_system: Some("universal"),
                tooth: Some(tooth),
                surfaces: None,
                region_kind: None,
                region: None,
            }),
            material: None,
            alloy: None,
        })
        .collect();
    save_plan_version(
        &books.db,
        &request("bridge-plan", "bridge-plan"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &books.chart_id,
            },
            label: "bridge",
            items: &items,
        },
    )
    .unwrap();
    books
        .db
        .conn()
        .prepare(
            "SELECT item.id FROM treatment_plan_item item \
             JOIN anatomical_target target ON target.plan_item_id = item.id \
             ORDER BY CAST(target.tooth AS INTEGER)",
        )
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn add_dentist(books: &Books, id: &str, name: &str, terminated_on: Option<&str>) {
    execute(
        &books.db,
        "INSERT INTO provider (id, practice_id, name, provider_role, terminated_on) \
         VALUES (?1, ?2, ?3, 'dentist', ?4)",
        rusqlite::params![id, PRAKARI_PRACTICE, name, terminated_on],
    );
}

fn bridge_case<'a>(items: &'a [String], lab_id: &'a str, provider_id: &'a str) -> NewLabCase<'a> {
    NewLabCase {
        plan_item_ids: items,
        lab_id,
        provider_id,
        material: LAB_MATERIAL,
        shade: Some("A2"),
        impression_on: date("2026-11-03"),
        impression_method: ImpressionMethod::Scan,
        due_on: date("2026-12-07"),
        appointment_id: None,
    }
}

fn send_case(books: &Books, key: &str, case: &NewLabCase) -> Result<String, CommandError> {
    lab_cases::send_lab_case(&books.db, &request(key, key), &books.chart_id, case)
}

fn item_rows(books: &Books, lab_case_id: &str) -> Vec<(String, i64)> {
    books
        .db
        .conn()
        .prepare(
            "SELECT plan_item_id, position FROM lab_case_item WHERE lab_case_id = ?1 \
             ORDER BY position",
        )
        .unwrap()
        .query_map([lab_case_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn sending_a_three_unit_bridge_records_one_case_with_three_items_zirconia_a2_dr_abernathy_and_a_scan()
 {
    let mut books = books();
    let items = bridge_items(&books);
    add_dentist(&books, ABERNATHY, "Dr. Naomi Abernathy", None);
    let lab = lab_named(&books.db, LAB);
    set_day(&mut books, 20);
    let id = send_case(
        &books,
        "bridge",
        &NewLabCase {
            impression_on: date("2026-11-20"),
            ..bridge_case(&items, &lab, ABERNATHY)
        },
    )
    .unwrap();
    let case = stored(&books, &id);
    assert_eq!(case.chart_id, books.chart_id);
    assert_eq!(case.plan_item_ids, items);
    assert_eq!(case.lab_id, lab);
    assert_eq!(case.provider_id, ABERNATHY);
    assert_eq!(case.material, "Zirconia");
    assert_eq!(case.shade.as_deref(), Some("A2"));
    assert_eq!(case.impression_on, date("2026-11-20"));
    assert_eq!(case.impression_method, ImpressionMethod::Scan);
    assert_eq!(case.due_on, date("2026-12-07"));
    assert_eq!(case.stage, "sent");
    assert_eq!(case.sent_on, date("2026-11-20"));
    assert_eq!(lab_case_rows(&books), 1);
    assert_eq!(
        item_rows(&books, &id),
        [
            (items[0].clone(), 1),
            (items[1].clone(), 2),
            (items[2].clone(), 3)
        ]
    );
    assert_eq!(event_types(&books, &id), ["sent"]);
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM audit_event \
             WHERE action = 'send_lab_case' AND outcome = 'success'"
        ),
        1
    );
    assert_eq!(replayed(&books, &id), case);
}

#[test]
fn an_item_already_in_an_out_case_cannot_join_another() {
    let books = books();
    let items = bridge_items(&books);
    let lab = lab_named(&books.db, LAB);
    make_dentist(&books.db, PRAKARI_PROVIDER);
    let first = send_case(
        &books,
        "first",
        &bridge_case(&items[..2], &lab, PRAKARI_PROVIDER),
    )
    .unwrap();
    let events = chart_event_rows(&books);
    let outcome = send_case(
        &books,
        "second",
        &bridge_case(&items[1..], &lab, PRAKARI_PROVIDER),
    );
    assert!(matches!(refusal(outcome), ClinicalError::LabCaseAlreadyOut));
    assert_eq!(chart_event_rows(&books), events);
    assert_eq!(lab_case_rows(&books), 1);
    assert_eq!(item_rows(&books, &first).len(), 2);
    let third = send_case(
        &books,
        "third",
        &bridge_case(&items[2..], &lab, PRAKARI_PROVIDER),
    )
    .unwrap();
    assert_ne!(third, first);
    assert_eq!(item_rows(&books, &third), [(items[2].clone(), 1)]);
}

#[test]
fn an_option_of_a_group_goes_to_the_lab_only_once_it_is_the_accepted_one() {
    let books = books();
    let items = bridge_items(&books);
    let lab = lab_named(&books.db, LAB);
    make_dentist(&books.db, PRAKARI_PROVIDER);
    plans::link_plan_alternatives(
        &books.db,
        &request("link", "link"),
        &books.chart_id,
        (&[items[1].as_str(), items[2].as_str()], &[None, None]),
    )
    .unwrap();
    let options = bridge_case(&items[1..2], &lab, PRAKARI_PROVIDER);
    let events = chart_event_rows(&books);
    match refusal(send_case(&books, "proposed", &options)) {
        ClinicalError::LabCaseOptionNotChosen { item } => assert_eq!(item, "#13 D6240 Pontic"),
        other => panic!("expected the option refusal, got {other:?}"),
    }
    assert_eq!(chart_event_rows(&books), events);
    plans::accept_plan_item(
        &books.db,
        &request("accept", "accept"),
        &items[1],
        &ExpectedFigures::default(),
    )
    .unwrap();
    assert!(send_case(&books, "accepted", &options).is_ok());
    let declined = bridge_case(&items[2..], &lab, PRAKARI_PROVIDER);
    assert!(matches!(
        refusal(send_case(&books, "declined", &declined)),
        ClinicalError::PlanItemDeclined
    ));
}

#[test]
fn a_prescriber_must_be_a_dentist_who_has_not_left_the_office() {
    let cases = [
        (None, None, false),
        (Some("hygienist"), None, false),
        (Some("dentist"), Some("2026-11-02"), false),
        (Some("dentist"), Some(OFFICE_TODAY), true),
        (Some("dentist"), None, true),
    ];
    for (role, terminated_on, accepted) in cases {
        let books = books();
        let items = bridge_items(&books);
        let lab = lab_named(&books.db, LAB);
        execute(
            &books.db,
            "UPDATE provider SET provider_role = ?1, terminated_on = ?2 WHERE id = ?3",
            rusqlite::params![role, terminated_on, PRAKARI_PROVIDER],
        );
        let outcome = send_case(&books, "send", &bridge_case(&items, &lab, PRAKARI_PROVIDER));
        let context = format!("{role:?} {terminated_on:?}");
        if accepted {
            assert!(outcome.is_ok(), "{context}");
        } else {
            assert!(
                matches!(refusal(outcome), ClinicalError::LabCaseNeedsDentist),
                "{context}"
            );
            assert_eq!(lab_case_rows(&books), 0, "{context}");
        }
    }
}

#[test]
fn an_impression_taken_after_the_office_day_the_case_goes_out_is_refused() {
    let books = books();
    let items = bridge_items(&books);
    let lab = lab_named(&books.db, LAB);
    make_dentist(&books.db, PRAKARI_PROVIDER);
    for impression_on in [UTC_TODAY, "2026-11-20"] {
        let case = NewLabCase {
            impression_on: date(impression_on),
            ..bridge_case(&items, &lab, PRAKARI_PROVIDER)
        };
        let outcome = send_case(&books, "send", &case);
        assert!(
            matches!(refusal(outcome), ClinicalError::ImpressionAfterSend),
            "{impression_on}"
        );
    }
    assert_eq!(lab_case_rows(&books), 0);
    let on_the_day = NewLabCase {
        impression_on: date(OFFICE_TODAY),
        ..bridge_case(&items, &lab, PRAKARI_PROVIDER)
    };
    assert!(send_case(&books, "send-on-the-day", &on_the_day).is_ok());
}

#[test]
fn a_due_date_before_the_day_the_case_goes_out_is_refused_and_the_day_itself_is_not() {
    let books = books();
    let items = bridge_items(&books);
    let lab = lab_named(&books.db, LAB);
    make_dentist(&books.db, PRAKARI_PROVIDER);
    let early = NewLabCase {
        due_on: date("2026-11-02"),
        ..bridge_case(&items, &lab, PRAKARI_PROVIDER)
    };
    assert!(matches!(
        refusal(send_case(&books, "early", &early)),
        ClinicalError::LabCaseDueBeforeSend
    ));
    assert_eq!(lab_case_rows(&books), 0);
    let same_day = NewLabCase {
        due_on: date(OFFICE_TODAY),
        ..early
    };
    assert!(send_case(&books, "same-day", &same_day).is_ok());
}

#[test]
fn a_remake_sends_every_item_of_the_received_case_together_and_keeps_its_order() {
    let mut books = books();
    let items = bridge_items(&books);
    let lab = lab_named(&books.db, LAB);
    make_dentist(&books.db, PRAKARI_PROVIDER);
    let id = send_case(
        &books,
        "send",
        &bridge_case(&items[..2], &lab, PRAKARI_PROVIDER),
    )
    .unwrap();
    receive(&books, "receive", &id).unwrap();
    let events = chart_event_rows(&books);
    for (key, partial) in [("subset", &items[..1]), ("superset", &items[..])] {
        let outcome = send_case(&books, key, &bridge_case(partial, &lab, PRAKARI_PROVIDER));
        assert!(
            matches!(refusal(outcome), ClinicalError::LabCaseRemakeNeedsSameItems),
            "{key}"
        );
    }
    assert_eq!(chart_event_rows(&books), events);
    set_day(&mut books, 12);
    let reversed = [items[1].clone(), items[0].clone()];
    let remade = send_case(
        &books,
        "remake",
        &bridge_case(&reversed, &lab, PRAKARI_PROVIDER),
    )
    .unwrap();
    assert_eq!(remade, id);
    assert_eq!(stored(&books, &id).plan_item_ids, items[..2]);
    assert_eq!(
        item_rows(&books, &id),
        [(items[0].clone(), 1), (items[1].clone(), 2)]
    );
    assert_eq!(replayed(&books, &id), stored(&books, &id));
}

fn raw_case_columns(books: &Books, lab_id: &str, event_id: &str) -> Vec<(&'static str, String)> {
    vec![
        ("id", format!("'{RAW_CASE}'")),
        ("chart_id", format!("'{}'", books.chart_id)),
        ("lab_id", format!("'{lab_id}'")),
        ("provider_id", format!("'{PRAKARI_PROVIDER}'")),
        ("appointment_id", "NULL".to_string()),
        ("try_in_appointment_id", "NULL".to_string()),
        ("material", "'Zirconia'".to_string()),
        ("shade", "NULL".to_string()),
        ("impression_on", "'2026-11-01'".to_string()),
        ("impression_method", "'impression'".to_string()),
        ("due_on", "'2026-12-07'".to_string()),
        ("stage", "'sent'".to_string()),
        ("sent_on", "'2026-11-20'".to_string()),
        ("at_lab_on", "NULL".to_string()),
        ("shipped_on", "NULL".to_string()),
        ("received_on", "NULL".to_string()),
        ("invoice_cents", "NULL".to_string()),
        ("invoice_number", "NULL".to_string()),
        ("invoiced_on", "NULL".to_string()),
        ("last_event_id", format!("'{event_id}'")),
    ]
}

fn insert_raw_case(
    books: &Books,
    lab_id: &str,
    event_id: &str,
    overrides: &[(&str, &str)],
) -> rusqlite::Result<usize> {
    let columns = raw_case_columns(books, lab_id, event_id);
    let names: Vec<&str> = columns.iter().map(|(name, _)| *name).collect();
    let values: Vec<String> = columns
        .iter()
        .map(|(name, default)| {
            overrides
                .iter()
                .find(|(overridden, _)| overridden == name)
                .map_or(default.clone(), |(_, value)| (*value).to_string())
        })
        .collect();
    books.db.conn().execute(
        &format!(
            "INSERT INTO lab_case ({}) VALUES ({})",
            names.join(", "),
            values.join(", ")
        ),
        [],
    )
}

fn raw_case_world(books: &Books) -> (String, String) {
    let item = planned_item(books);
    send(books, "seed", &item, "2026-11-20").unwrap();
    let event_id: String = books
        .db
        .conn()
        .query_row("SELECT last_event_id FROM lab_case", [], |row| row.get(0))
        .unwrap();
    execute(&books.db, "DELETE FROM lab_case_item", []);
    execute(&books.db, "DELETE FROM lab_case", []);
    (lab_named(&books.db, LAB), event_id)
}

#[test]
fn the_schema_refuses_each_lab_case_row_that_breaks_a_check_and_stores_one_that_keeps_them() {
    let books = books();
    let (lab, event) = raw_case_world(&books);
    let refused: [(&str, &[(&str, &str)]); 23] = [
        ("blank material", &[("material", "'  '")]),
        ("untrimmed material", &[("material", "' Zirconia'")]),
        ("blank shade", &[("shade", "''")]),
        ("untrimmed shade", &[("shade", "' A2'")]),
        (
            "impression day not a date",
            &[("impression_on", "'2026-1-1'")],
        ),
        (
            "impression method photo",
            &[("impression_method", "'photo'")],
        ),
        ("stage seated", &[("stage", "'seated'")]),
        (
            "impression after sent",
            &[("impression_on", "'2026-11-21'")],
        ),
        ("due before sent", &[("due_on", "'2026-11-19'")]),
        ("received without a day", &[("stage", "'received'")]),
        (
            "sent with a received day",
            &[("received_on", "'2026-11-25'")],
        ),
        ("sent with an at lab day", &[("at_lab_on", "'2026-11-21'")]),
        ("sent with a shipped day", &[("shipped_on", "'2026-11-21'")]),
        (
            "at lab with a shipped day",
            &[
                ("stage", "'at_lab'"),
                ("at_lab_on", "'2026-11-21'"),
                ("shipped_on", "'2026-11-22'"),
            ],
        ),
        (
            "at lab before sent",
            &[("stage", "'at_lab'"), ("at_lab_on", "'2026-11-19'")],
        ),
        (
            "shipped before at lab",
            &[
                ("stage", "'shipped'"),
                ("at_lab_on", "'2026-11-22'"),
                ("shipped_on", "'2026-11-21'"),
            ],
        ),
        (
            "shipped before sent",
            &[("stage", "'shipped'"), ("shipped_on", "'2026-11-19'")],
        ),
        (
            "received before shipped",
            &[
                ("stage", "'received'"),
                ("shipped_on", "'2026-11-22'"),
                ("received_on", "'2026-11-21'"),
            ],
        ),
        (
            "negative invoice",
            &[("invoice_cents", "-1"), ("invoiced_on", "'2026-11-25'")],
        ),
        ("invoice without a day", &[("invoice_cents", "78000")]),
        (
            "invoice day without an amount",
            &[("invoiced_on", "'2026-11-25'")],
        ),
        (
            "blank invoice number",
            &[
                ("invoice_cents", "78000"),
                ("invoiced_on", "'2026-11-25'"),
                ("invoice_number", "''"),
            ],
        ),
        (
            "invoice number without an amount",
            &[("invoice_number", "'DA-5531'")],
        ),
    ];
    for (name, overrides) in refused {
        let outcome = insert_raw_case(&books, &lab, &event, overrides);
        let message = outcome.expect_err(name).to_string();
        assert!(message.contains(CHECK_FAILURE), "{name}: {message}");
    }
    let stored: [(&str, &[(&str, &str)]); 8] = [
        ("sent", &[]),
        (
            "at lab on the day it was sent",
            &[("stage", "'at_lab'"), ("at_lab_on", "'2026-11-20'")],
        ),
        (
            "at lab on a later day",
            &[("stage", "'at_lab'"), ("at_lab_on", "'2026-11-21'")],
        ),
        (
            "shipped without an at lab day",
            &[("stage", "'shipped'"), ("shipped_on", "'2026-11-22'")],
        ),
        (
            "received after at lab without shipping",
            &[
                ("stage", "'received'"),
                ("at_lab_on", "'2026-11-21'"),
                ("received_on", "'2026-11-23'"),
            ],
        ),
        (
            "received after every stage",
            &[
                ("stage", "'received'"),
                ("at_lab_on", "'2026-11-21'"),
                ("shipped_on", "'2026-11-22'"),
                ("received_on", "'2026-11-23'"),
            ],
        ),
        (
            "invoiced with a number",
            &[
                ("invoice_cents", "78000"),
                ("invoice_number", "'DA-5531'"),
                ("invoiced_on", "'2026-11-25'"),
            ],
        ),
        (
            "invoiced for nothing",
            &[("invoice_cents", "0"), ("invoiced_on", "'2026-11-25'")],
        ),
    ];
    for (name, overrides) in stored {
        insert_raw_case(&books, &lab, &event, overrides).expect(name);
        execute(&books.db, "DELETE FROM lab_case", []);
    }
}

#[test]
fn the_schema_keeps_a_plan_item_in_one_case_and_one_position_in_a_case() {
    let books = books();
    let items = bridge_items(&books);
    let lab = lab_named(&books.db, LAB);
    make_dentist(&books.db, PRAKARI_PROVIDER);
    let first = send_case(
        &books,
        "first",
        &bridge_case(&items[..2], &lab, PRAKARI_PROVIDER),
    )
    .unwrap();
    let second = send_case(
        &books,
        "second",
        &bridge_case(&items[2..], &lab, PRAKARI_PROVIDER),
    )
    .unwrap();
    let insert = |plan_item_id: &str, lab_case_id: &str, position: i64| {
        books.db.conn().execute(
            "INSERT INTO lab_case_item (plan_item_id, lab_case_id, position) VALUES (?1, ?2, ?3)",
            rusqlite::params![plan_item_id, lab_case_id, position],
        )
    };
    let in_two_cases = insert(&items[0], &second, 2).unwrap_err().to_string();
    assert!(
        in_two_cases.contains("UNIQUE constraint failed: lab_case_item.plan_item_id"),
        "{in_two_cases}"
    );
    let item_row = items[2].as_str();
    execute(
        &books.db,
        "DELETE FROM lab_case_item WHERE plan_item_id = ?1",
        [item_row],
    );
    let same_position = insert(item_row, &first, 2).unwrap_err().to_string();
    assert!(
        same_position.contains(
            "UNIQUE constraint failed: lab_case_item.lab_case_id, lab_case_item.position"
        ),
        "{same_position}"
    );
    let position_zero = insert(item_row, &first, 0).unwrap_err().to_string();
    assert!(position_zero.contains(CHECK_FAILURE), "{position_zero}");
    assert!(insert(item_row, &first, 3).is_ok());
}

#[test]
fn the_chart_triggers_keep_the_seat_visit_and_the_try_in_visit_on_the_cases_own_chart() {
    let books = books();
    let (lab, event) = raw_case_world(&books);
    let (other_patient, _) = new_patient(&books.db, "grace", "Grace", "Hopper");
    let elsewhere = book_visit(&books, "elsewhere", &other_patient, "2026-11-20");
    let own = book_visit(&books, "own", &books.patient_id, "2026-11-21");
    for column in ["appointment_id", "try_in_appointment_id"] {
        let refused = insert_raw_case(&books, &lab, &event, &[(column, &format!("'{elsewhere}'"))]);
        let message = refused.unwrap_err().to_string();
        assert!(
            message.contains(CHART_TRIGGER_FAILURE),
            "{column}: {message}"
        );
    }
    insert_raw_case(
        &books,
        &lab,
        &event,
        &[("try_in_appointment_id", &format!("'{own}'"))],
    )
    .unwrap();
    for column in ["appointment_id", "try_in_appointment_id"] {
        let refused = books
            .db
            .conn()
            .execute(&format!("UPDATE lab_case SET {column} = ?1"), [&elsewhere]);
        let message = refused.unwrap_err().to_string();
        assert!(
            message.contains(CHART_TRIGGER_FAILURE),
            "{column}: {message}"
        );
    }
    let moved = books.db.conn().execute(
        "UPDATE appointment SET chart_id = (SELECT id FROM chart WHERE patient_id = ?1) WHERE id = ?2",
        [&other_patient, &own],
    );
    assert!(
        moved
            .unwrap_err()
            .to_string()
            .contains(CHART_TRIGGER_FAILURE)
    );
    let same_visit = books.db.conn().execute(
        "UPDATE lab_case SET appointment_id = ?1, try_in_appointment_id = ?1",
        [&own],
    );
    assert!(same_visit.unwrap_err().to_string().contains(CHECK_FAILURE));
}

#[test]
fn the_new_lab_case_indexes_cover_their_columns() {
    let books = books();
    let columns = |index: &str| -> (Vec<String>, i64) {
        let names = books
            .db
            .conn()
            .prepare(&format!(
                "SELECT name FROM pragma_index_info('{index}') ORDER BY seqno"
            ))
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let partial = books
            .db
            .conn()
            .query_row(
                "SELECT partial FROM pragma_index_list('lab_case') WHERE name = ?1 \
                 UNION ALL SELECT partial FROM pragma_index_list('lab_case_item') WHERE name = ?1",
                [index],
                |row| row.get(0),
            )
            .unwrap();
        (names, partial)
    };
    assert_eq!(columns("lab_case_lab"), (vec!["lab_id".to_string()], 0));
    assert_eq!(
        columns("lab_case_provider"),
        (vec!["provider_id".to_string()], 0)
    );
    assert_eq!(
        columns("lab_case_try_in_appointment"),
        (vec!["try_in_appointment_id".to_string()], 1)
    );
    assert_eq!(
        columns("lab_case_item_case"),
        (vec!["lab_case_id".to_string()], 0)
    );
}

#[test]
fn a_case_shipped_after_acknowledgement_keeps_both_days_when_received() {
    let mut books = books();
    let item = planned_item(&books);
    let id = send(&books, "send", &item, "2026-11-20").unwrap();
    assert_eq!(
        summary_cases(&books)[0].allowed_actions,
        [
            LabCaseAction::Acknowledge,
            LabCaseAction::Ship,
            LabCaseAction::Receive,
            LabCaseAction::Invoice,
            LabCaseAction::LinkVisit,
        ]
    );
    let evening = FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(2026, 11, 5, 22, 0, 0)
        .unwrap();
    books.db.set_clock(Clock::Fixed(evening));
    advance(&books, "ack-evening", &id, LabCaseAdvance::AtLab).unwrap();
    let at_lab = stored(&books, &id);
    assert_eq!(at_lab.stage, "at_lab");
    assert_eq!(at_lab.sent_on, date(OFFICE_TODAY));
    assert_eq!(at_lab.at_lab_on, Some(date("2026-11-05")));
    assert_eq!(at_lab.shipped_on, None);
    assert_eq!(at_lab.received_on, None);
    assert_eq!(replayed(&books, &id), at_lab);
    let summary = &summary_cases(&books)[0];
    assert_eq!(summary.stage, "at_lab");
    assert_eq!(summary.at_lab_on, Some(date("2026-11-05")));
    assert_eq!(summary.shipped_on, None);
    assert_eq!(
        summary.allowed_actions,
        [
            LabCaseAction::Ship,
            LabCaseAction::Receive,
            LabCaseAction::Invoice,
            LabCaseAction::LinkVisit,
        ]
    );

    let events = chart_event_rows(&books);
    assert!(matches!(
        refusal(advance(&books, "ack-again", &id, LabCaseAdvance::AtLab)),
        ClinicalError::LabCaseAlreadyReached
    ));
    assert_eq!(chart_event_rows(&books), events);

    set_day(&mut books, 7);
    advance(&books, "ship", &id, LabCaseAdvance::Shipped).unwrap();
    let shipped = stored(&books, &id);
    assert_eq!(shipped.stage, "shipped");
    assert_eq!(shipped.sent_on, date(OFFICE_TODAY));
    assert_eq!(shipped.at_lab_on, Some(date("2026-11-05")));
    assert_eq!(shipped.shipped_on, Some(date("2026-11-07")));
    assert_eq!(shipped.received_on, None);
    assert_eq!(replayed(&books, &id), shipped);
    let summary = &summary_cases(&books)[0];
    assert_eq!(summary.stage, "shipped");
    assert_eq!(summary.at_lab_on, Some(date("2026-11-05")));
    assert_eq!(summary.shipped_on, Some(date("2026-11-07")));
    assert_eq!(
        summary.allowed_actions,
        [
            LabCaseAction::Receive,
            LabCaseAction::Invoice,
            LabCaseAction::LinkVisit,
        ]
    );

    let events = chart_event_rows(&books);
    for (key, stage) in [
        ("ack-after-ship", LabCaseAdvance::AtLab),
        ("ship-again", LabCaseAdvance::Shipped),
    ] {
        assert!(matches!(
            refusal(advance(&books, key, &id, stage)),
            ClinicalError::LabCaseAlreadyReached
        ));
    }
    assert_eq!(chart_event_rows(&books), events);

    set_day(&mut books, 9);
    receive(&books, "receive", &id).unwrap();
    let received = stored(&books, &id);
    assert_eq!(received.stage, "received");
    assert_eq!(received.sent_on, date(OFFICE_TODAY));
    assert_eq!(received.at_lab_on, Some(date("2026-11-05")));
    assert_eq!(received.shipped_on, Some(date("2026-11-07")));
    assert_eq!(received.received_on, Some(date("2026-11-09")));
    assert_eq!(
        event_types(&books, &id),
        ["sent", "acknowledged", "shipped", "received"]
    );
    assert_eq!(replayed(&books, &id), received);
    let summary = &summary_cases(&books)[0];
    assert_eq!(summary.stage, "received");
    assert_eq!(summary.at_lab_on, Some(date("2026-11-05")));
    assert_eq!(summary.shipped_on, Some(date("2026-11-07")));
    assert_eq!(summary.received_on, Some(date("2026-11-09")));
    assert_eq!(
        summary.allowed_actions,
        [
            LabCaseAction::Send,
            LabCaseAction::Invoice,
            LabCaseAction::LinkVisit,
        ]
    );
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM audit_event \
             WHERE action = 'advance_lab_case' AND outcome = 'success'"
        ),
        2
    );

    let events = chart_event_rows(&books);
    for (key, stage) in [
        ("ack-back", LabCaseAdvance::AtLab),
        ("ship-back", LabCaseAdvance::Shipped),
    ] {
        assert!(matches!(
            refusal(advance(&books, key, &id, stage)),
            ClinicalError::LabCaseAlreadyBack
        ));
    }
    assert_eq!(chart_event_rows(&books), events);

    set_day(&mut books, 12);
    send_with(&books, "remake", &item, None, SECOND_LAB, "2026-11-25").unwrap();
    let remade = stored(&books, &id);
    assert_eq!(remade.stage, "sent");
    assert_eq!(remade.at_lab_on, None);
    assert_eq!(remade.shipped_on, None);
    assert_eq!(remade.received_on, None);
    assert_eq!(replayed(&books, &id), remade);

    set_day(&mut books, 14);
    advance(&books, "ship-direct", &id, LabCaseAdvance::Shipped).unwrap();
    let direct = stored(&books, &id);
    assert_eq!(direct.stage, "shipped");
    assert_eq!(direct.at_lab_on, None);
    assert_eq!(direct.shipped_on, Some(date("2026-11-14")));
    assert_eq!(replayed(&books, &id), direct);
}

#[test]
fn try_in_is_refused_for_a_received_case_and_for_a_visit_that_is_not_its_seat() {
    let books = books();
    let items = bridge_items(&books);
    let lab = lab_named(&books.db, LAB);
    make_dentist(&books.db, PRAKARI_PROVIDER);
    let seat = book_visit(&books, "seat-visit", &books.patient_id, "2026-11-12");
    let other_visit = book_visit(&books, "other-visit", &books.patient_id, "2026-11-19");
    let out_case = send_case(
        &books,
        "send-out",
        &NewLabCase {
            appointment_id: Some(&seat),
            ..bridge_case(&items[..2], &lab, PRAKARI_PROVIDER)
        },
    )
    .unwrap();
    let received_seat = book_visit(&books, "received-seat", &books.patient_id, "2026-11-26");
    let received_case = send_case(
        &books,
        "send-received",
        &NewLabCase {
            appointment_id: Some(&received_seat),
            ..bridge_case(&items[2..], &lab, PRAKARI_PROVIDER)
        },
    )
    .unwrap();
    receive(&books, "receive-it", &received_case).unwrap();

    let events_before = chart_event_rows(&books);
    let not_seat = refusal(lab_cases::convert_lab_case_to_try_in(
        &books.db,
        &request("try-in-wrong-visit", "try-in-wrong-visit"),
        &out_case,
        &other_visit,
    ));
    assert!(matches!(not_seat, ClinicalError::LabCaseVisitNotSeat));
    assert_eq!(chart_event_rows(&books), events_before);
    assert_eq!(
        stored(&books, &out_case).appointment_id.as_deref(),
        Some(seat.as_str())
    );
    assert_eq!(stored(&books, &out_case).try_in_appointment_id, None);

    let back = refusal(lab_cases::convert_lab_case_to_try_in(
        &books.db,
        &request("try-in-received", "try-in-received"),
        &received_case,
        &received_seat,
    ));
    assert!(matches!(back, ClinicalError::LabCaseAlreadyBack));
    assert_eq!(chart_event_rows(&books), events_before);
    assert_eq!(
        stored(&books, &received_case).appointment_id.as_deref(),
        Some(received_seat.as_str())
    );
    assert_eq!(stored(&books, &received_case).try_in_appointment_id, None);

    lab_cases::convert_lab_case_to_try_in(
        &books.db,
        &request("try-in-ok", "try-in-ok"),
        &out_case,
        &seat,
    )
    .unwrap();
    let after = stored(&books, &out_case);
    assert_eq!(after.appointment_id, None);
    assert_eq!(after.try_in_appointment_id.as_deref(), Some(seat.as_str()));
    assert_eq!(replayed(&books, &out_case), after);
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM audit_event \
             WHERE action = 'convert_lab_case_to_try_in' AND outcome = 'success'"
        ),
        1
    );

    let events_after = chart_event_rows(&books);
    let twice = refusal(lab_cases::convert_lab_case_to_try_in(
        &books.db,
        &request("try-in-twice", "try-in-twice"),
        &out_case,
        &seat,
    ));
    assert!(matches!(twice, ClinicalError::LabCaseVisitNotSeat));
    assert_eq!(chart_event_rows(&books), events_after);
}

#[test]
fn relinking_the_seat_visit_updates_appointment_id_keeps_try_in_refuses_try_in_visit_and_replays() {
    let books = books();
    let item = planned_item(&books);
    let try_in_visit = book_visit(&books, "try-in", &books.patient_id, "2026-11-12");
    let new_seat = book_visit(&books, "new-seat", &books.patient_id, "2026-11-19");
    let case_id = send_with(
        &books,
        "send-linked",
        &item,
        Some(&try_in_visit),
        LAB,
        "2026-11-20",
    )
    .unwrap();
    lab_cases::convert_lab_case_to_try_in(
        &books.db,
        &request("convert", "convert"),
        &case_id,
        &try_in_visit,
    )
    .unwrap();
    let refused_same = refusal(lab_cases::link_lab_case_visit(
        &books.db,
        &request("relink-try-in", "relink-try-in"),
        &books.chart_id,
        &case_id,
        Some(&try_in_visit),
    ));
    assert!(matches!(refused_same, ClinicalError::LabCaseVisitIsTryIn));
    let summary_before = &summary_cases(&books)[0];
    assert_eq!(summary_before.visit_date, None);
    assert_eq!(
        summary_before
            .seat_visits
            .iter()
            .map(|visit| visit.appointment_id.as_str())
            .collect::<Vec<_>>(),
        vec![new_seat.as_str()]
    );

    lab_cases::link_lab_case_visit(
        &books.db,
        &request("relink-seat", "relink-seat"),
        &books.chart_id,
        &case_id,
        Some(&new_seat),
    )
    .unwrap();
    let linked = stored(&books, &case_id);
    assert_eq!(linked.appointment_id.as_deref(), Some(new_seat.as_str()));
    assert_eq!(
        linked.try_in_appointment_id.as_deref(),
        Some(try_in_visit.as_str())
    );
    assert_eq!(replayed(&books, &case_id), linked);
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM audit_event \
             WHERE action = 'link_lab_case_visit' AND outcome = 'success'"
        ),
        1
    );
    assert_eq!(
        summary_cases(&books)[0].visit_date,
        Some(date("2026-11-19"))
    );
}

#[test]
fn recording_a_lab_case_patient_contact_requires_both_permissions_and_writes_contact_and_audit() {
    let books = books();
    let item = planned_item(&books);
    let seat = book_visit(&books, "contact-seat", &books.patient_id, "2026-11-12");
    let case_id = send_with(
        &books,
        "send-contact",
        &item,
        Some(&seat),
        LAB,
        "2026-11-20",
    )
    .unwrap();
    lab_cases::convert_lab_case_to_try_in(
        &books.db,
        &request("to-try-in", "to-try-in"),
        &case_id,
        &seat,
    )
    .unwrap();

    insert_user(&books.db, "01JB0000000000000000000051", "Edit only");
    create_role(
        &books.db,
        "01JB0000000000000000000061",
        "Edit only",
        &[Permission::PatientEdit],
    );
    assign_role(
        &books.db,
        "01JB0000000000000000000051",
        "01JB0000000000000000000061",
        None,
    );
    let edit_only_req = prakari::commands::CommandRequest {
        user_id: "01JB0000000000000000000051",
        idempotency_key: "edit-only",
        request_hash: "edit-only",
    };
    let denied = lab_cases::record_lab_case_patient_contact(
        &books.db,
        &edit_only_req,
        &case_id,
        &seat,
        lab_cases::LabCaseContactOutcome::Told,
    )
    .unwrap_err();
    assert!(matches!(
        denied,
        CommandError::Forbidden {
            permission: Permission::ScheduleView
        }
    ));

    insert_user(&books.db, "01JB0000000000000000000052", "Coordinator");
    create_role(
        &books.db,
        "01JB0000000000000000000062",
        "Coordinator",
        &[Permission::PatientEdit, Permission::ScheduleView],
    );
    assign_role(
        &books.db,
        "01JB0000000000000000000052",
        "01JB0000000000000000000062",
        None,
    );
    let tc_req = prakari::commands::CommandRequest {
        user_id: "01JB0000000000000000000052",
        idempotency_key: "tc-told",
        request_hash: "tc-told",
    };
    let contact_id = lab_cases::record_lab_case_patient_contact(
        &books.db,
        &tc_req,
        &case_id,
        &seat,
        lab_cases::LabCaseContactOutcome::Told,
    )
    .unwrap();
    let (stored_case, stored_visit, stored_outcome, stored_by): (String, String, String, String) =
        books
            .db
            .conn()
            .query_row(
                "SELECT lab_case_id, appointment_id, outcome, contacted_by \
                 FROM lab_case_contact WHERE id = ?1",
                [&contact_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
    assert_eq!(stored_case, case_id);
    assert_eq!(stored_visit, seat);
    assert_eq!(stored_outcome, "told");
    assert_eq!(stored_by, "01JB0000000000000000000052");
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM audit_event \
             WHERE action = 'record_lab_case_patient_contact' AND outcome = 'success'"
        ),
        1
    );
}

#[test]
fn lab_case_contact_schema_enforces_checks_immutability_and_fk_indexes() {
    let books = books();
    let item = planned_item(&books);
    let seat = book_visit(&books, "schema-seat", &books.patient_id, "2026-11-12");
    let case_id = send_with(&books, "schema-send", &item, Some(&seat), LAB, "2026-11-20").unwrap();
    let command_id: String = books
        .db
        .conn()
        .query_row("SELECT id FROM command LIMIT 1", [], |row| row.get(0))
        .unwrap();
    let insert = |id: &str, pos: i64, outcome: &str, on: &str| {
        books.db.conn().execute(
            "INSERT INTO lab_case_contact \
             (id, position, lab_case_id, appointment_id, outcome, contacted_on, contacted_at, \
              contacted_by, command_id) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, '2026-11-04T15:00:00Z', ?7, ?8)",
            rusqlite::params![
                id,
                pos,
                case_id,
                seat,
                outcome,
                on,
                PRAKARI_ACTOR,
                command_id
            ],
        )
    };
    assert!(
        insert("bad-outcome", 1, "emailed", "2026-11-04")
            .unwrap_err()
            .to_string()
            .contains(CHECK_FAILURE)
    );
    assert!(
        insert("bad-pos", 0, "told", "2026-11-04")
            .unwrap_err()
            .to_string()
            .contains(CHECK_FAILURE)
    );
    assert!(
        insert("bad-date", 1, "told", "11/04/2026")
            .unwrap_err()
            .to_string()
            .contains(CHECK_FAILURE)
    );
    insert("c1", 1, "told", "2026-11-04").unwrap();
    insert("c2", 2, "left_message", "2026-11-04").unwrap();
    insert("c3", 3, "no_answer", "2026-11-04").unwrap();
    assert!(
        insert("dup-pos", 1, "told", "2026-11-04")
            .unwrap_err()
            .to_string()
            .contains("UNIQUE constraint failed: lab_case_contact.position")
    );
    assert!(
        books
            .db
            .conn()
            .execute(
                "UPDATE lab_case_contact SET outcome = 'no_answer' WHERE id = 'c1'",
                []
            )
            .unwrap_err()
            .to_string()
            .contains("lab case contact is immutable")
    );
    assert!(
        books
            .db
            .conn()
            .execute("DELETE FROM lab_case_contact WHERE id = 'c1'", [])
            .unwrap_err()
            .to_string()
            .contains("lab case contact is immutable")
    );
    let columns = |index: &str| -> Vec<String> {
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
    };
    assert_eq!(columns("lab_case_contact_case"), vec!["lab_case_id"]);
    assert_eq!(
        columns("lab_case_contact_appointment"),
        vec!["appointment_id"]
    );
    assert_eq!(columns("lab_case_contact_user"), vec!["contacted_by"]);
    assert_eq!(columns("lab_case_contact_command"), vec!["command_id"]);
}
