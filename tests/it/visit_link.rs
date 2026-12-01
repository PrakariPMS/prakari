use crate::common::*;
use chrono::{Days, NaiveDate};
use prakari::access_review;
use prakari::availability;
use prakari::charges;
use prakari::clinical::{
    self, AnatomicalTargetInput, ClinicalError, CompletedProcedure, ProcedureCompletion,
    RecordedFinding,
};
use prakari::clinical_corrections::{self, ClinicalStream, RevisedProcedure};
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::day_book::{self, DayAppointment};
use prakari::db::Db;
use prakari::finding_types::MissingReason;
use prakari::journal;
use prakari::lists;
use prakari::permissions::Permission;
use prakari::plans::{self, AppointmentItem, Attachment, PlanTarget, PlanVersion, PlannedItem};
use prakari::schedule::{self, TypedBooking, TypedMove};
use std::collections::BTreeMap;

const EMERGENCY: &str = "01JA0000000000000000000B01";
const CHAIR: &str = PRAKARI_OPERATORY;
const MEMBER: &str = PRAKARI_PROVIDER;
const OTHER_CODE: &str = "01JA0000000000000000000B02";
const OTHER_CODE_TEXT: &str = "T0771";
const EXTRACTION_CODE: &str = "01JA0000000000000000000B03";
const EXTRACTION_CODE_TEXT: &str = "T0772";
const MORNING: &str = "10:00:00";
const AFTERNOON: &str = "15:00:00";
const LATE_EVENING: &str = "21:30:00";
const CLERK: &str = "01JA0000000000000000000B11";
const CLERK_ROLE: &str = "01JA0000000000000000000B12";
const CHARTER: &str = "01JA0000000000000000000B13";
const CHARTER_ROLE: &str = "01JA0000000000000000000B14";
const AUDITOR: &str = "01JA0000000000000000000B15";
const AUDITOR_ROLE: &str = "01JA0000000000000000000B16";
const BOTH: &str = "01JA0000000000000000000B17";
const BOTH_ROLE: &str = "01JA0000000000000000000B18";

type Snapshot = BTreeMap<String, Vec<Vec<(String, String)>>>;

fn clinic() -> Books {
    let books = books();
    insert_prakari_operatory(&books.db, CHAIR, PRAKARI_OFFICE);
    insert_prakari_provider_office(&books.db, MEMBER, PRAKARI_OFFICE, "2020-01-01", None);
    execute(
        &books.db,
        "INSERT INTO appointment_type (id, practice_id, name, color, is_emergency) \
         VALUES (?1, ?2, 'Emergency', '#336699', 1)",
        [EMERGENCY, PRAKARI_PRACTICE],
    );
    insert_code(&books.db, OTHER_CODE, OTHER_CODE_TEXT);
    insert_fee(&books.db, PRACTICE_SCHEDULE, OTHER_CODE, Some(4_500));
    execute(
        &books.db,
        "INSERT INTO procedurecode (id, practice_id, code, chart_effect) \
         VALUES (?1, ?2, ?3, 'extraction')",
        [EXTRACTION_CODE, PRAKARI_PRACTICE, EXTRACTION_CODE_TEXT],
    );
    insert_code_editions(&books.db, EXTRACTION_CODE, EXTRACTION_CODE_TEXT);
    books
}

fn day(books: &Books, offset: i64) -> NaiveDate {
    let today = building_today(&books.db);
    if offset >= 0 {
        today + Days::new(offset as u64)
    } else {
        today - Days::new(offset.unsigned_abs())
    }
}

fn at(on: NaiveDate, time: &str) -> String {
    format!("{on}T{time}")
}

fn book_for(books: &Books, key: &str, patient_id: &str, starts_local: &str) -> String {
    schedule::book_typed_appointment(
        &books.db,
        &request(key, key),
        &TypedBooking {
            patient_id,
            office_id: PRAKARI_OFFICE,
            appointment_type_id: EMERGENCY,
            starts_local,
            minutes: 30,
            operatory_id: CHAIR,
            provider_id: MEMBER,
            exam_dentist_id: None,
            double_booking_override: None,
        },
    )
    .unwrap()
    .appointment_id
}

fn book_visit(books: &Books, key: &str, starts_local: &str) -> String {
    book_for(books, key, &books.patient_id, starts_local)
}

struct Completion<'a> {
    code: &'a str,
    on: NaiveDate,
    plan_item_id: Option<&'a str>,
    appointment_id: Option<&'a str>,
    office_id: &'a str,
}

fn completion<'a>(on: NaiveDate, appointment_id: Option<&'a str>) -> Completion<'a> {
    Completion {
        code: CODE,
        on,
        plan_item_id: None,
        appointment_id,
        office_id: PRAKARI_OFFICE,
    }
}

fn complete_as(
    books: &Books,
    request: &CommandRequest,
    what: &Completion,
) -> Result<ProcedureCompletion, CommandError> {
    clinical::complete_procedure(
        &books.db,
        request,
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: what.code,
            service_date: what.on,
            provider_id: MEMBER,
            office_id: what.office_id,
            target: whole_mouth(),
            plan_item_id: what.plan_item_id,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: what.appointment_id,
        },
    )
}

fn complete(books: &Books, key: &str, what: &Completion) -> String {
    complete_as(books, &request(key, key), what)
        .unwrap()
        .procedure_id
}

type LinkRow = (String, Option<String>, Option<String>);

fn items(db: &Db) -> Vec<LinkRow> {
    db.conn()
        .prepare(
            "SELECT appointment_id, plan_item_id, procedure_id FROM appointment_item \
             ORDER BY position",
        )
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn linked(appointment_id: &str, procedure_id: &str) -> LinkRow {
    (
        appointment_id.to_string(),
        None,
        Some(procedure_id.to_string()),
    )
}

fn card(books: &Books, on: NaiveDate, appointment_id: &str) -> DayAppointment {
    day_book::day_book(&books.db, &READER, PRAKARI_OFFICE, on)
        .unwrap()
        .appointments
        .into_iter()
        .find(|card| card.appointment_id == appointment_id)
        .unwrap()
}

fn snapshot(db: &Db) -> Snapshot {
    let names: Vec<String> = db
        .conn()
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    names
        .into_iter()
        .map(|name| {
            let rows = table_rows(db, &name);
            (name, rows)
        })
        .collect()
}

fn changed_tables(before: &Snapshot, after: &Snapshot) -> Vec<String> {
    before
        .iter()
        .filter(|(name, rows)| after.get(*name) != Some(*rows))
        .map(|(name, _)| name.clone())
        .collect()
}

fn audit_rows(db: &Db, command_key: &str) -> Vec<(String, String, String, String)> {
    db.conn()
        .prepare(
            "SELECT audit_event.action, audit_event.target_table, audit_event.target_id, \
                    audit_event.outcome \
             FROM audit_event JOIN command ON command.id = audit_event.command_id \
             WHERE command.idempotency_key = ?1 ORDER BY audit_event.position",
        )
        .unwrap()
        .query_map([command_key], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn procedures(db: &Db) -> i64 {
    count(db, "SELECT COUNT(*) FROM procedure")
}

fn refusal<T: std::fmt::Debug>(outcome: Result<T, CommandError>) -> ClinicalError {
    match outcome {
        Err(CommandError::Clinical(refusal)) => refusal,
        other => panic!("expected a clinical refusal, got {other:?}"),
    }
}

fn assert_refused_with_nothing_written(
    books: &Books,
    before: &Snapshot,
    outcome: Result<ProcedureCompletion, CommandError>,
    expected: ClinicalError,
) {
    assert_eq!(format!("{:?}", refusal(outcome)), format!("{expected:?}"));
    let after = snapshot(&books.db);
    assert_eq!(changed_tables(before, &after), ["audit_event"]);
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM audit_event \
             WHERE action = 'complete_procedure' AND outcome = 'failed'"
        ),
        1
    );
    assert_eq!(after["audit_event"].len(), before["audit_event"].len() + 1);
    assert_eq!(procedures(&books.db), 0);
    assert_eq!(items(&books.db), Vec::<LinkRow>::new());
}

#[test]
fn a_completion_carrying_todays_visit_links_the_procedure_and_the_visit_lists_its_code_once() {
    let books = clinic();
    let today = day(&books, 0);
    let visit = book_visit(&books, "visit", &at(today, MORNING));
    let other = complete(
        &books,
        "other",
        &Completion {
            code: OTHER_CODE,
            ..completion(today, None)
        },
    );
    let procedure_id = complete(&books, "done", &completion(today, Some(&visit)));
    assert_eq!(items(&books.db), vec![linked(&visit, &procedure_id)]);
    assert_ne!(other, procedure_id);
    assert_eq!(card(&books, today, &visit).procedure_codes, ["T0002"]);
    let chart_visit = day_book::todays_visit(&books.db, &READER, &books.chart_id)
        .unwrap()
        .unwrap();
    assert_eq!(chart_visit.procedure_codes, ["T0002"]);
}

#[test]
fn an_emergency_booked_on_a_closed_day_lists_the_unplanned_procedure_done_in_it_and_the_day_stays_closed()
 {
    let books = clinic();
    let today = day(&books, 0);
    assert!(!availability::office_open_on(&books.db, PRAKARI_OFFICE, today).unwrap());
    let visit = book_visit(&books, "visit", &at(today, LATE_EVENING));
    complete(
        &books,
        "done",
        &Completion {
            code: OTHER_CODE,
            ..completion(today, Some(&visit))
        },
    );
    assert_eq!(
        card(&books, today, &visit).procedure_codes,
        [OTHER_CODE_TEXT]
    );
    assert!(
        card(&books, today, &visit)
            .appointment_type
            .unwrap()
            .is_emergency
    );
    assert!(!availability::office_open_on(&books.db, PRAKARI_OFFICE, today).unwrap());
}

#[test]
fn a_completion_without_a_visit_id_writes_the_same_tables_whether_or_not_a_visit_exists_today() {
    let without_visit = clinic();
    let with_visit = clinic();
    let today = day(&with_visit, 0);
    book_visit(&with_visit, "visit", &at(today, MORNING));
    let before_without = snapshot(&without_visit.db);
    let before_with = snapshot(&with_visit.db);
    complete(&without_visit, "done", &completion(today, None));
    complete(&with_visit, "done", &completion(today, None));
    assert_eq!(
        changed_tables(&before_with, &snapshot(&with_visit.db)),
        changed_tables(&before_without, &snapshot(&without_visit.db))
    );
    assert_eq!(items(&with_visit.db), Vec::<LinkRow>::new());
    assert_eq!(
        audit_rows(&with_visit.db, "done")
            .into_iter()
            .map(|row| (row.0, row.1))
            .collect::<Vec<_>>(),
        [("complete_procedure".to_string(), "procedure".to_string())]
    );
}

#[test]
fn a_completion_naming_an_unknown_visit_is_refused_and_writes_nothing_but_the_failure_audit() {
    let books = clinic();
    let today = day(&books, 0);
    book_visit(&books, "visit", &at(today, MORNING));
    let before = snapshot(&books.db);
    let outcome = complete_as(
        &books,
        &request("done", "done"),
        &completion(today, Some("01JA00000000000000000000FF")),
    );
    assert_refused_with_nothing_written(
        &books,
        &before,
        outcome,
        ClinicalError::UnknownAppointment,
    );
}

#[test]
fn a_completion_naming_another_charts_visit_is_refused_and_writes_nothing_but_the_failure_audit() {
    let books = clinic();
    let today = day(&books, 0);
    let (other_patient, _) = new_patient(&books.db, "bea", "Bea", "Quill");
    office_chart(&books.db, &other_patient);
    let elsewhere = book_for(&books, "elsewhere", &other_patient, &at(today, MORNING));
    let before = snapshot(&books.db);
    let outcome = complete_as(
        &books,
        &request("done", "done"),
        &completion(today, Some(&elsewhere)),
    );
    assert_refused_with_nothing_written(
        &books,
        &before,
        outcome,
        ClinicalError::ItemOnAnotherChart,
    );
}

#[test]
fn a_cancelled_visit_is_not_linked_but_the_completion_stands() {
    let books = clinic();
    let today = day(&books, 0);
    let visit = book_visit(&books, "visit", &at(today, MORNING));
    schedule::cancel_appointment(&books.db, &request("cancel", "cancel"), &visit).unwrap();
    let procedure_id = complete(&books, "done", &completion(today, Some(&visit)));
    assert_eq!(items(&books.db), Vec::<LinkRow>::new());
    assert_eq!(procedures(&books.db), 1);
    assert_eq!(
        count(
            &books.db,
            &format!("SELECT COUNT(*) FROM procedure WHERE id = '{procedure_id}'")
        ),
        1
    );
    assert_eq!(audit_rows(&books.db, "done").len(), 1);
}

#[test]
fn a_completion_dated_the_day_before_or_the_day_after_the_visit_is_not_linked() {
    let books = clinic();
    let visit_day = day(&books, -3);
    let visit = book_visit(&books, "visit", &at(visit_day, MORNING));
    for (key, offset) in [("before", -1), ("after", 1)] {
        let on = visit_day
            .checked_add_signed(chrono::Duration::days(offset))
            .unwrap();
        complete(&books, key, &completion(on, Some(&visit)));
    }
    assert_eq!(procedures(&books.db), 2);
    assert_eq!(items(&books.db), Vec::<LinkRow>::new());
    let same_day = complete(&books, "same", &completion(visit_day, Some(&visit)));
    assert_eq!(items(&books.db), vec![linked(&visit, &same_day)]);
}

#[test]
fn the_visit_date_is_the_offices_local_date_for_a_visit_late_in_the_evening() {
    let books = clinic();
    let local_day = day(&books, -3);
    let utc_day = local_day + Days::new(1);
    let visit = book_visit(&books, "visit", &at(local_day, LATE_EVENING));
    let utc_dated = complete(&books, "utc", &completion(utc_day, Some(&visit)));
    assert_eq!(items(&books.db), Vec::<LinkRow>::new());
    let local_dated = complete(&books, "local", &completion(local_day, Some(&visit)));
    assert_eq!(items(&books.db), vec![linked(&visit, &local_dated)]);
    assert_ne!(utc_dated, local_dated);
}

fn one_plan_item(books: &Books) -> String {
    let items = [PlannedItem {
        procedure_code_id: CODE,
        phase: 1,
        target: None,
        material: None,
        alloy: None,
    }];
    let version_id = plans::save_plan_version(
        &books.db,
        &request("plan", "plan"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &books.chart_id,
            },
            label: "Option A",
            items: &items,
        },
    )
    .unwrap()
    .version_id;
    books
        .db
        .conn()
        .query_row(
            "SELECT id FROM treatment_plan_item WHERE version_id = ?1",
            [&version_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn attach_plan_item(books: &Books, key: &str, visit: &str, plan_item_id: &str) {
    plans::attach_to_appointment(
        &books.db,
        &request(key, key),
        &Attachment {
            appointment_id: visit,
            item: AppointmentItem::PlanItem(plan_item_id),
        },
    )
    .unwrap();
}

#[test]
fn a_plan_item_already_attached_to_the_visit_is_not_linked_a_second_time_and_its_code_is_listed_once()
 {
    let books = clinic();
    let today = day(&books, 0);
    let visit = book_visit(&books, "visit", &at(today, MORNING));
    let plan_item_id = one_plan_item(&books);
    attach_plan_item(&books, "attach", &visit, &plan_item_id);
    complete(
        &books,
        "done",
        &Completion {
            plan_item_id: Some(&plan_item_id),
            ..completion(today, Some(&visit))
        },
    );
    assert_eq!(
        items(&books.db),
        vec![(visit.clone(), Some(plan_item_id), None)]
    );
    assert_eq!(card(&books, today, &visit).procedure_codes, ["T0002"]);
}

#[test]
fn a_plan_item_attached_to_another_visit_is_still_linked_to_the_visit_named() {
    let books = clinic();
    let today = day(&books, 0);
    let morning = book_visit(&books, "morning", &at(today, MORNING));
    let afternoon = book_visit(&books, "afternoon", &at(today, AFTERNOON));
    let plan_item_id = one_plan_item(&books);
    attach_plan_item(&books, "attach", &morning, &plan_item_id);
    let procedure_id = complete(
        &books,
        "done",
        &Completion {
            plan_item_id: Some(&plan_item_id),
            ..completion(today, Some(&afternoon))
        },
    );
    assert_eq!(
        items(&books.db),
        vec![
            (morning.clone(), Some(plan_item_id), None),
            linked(&afternoon, &procedure_id)
        ]
    );
    assert_eq!(card(&books, today, &morning).procedure_codes, ["T0002"]);
    assert_eq!(card(&books, today, &afternoon).procedure_codes, ["T0002"]);
}

#[test]
fn with_two_visits_on_one_day_the_completion_links_only_the_visit_it_names() {
    let books = clinic();
    let today = day(&books, 0);
    let morning = book_visit(&books, "morning", &at(today, MORNING));
    let afternoon = book_visit(&books, "afternoon", &at(today, AFTERNOON));
    let procedure_id = complete(&books, "done", &completion(today, Some(&afternoon)));
    assert_eq!(items(&books.db), vec![linked(&afternoon, &procedure_id)]);
    assert_eq!(
        card(&books, today, &morning).procedure_codes,
        Vec::<String>::new()
    );
    assert_eq!(card(&books, today, &afternoon).procedure_codes, ["T0002"]);
}

fn user_with(books: &Books, user: &str, role: &str, permissions: &[Permission]) {
    insert_user(&books.db, user, user);
    create_role(&books.db, role, role, permissions);
    assign_role(&books.db, user, role, None);
}

#[test]
fn a_user_with_chart_complete_and_without_schedule_book_links_the_procedure() {
    let books = clinic();
    user_with(&books, CHARTER, CHARTER_ROLE, &[Permission::ChartComplete]);
    let today = day(&books, 0);
    let visit = book_visit(&books, "visit", &at(today, MORNING));
    let procedure_id = complete_as(
        &books,
        &request_by(CHARTER, "done", "done"),
        &completion(today, Some(&visit)),
    )
    .unwrap()
    .procedure_id;
    assert_eq!(items(&books.db), vec![linked(&visit, &procedure_id)]);
}

#[test]
fn a_user_without_chart_complete_is_refused_even_with_schedule_book_and_nothing_is_linked() {
    let books = clinic();
    user_with(&books, CLERK, CLERK_ROLE, &[Permission::ScheduleBook]);
    let today = day(&books, 0);
    let visit = book_visit(&books, "visit", &at(today, MORNING));
    let outcome = complete_as(
        &books,
        &request_by(CLERK, "done", "done"),
        &completion(today, Some(&visit)),
    );
    assert!(
        matches!(
            outcome,
            Err(CommandError::Forbidden {
                permission: Permission::ChartComplete
            })
        ),
        "{outcome:?}"
    );
    assert_eq!(procedures(&books.db), 0);
    assert_eq!(items(&books.db), Vec::<LinkRow>::new());
}

#[test]
fn the_link_is_audited_once_against_the_item_and_a_completion_without_a_link_has_one_audit_row() {
    let books = clinic();
    let today = day(&books, 0);
    let visit = book_visit(&books, "visit", &at(today, MORNING));
    let procedure_id = complete(&books, "linked", &completion(today, Some(&visit)));
    let item_id: String = books
        .db
        .conn()
        .query_row("SELECT id FROM appointment_item", [], |row| row.get(0))
        .unwrap();
    assert_eq!(
        audit_rows(&books.db, "linked"),
        [
            (
                "complete_procedure".to_string(),
                "procedure".to_string(),
                procedure_id,
                "success".to_string()
            ),
            (
                "link_procedure_to_visit".to_string(),
                "appointment_item".to_string(),
                item_id,
                "success".to_string()
            ),
        ]
    );
    schedule::cancel_appointment(&books.db, &request("cancel", "cancel"), &visit).unwrap();
    let unlinked = complete(&books, "unlinked", &completion(today, Some(&visit)));
    assert_eq!(
        audit_rows(&books.db, "unlinked"),
        [(
            "complete_procedure".to_string(),
            "procedure".to_string(),
            unlinked,
            "success".to_string()
        )]
    );
}

#[test]
fn repeating_a_linked_completion_with_the_same_key_writes_one_procedure_and_one_link() {
    let books = clinic();
    let today = day(&books, 0);
    let visit = book_visit(&books, "visit", &at(today, MORNING));
    let first = complete(&books, "done", &completion(today, Some(&visit)));
    let second = complete(&books, "done", &completion(today, Some(&visit)));
    assert_eq!(first, second);
    assert_eq!(procedures(&books.db), 1);
    assert_eq!(items(&books.db), vec![linked(&visit, &first)]);
    assert_eq!(audit_rows(&books.db, "done").len(), 2);
}

fn status_of(db: &Db, procedure_id: &str) -> String {
    db.conn()
        .query_row(
            "SELECT status FROM procedure WHERE id = ?1",
            [procedure_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn creating_command(db: &Db, procedure_id: &str) -> String {
    db.conn()
        .query_row(
            "SELECT command_id FROM chart_event \
             WHERE stream_type = 'procedure' AND stream_id = ?1 ORDER BY position LIMIT 1",
            [procedure_id],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn a_procedure_entered_in_error_leaves_the_visits_code_list_but_its_link_row_stays() {
    let books = clinic();
    let today = day(&books, 0);
    let visit = book_visit(&books, "visit", &at(today, MORNING));
    let kept = complete(
        &books,
        "kept",
        &Completion {
            code: OTHER_CODE,
            ..completion(today, Some(&visit))
        },
    );
    let wrong = complete(&books, "wrong", &completion(today, Some(&visit)));
    assert_eq!(
        card(&books, today, &visit).procedure_codes,
        [OTHER_CODE_TEXT, "T0002"]
    );
    clinical_corrections::enter_in_error(
        &books.db,
        &request("error", "error"),
        ClinicalStream::Procedure(&wrong),
        "wrong tooth",
    )
    .unwrap();
    assert_eq!(
        card(&books, today, &visit).procedure_codes,
        [OTHER_CODE_TEXT]
    );
    assert_eq!(
        items(&books.db),
        vec![linked(&visit, &kept), linked(&visit, &wrong)]
    );
}

#[test]
fn undoing_a_linked_completion_keeps_the_link_row_and_drops_the_code_from_the_visit() {
    let books = clinic();
    let today = day(&books, 0);
    let visit = book_visit(&books, "visit", &at(today, MORNING));
    let procedure_id = complete(&books, "done", &completion(today, Some(&visit)));
    let command_id = creating_command(&books.db, &procedure_id);
    clinical_corrections::undo(&books.db, &request("undo", "undo"), &command_id, "undo").unwrap();
    assert_eq!(status_of(&books.db, &procedure_id), "entered_in_error");
    assert_eq!(items(&books.db), vec![linked(&visit, &procedure_id)]);
    assert_eq!(
        card(&books, today, &visit).procedure_codes,
        Vec::<String>::new()
    );
}

fn revision(procedure_id: &str, on: NaiveDate) -> RevisedProcedure<'_> {
    RevisedProcedure {
        procedure_id,
        procedure_code_id: OTHER_CODE,
        service_date: on,
        provider_id: MEMBER,
        office_id: PRAKARI_OFFICE,
        target: whole_mouth(),
        material: None,
        alloy: None,
        reason: "wrong code",
    }
}

fn corrections(books: &Books, procedure_id: &str, on: NaiveDate) -> Vec<String> {
    let revised = clinical_corrections::revise_procedure(
        &books.db,
        &request("revise", "revise"),
        &revision(procedure_id, on),
    );
    let entered = clinical_corrections::enter_in_error(
        &books.db,
        &request("enter", "enter"),
        ClinicalStream::Procedure(procedure_id),
        "wrong patient",
    );
    let undone = clinical_corrections::undo(
        &books.db,
        &request("undo", "undo"),
        &creating_command(&books.db, procedure_id),
        "undo",
    );
    [revised.map(|_| ()), entered.map(|_| ()), undone.map(|_| ())]
        .into_iter()
        .map(|outcome| format!("{outcome:?}"))
        .collect()
}

#[test]
fn a_billed_procedure_is_corrected_or_refused_the_same_whether_or_not_it_is_linked_to_a_visit() {
    let unlinked = clinic();
    let linked_books = clinic();
    let today = day(&linked_books, 0);
    let visit = book_visit(&linked_books, "visit", &at(today, MORNING));
    let plain = complete(&unlinked, "done", &completion(today, None));
    let tied = complete(&linked_books, "done", &completion(today, Some(&visit)));
    for (books, procedure_id) in [(&unlinked, &plain), (&linked_books, &tied)] {
        charges::post_charge(&books.db, &request("charge", "charge"), procedure_id).unwrap();
    }
    let expected = corrections(&unlinked, &plain, today);
    assert_eq!(
        expected,
        [
            "Err(Clinical(ProcedureMoneyFieldChanged))",
            "Err(Clinical(ProcedureHasPostedMoney))",
            "Err(Clinical(ProcedureHasPostedMoney))",
        ]
    );
    assert_eq!(corrections(&linked_books, &tied, today), expected);
    assert_eq!(status_of(&linked_books.db, &tied), "completed");
    assert_eq!(items(&linked_books.db), vec![linked(&visit, &tied)]);
}

#[test]
fn a_procedure_whose_charge_was_reversed_can_be_entered_in_error_and_stays_linked() {
    let books = clinic();
    let today = day(&books, 0);
    let visit = book_visit(&books, "visit", &at(today, MORNING));
    let procedure_id = complete(&books, "done", &completion(today, Some(&visit)));
    let entry_id =
        charges::post_charge(&books.db, &request("charge", "charge"), &procedure_id).unwrap();
    journal::reverse_entry(&books.db, &request("reverse", "reverse"), &entry_id, today).unwrap();
    clinical_corrections::enter_in_error(
        &books.db,
        &request("enter", "enter"),
        ClinicalStream::Procedure(&procedure_id),
        "wrong patient",
    )
    .unwrap();
    assert_eq!(status_of(&books.db, &procedure_id), "entered_in_error");
    assert_eq!(items(&books.db), vec![linked(&visit, &procedure_id)]);
}

#[test]
fn revising_a_linked_procedure_changes_the_code_the_visit_lists_and_keeps_the_link_row() {
    let books = clinic();
    let today = day(&books, 0);
    let visit = book_visit(&books, "visit", &at(today, MORNING));
    let procedure_id = complete(&books, "done", &completion(today, Some(&visit)));
    let before = items(&books.db);
    clinical_corrections::revise_procedure(
        &books.db,
        &request("revise", "revise"),
        &revision(&procedure_id, today),
    )
    .unwrap();
    assert_eq!(items(&books.db), before);
    assert_eq!(
        card(&books, today, &visit).procedure_codes,
        [OTHER_CODE_TEXT]
    );
}

#[test]
fn stating_a_cause_on_a_linked_extraction_keeps_the_link_row() {
    let books = clinic();
    let today = day(&books, 0);
    let visit = book_visit(&books, "visit", &at(today, MORNING));
    let procedure_id = complete(
        &books,
        "done",
        &Completion {
            code: EXTRACTION_CODE,
            ..completion(today, Some(&visit))
        },
    );
    let before = items(&books.db);
    clinical_corrections::revise_missing_reason(
        &books.db,
        &request("cause", "cause"),
        None,
        Some(&procedure_id),
        MissingReason::Caries,
        "operative note",
    )
    .unwrap();
    assert_eq!(items(&books.db), before);
    assert_eq!(items(&books.db), vec![linked(&visit, &procedure_id)]);
}

fn moved(starts_local: &str) -> TypedMove<'_> {
    TypedMove {
        starts_local,
        minutes: 30,
        operatory_id: CHAIR,
        provider_id: MEMBER,
        exam_dentist_id: None,
        double_booking_override: None,
    }
}

#[test]
fn a_rescheduled_visit_keeps_its_linked_procedures() {
    let books = clinic();
    let today = day(&books, 0);
    let visit = book_visit(&books, "visit", &at(today, MORNING));
    let procedure_id = complete(&books, "done", &completion(today, Some(&visit)));
    let later = at(day(&books, 2), AFTERNOON);
    schedule::reschedule_typed_appointment(
        &books.db,
        &request("move", "move"),
        &visit,
        &moved(&later),
    )
    .unwrap();
    assert_eq!(items(&books.db), vec![linked(&visit, &procedure_id)]);
    assert_eq!(
        card(&books, day(&books, 2), &visit).procedure_codes,
        ["T0002"]
    );
}

#[test]
fn a_visit_cancelled_after_the_work_keeps_its_linked_procedures() {
    let books = clinic();
    let today = day(&books, 0);
    let visit = book_visit(&books, "visit", &at(today, MORNING));
    let procedure_id = complete(&books, "done", &completion(today, Some(&visit)));
    schedule::cancel_appointment(&books.db, &request("cancel", "cancel"), &visit).unwrap();
    assert_eq!(items(&books.db), vec![linked(&visit, &procedure_id)]);
}

#[test]
fn a_rebooked_visit_leaves_the_linked_procedure_on_the_old_visit() {
    let books = clinic();
    let today = day(&books, 0);
    let visit = book_visit(&books, "visit", &at(today, MORNING));
    let procedure_id = complete(&books, "done", &completion(today, Some(&visit)));
    let later = at(day(&books, 2), AFTERNOON);
    let replacement = schedule::rebook_typed_appointment(
        &books.db,
        &request("rebook", "rebook"),
        &visit,
        &moved(&later),
    )
    .unwrap()
    .appointment_id;
    assert_ne!(replacement, visit);
    assert_eq!(items(&books.db), vec![linked(&visit, &procedure_id)]);
    assert_eq!(
        card(&books, day(&books, 2), &replacement).procedure_codes,
        Vec::<String>::new()
    );
}

fn unused_for(books: &Books, user: &str) -> Vec<Permission> {
    access_review::unused_permissions(
        &books.db,
        &Reader { user_id: AUDITOR },
        access_review::UNUSED_PERMISSION_DAYS,
    )
    .unwrap()
    .into_iter()
    .filter(|found| found.user_id == user)
    .map(|found| found.permission)
    .collect()
}

fn reviewed_books() -> Books {
    let books = clinic();
    user_with(
        &books,
        AUDITOR,
        AUDITOR_ROLE,
        &[Permission::SecurityAuditView],
    );
    user_with(
        &books,
        BOTH,
        BOTH_ROLE,
        &[Permission::ChartComplete, Permission::ScheduleBook],
    );
    books
}

#[test]
fn a_completion_linked_to_a_visit_does_not_count_as_a_use_of_schedule_book() {
    let books = reviewed_books();
    let today = day(&books, 0);
    let visit = book_visit(&books, "visit", &at(today, MORNING));
    complete_as(
        &books,
        &request_by(BOTH, "done", "done"),
        &completion(today, Some(&visit)),
    )
    .unwrap();
    assert_eq!(items(&books.db).len(), 1);
    assert_eq!(unused_for(&books, BOTH), [Permission::ScheduleBook]);
}

#[test]
fn attaching_a_plan_item_to_a_visit_still_counts_as_a_use_of_schedule_book() {
    let books = reviewed_books();
    let today = day(&books, 0);
    let visit = book_visit(&books, "visit", &at(today, MORNING));
    let plan_item_id = one_plan_item(&books);
    plans::attach_to_appointment(
        &books.db,
        &request_by(BOTH, "attach", "attach"),
        &Attachment {
            appointment_id: &visit,
            item: AppointmentItem::PlanItem(&plan_item_id),
        },
    )
    .unwrap();
    assert_eq!(unused_for(&books, BOTH), [Permission::ChartComplete]);
}

fn missing_tooth_14(books: &Books, on: NaiveDate) {
    clinical::record_finding(
        &books.db,
        &request("missing", "missing"),
        &RecordedFinding {
            chart_id: &books.chart_id,
            finding_type: "missing",
            observed_on: on,
            target: Some(AnatomicalTargetInput {
                numbering_system: Some("universal"),
                tooth: Some("14"),
                surfaces: None,
                region_kind: None,
                region: None,
            }),
            material: None,
            alloy: None,
            label: None,
            missing_reason: None,
            missing_tooth_override: None,
        },
    )
    .unwrap();
}

#[test]
fn a_completion_with_a_missing_tooth_override_and_a_link_writes_each_audit_row_against_its_target()
{
    let books = clinic();
    let today = day(&books, 0);
    let visit = book_visit(&books, "visit", &at(today, MORNING));
    missing_tooth_14(&books, today);
    let procedure_id = clinical::complete_procedure(
        &books.db,
        &request("done", "done"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: CODE,
            service_date: today,
            provider_id: MEMBER,
            office_id: PRAKARI_OFFICE,
            target: AnatomicalTargetInput {
                numbering_system: Some("universal"),
                tooth: Some("14"),
                surfaces: None,
                region_kind: None,
                region: None,
            },
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: Some("patient insists"),
            appointment_id: Some(&visit),
        },
    )
    .unwrap()
    .procedure_id;
    let item_id: String = books
        .db
        .conn()
        .query_row("SELECT id FROM appointment_item", [], |row| row.get(0))
        .unwrap();
    let row = |action: &str, table: &str, target: &str| {
        (
            action.to_string(),
            table.to_string(),
            target.to_string(),
            "success".to_string(),
        )
    };
    assert_eq!(
        audit_rows(&books.db, "done"),
        [
            row("complete_procedure", "procedure", &procedure_id),
            row("override_missing_tooth", "procedure", &procedure_id),
            row("link_procedure_to_visit", "appointment_item", &item_id),
        ]
    );
}

#[test]
fn a_completion_at_another_office_than_the_visit_completes_and_writes_no_link() {
    let books = clinic();
    insert_prakari_chicago_office(&books.db);
    let today = day(&books, 0);
    let visit = book_visit(&books, "visit", &at(today, MORNING));
    execute(
        &books.db,
        "UPDATE appointment SET office_id = ?1 WHERE id = ?2",
        [PRAKARI_CHICAGO_OFFICE, &visit],
    );
    complete(&books, "elsewhere", &completion(today, Some(&visit)));
    assert_eq!(procedures(&books.db), 1);
    assert_eq!(items(&books.db), Vec::<LinkRow>::new());
    let there = complete(
        &books,
        "there",
        &Completion {
            office_id: PRAKARI_CHICAGO_OFFICE,
            ..completion(today, Some(&visit))
        },
    );
    assert_eq!(items(&books.db), vec![linked(&visit, &there)]);
}

fn short_notice_items(books: &Books, visit: &str) -> Vec<lists::ShortNoticeItem> {
    lists::short_notice(&books.db, &READER)
        .unwrap()
        .into_iter()
        .find(|row| row.appointment_id == visit)
        .unwrap()
        .items
}

#[test]
fn the_short_notice_list_counts_live_linked_procedures_and_plan_items_but_not_ones_entered_in_error_or_undone()
 {
    let books = clinic();
    let today = day(&books, 0);
    let visit = book_visit(&books, "visit", &at(today, MORNING));
    execute(&books.db, "UPDATE appointment SET asap = 1", []);
    let plan_item_id = one_plan_item(&books);
    attach_plan_item(&books, "attach", &visit, &plan_item_id);
    let live = complete(&books, "live", &completion(today, Some(&visit)));
    let wrong = complete(&books, "wrong", &completion(today, Some(&visit)));
    let undone = complete(&books, "undone", &completion(today, Some(&visit)));
    clinical_corrections::enter_in_error(
        &books.db,
        &request("error", "error"),
        ClinicalStream::Procedure(&wrong),
        "wrong tooth",
    )
    .unwrap();
    clinical_corrections::undo(
        &books.db,
        &request("undo", "undo"),
        &creating_command(&books.db, &undone),
        "undo",
    )
    .unwrap();
    assert_eq!(status_of(&books.db, &undone), "entered_in_error");
    let item = |plan_item_id: Option<&str>, procedure_id: Option<&str>| lists::ShortNoticeItem {
        plan_item_id: plan_item_id.map(str::to_string),
        procedure_id: procedure_id.map(str::to_string),
    };
    assert_eq!(
        short_notice_items(&books, &visit),
        [item(Some(&plan_item_id), None), item(None, Some(&live))]
    );
}
