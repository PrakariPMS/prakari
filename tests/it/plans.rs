use crate::common::*;
use prakari::charges;
use prakari::chart_state::{self, EntryId, PlanView, SelectedPlan};
use prakari::claims;
use prakari::clinical::{
    self, AnatomicalTargetInput, ClinicalError, CompletedProcedure, Reference, TargetProjection,
};
use prakari::clinical_corrections::{self, ClinicalStream};
use prakari::code_anatomy::CodeAnatomyWarning;
use prakari::commands::CommandError;
use prakari::finding_types::{AlloyGrade, Material};
use prakari::local_time::LocalRange;
use prakari::permissions::Permission;
use prakari::plans::{
    self, AppointmentItem, Attachment, ExpectedFigures, PlanItemAction, PlanItemContext,
    PlanItemEvent, PlanItemState, PlanItemWarning, PlanRefusal, PlanTarget, PlanVersion,
    PlanVersionContext, PlanVersionEvent, PlanVersionState, PlanWarning, PlannedItem,
    allowed_actions, allowed_version_actions, transition, transition_version,
};
use prakari::schedule::{self, NewAppointment};

const OTHER_PRACTICE: &str = "01JA0000000000000000000201";
const OTHER_PRACTICE_CODE: &str = "01JA0000000000000000000202";
const EARLIER_PHASE_TWO: &str = "01JA0000000000000000000171";
const LATER_PHASE_TWO: &str = "01JA0000000000000000000172";
const EARLIER_CREATED_PLAN: &str = "01JA0000000000000000000401";
const LATER_CREATED_PLAN_FIRST: &str = "01JA0000000000000000000403";
const LATER_CREATED_PLAN_CURRENT: &str = "01JA0000000000000000000405";
const EARLIER_PLAN_REVISED: &str = "01JA0000000000000000000407";

fn one_item(code: &str) -> Vec<PlannedItem<'_>> {
    vec![PlannedItem {
        procedure_code_id: code,
        phase: 1,
        target: None,
        material: None,
        alloy: None,
    }]
}

fn save(books: &Books, key: &str, plan: PlanTarget, label: &str, code: &str) -> String {
    try_save(books, key, plan, label, code).unwrap()
}

fn try_save(
    books: &Books,
    key: &str,
    plan: PlanTarget,
    label: &str,
    code: &str,
) -> Result<String, CommandError> {
    plans::save_plan_version(
        &books.db,
        &request(key, key),
        &PlanVersion {
            plan,
            label,
            items: &one_item(code),
        },
    )
    .map(|saved| saved.version_id)
}

fn first_version(books: &Books, chart_id: &str) -> String {
    save(
        books,
        &format!("plan-{chart_id}"),
        PlanTarget::NewPlan { chart_id },
        "Option A",
        CODE,
    )
}

fn item_of(books: &Books, version_id: &str) -> String {
    books
        .db
        .conn()
        .query_row(
            "SELECT id FROM treatment_plan_item WHERE version_id = ?1",
            [version_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn planned_item(books: &Books) -> String {
    let version_id = first_version(books, &books.chart_id);
    item_of(books, &version_id)
}

fn accept(books: &Books, key: &str, plan_item_id: &str) -> Result<String, CommandError> {
    accept_expecting(books, key, plan_item_id, &ExpectedFigures::default())
}

fn complete_for(
    books: &Books,
    key: &str,
    chart_id: &str,
    plan_item_id: Option<&str>,
) -> Result<String, CommandError> {
    clinical::complete_procedure(
        &books.db,
        &request(key, key),
        &CompletedProcedure {
            chart_id,
            procedure_code_id: CODE,
            service_date: service_date(),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: whole_mouth(),
            plan_item_id,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .map(|completion| completion.procedure_id)
}

fn book_for(books: &Books, key: &str, patient_id: &str) -> String {
    let visit = LocalRange {
        starts_local: Some("2026-11-10T09:00:00"),
        ends_local: Some("2026-11-10T10:00:00"),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    schedule::book_appointment(
        &books.db,
        &request(key, key),
        &NewAppointment {
            patient_id,
            office_id: PRAKARI_OFFICE,
            visit,
            operatory: None,
            dentist: None,
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap()
    .appointment_id
}

fn attach(
    books: &Books,
    key: &str,
    appointment_id: &str,
    item: AppointmentItem,
) -> Result<String, CommandError> {
    plans::attach_to_appointment(
        &books.db,
        &request(key, key),
        &Attachment {
            appointment_id,
            item,
        },
    )
}

fn refusal(outcome: Result<String, CommandError>) -> ClinicalError {
    match outcome {
        Err(CommandError::Clinical(refusal)) => refusal,
        other => panic!("expected a clinical refusal, got {other:?}"),
    }
}

fn failed_audits(books: &Books, action: &str) -> i64 {
    count(
        &books.db,
        &format!(
            "SELECT COUNT(*) FROM audit_event WHERE action = '{action}' AND outcome = 'failed'"
        ),
    )
}

fn other_patient_chart(books: &Books) -> (String, String) {
    let (patient_id, _) = new_patient(&books.db, "grace", "Grace", "Hopper");
    let chart_id = office_chart(&books.db, &patient_id);
    (patient_id, chart_id)
}

#[test]
fn accepting_a_plan_item_leaves_the_procedure_uncompleted_and_posts_no_money() {
    let books = books();
    let plan_item_id = planned_item(&books);
    accept(&books, "accept", &plan_item_id).unwrap();
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM procedure"), 0);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM journal_entry"), 0);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM journal_line"), 0);
    let status: String = books
        .db
        .conn()
        .query_row(
            "SELECT status FROM treatment_plan_item WHERE id = ?1",
            [&plan_item_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(status, "accepted");
}

#[test]
fn completing_an_accepted_plan_item_posts_no_money_until_post_charge() {
    let books = books();
    let plan_item_id = planned_item(&books);
    accept(&books, "accept", &plan_item_id).unwrap();
    let procedure_id =
        complete_for(&books, "complete", &books.chart_id, Some(&plan_item_id)).unwrap();
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM journal_line"), 0);
    let linked: String = books
        .db
        .conn()
        .query_row(
            "SELECT plan_item_id FROM procedure_plan_item WHERE procedure_id = ?1",
            [&procedure_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(linked, plan_item_id);
    charges::post_charge(&books.db, &request("charge", "charge"), &procedure_id).unwrap();
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM journal_line"), 2);
}

#[test]
fn completing_a_procedure_for_a_plan_item_on_another_chart_is_refused_and_writes_nothing() {
    let books = books();
    let (_, other_chart) = other_patient_chart(&books);
    let version_id = first_version(&books, &other_chart);
    let foreign_item = item_of(&books, &version_id);
    let outcome = complete_for(&books, "complete", &books.chart_id, Some(&foreign_item));
    assert!(matches!(
        refusal(outcome),
        ClinicalError::ItemOnAnotherChart
    ));
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM procedure"), 0);
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM procedure_plan_item"),
        0
    );
    assert_eq!(failed_audits(&books, "complete_procedure"), 1);
}

#[test]
fn completing_a_procedure_for_an_unknown_plan_item_is_refused() {
    let books = books();
    let outcome = complete_for(&books, "complete", &books.chart_id, Some("missing"));
    assert!(matches!(refusal(outcome), ClinicalError::UnknownPlanItem));
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM procedure"), 0);
}

#[test]
fn attaching_a_plan_item_from_another_chart_is_refused_and_writes_nothing() {
    let books = books();
    let (_, other_chart) = other_patient_chart(&books);
    let version_id = first_version(&books, &other_chart);
    let foreign_item = item_of(&books, &version_id);
    let appointment_id = book_for(&books, "book", &books.patient_id);
    let outcome = attach(
        &books,
        "attach",
        &appointment_id,
        AppointmentItem::PlanItem(&foreign_item),
    );
    assert!(matches!(
        refusal(outcome),
        ClinicalError::ItemOnAnotherChart
    ));
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM appointment_item"), 0);
    assert_eq!(failed_audits(&books, "attach_to_appointment"), 1);
}

#[test]
fn attaching_a_procedure_from_another_chart_is_refused_and_writes_nothing() {
    let books = books();
    let (_, other_chart) = other_patient_chart(&books);
    let foreign_procedure = complete_on(&books.db, "foreign", &other_chart, CODE, service_date());
    let appointment_id = book_for(&books, "book", &books.patient_id);
    let outcome = attach(
        &books,
        "attach",
        &appointment_id,
        AppointmentItem::Procedure(&foreign_procedure),
    );
    assert!(matches!(
        refusal(outcome),
        ClinicalError::ItemOnAnotherChart
    ));
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM appointment_item"), 0);
    assert_eq!(failed_audits(&books, "attach_to_appointment"), 1);
}

#[test]
fn attaching_a_plan_item_from_the_appointments_chart_names_only_the_plan_item() {
    let books = books();
    let plan_item_id = planned_item(&books);
    let appointment_id = book_for(&books, "book", &books.patient_id);
    attach(
        &books,
        "attach",
        &appointment_id,
        AppointmentItem::PlanItem(&plan_item_id),
    )
    .unwrap();
    let (stored_appointment, plan_item, procedure): (String, Option<String>, Option<String>) =
        books
            .db
            .conn()
            .query_row(
                "SELECT appointment_id, plan_item_id, procedure_id FROM appointment_item",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
    assert_eq!(stored_appointment, appointment_id);
    assert_eq!(plan_item.as_deref(), Some(plan_item_id.as_str()));
    assert_eq!(procedure, None);
}

#[test]
fn attaching_a_procedure_from_the_appointments_chart_names_only_the_procedure() {
    let books = books();
    let procedure_id = complete_on(&books.db, "done", &books.chart_id, CODE, service_date());
    let appointment_id = book_for(&books, "book", &books.patient_id);
    attach(
        &books,
        "attach",
        &appointment_id,
        AppointmentItem::Procedure(&procedure_id),
    )
    .unwrap();
    let (plan_item, procedure): (Option<String>, Option<String>) = books
        .db
        .conn()
        .query_row(
            "SELECT plan_item_id, procedure_id FROM appointment_item",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(plan_item, None);
    assert_eq!(procedure.as_deref(), Some(procedure_id.as_str()));
}

fn is_ulid(id: &str) -> bool {
    id.len() == 26
        && id
            .chars()
            .all(|character| character.is_ascii_digit() || character.is_ascii_uppercase())
}

fn attach_audit_targets(books: &Books) -> Vec<(String, String)> {
    books
        .db
        .conn()
        .prepare(
            "SELECT target_table, target_id FROM audit_event \
             WHERE action = 'attach_to_appointment' AND outcome = 'success' ORDER BY position",
        )
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn attaching_an_item_audits_the_appointment_item_ulid_as_the_target() {
    let books = books();
    let plan_item_id = planned_item(&books);
    let procedure_id = complete_on(&books.db, "done", &books.chart_id, CODE, service_date());
    let appointment_id = book_for(&books, "book", &books.patient_id);
    let plan_attached = attach(
        &books,
        "attach-plan",
        &appointment_id,
        AppointmentItem::PlanItem(&plan_item_id),
    )
    .unwrap();
    let procedure_attached = attach(
        &books,
        "attach-procedure",
        &appointment_id,
        AppointmentItem::Procedure(&procedure_id),
    )
    .unwrap();
    assert!(is_ulid(&plan_attached), "{plan_attached}");
    assert!(is_ulid(&procedure_attached), "{procedure_attached}");
    let stored: Vec<String> = books
        .db
        .conn()
        .prepare("SELECT id FROM appointment_item ORDER BY position")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(stored, [plan_attached.clone(), procedure_attached.clone()]);
    assert_eq!(
        attach_audit_targets(&books),
        [
            ("appointment_item".to_string(), plan_attached),
            ("appointment_item".to_string(), procedure_attached),
        ]
    );
}

#[test]
fn attaching_an_item_never_audits_an_integer_target_id() {
    let books = books();
    let plan_item_id = planned_item(&books);
    let appointment_id = book_for(&books, "book", &books.patient_id);
    attach(
        &books,
        "attach",
        &appointment_id,
        AppointmentItem::PlanItem(&plan_item_id),
    )
    .unwrap();
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM audit_event \
         WHERE target_table IN ('user_role', 'user_override', 'conflict_acknowledgement', \
                                'appointment_item', 'resource_reservation') \
           AND target_id <> '' AND target_id NOT GLOB '*[^0-9]*'"
        ),
        0
    );
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM audit_event WHERE target_table = 'appointment_item'"
        ),
        1
    );
}

#[test]
fn appointment_items_are_ulid_keyed_without_rowids_and_carry_an_entry_position() {
    let books = books();
    let (id_type, strict, without_rowid): (String, i64, i64) = books
        .db
        .conn()
        .query_row(
            "SELECT info.type, tables.strict, tables.wr \
             FROM pragma_table_info('appointment_item') info \
             JOIN pragma_table_list tables ON tables.name = 'appointment_item' \
             WHERE info.name = 'id'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!((id_type.as_str(), strict, without_rowid), ("TEXT", 1, 1));
    let position: (String, i64) = books
        .db
        .conn()
        .query_row(
            "SELECT type, \"notnull\" FROM pragma_table_info('appointment_item') \
             WHERE name = 'position'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(position, ("INTEGER".to_string(), 1));
    let plan_item_id = planned_item(&books);
    let appointment_id = book_for(&books, "book", &books.patient_id);
    attach(
        &books,
        "attach",
        &appointment_id,
        AppointmentItem::PlanItem(&plan_item_id),
    )
    .unwrap();
    assert_eq!(count(&books.db, "SELECT position FROM appointment_item"), 1);
}

#[test]
fn attaching_to_an_unknown_appointment_is_refused() {
    let books = books();
    let plan_item_id = planned_item(&books);
    let outcome = attach(
        &books,
        "attach",
        "missing",
        AppointmentItem::PlanItem(&plan_item_id),
    );
    assert!(matches!(
        refusal(outcome),
        ClinicalError::UnknownAppointment
    ));
}

#[test]
fn attaching_an_unknown_item_is_refused() {
    let books = books();
    let appointment_id = book_for(&books, "book", &books.patient_id);
    let plan_outcome = attach(
        &books,
        "attach-plan",
        &appointment_id,
        AppointmentItem::PlanItem("missing"),
    );
    assert!(matches!(
        refusal(plan_outcome),
        ClinicalError::UnknownPlanItem
    ));
    let procedure_outcome = attach(
        &books,
        "attach-procedure",
        &appointment_id,
        AppointmentItem::Procedure("missing"),
    );
    assert!(matches!(
        refusal(procedure_outcome),
        ClinicalError::UnknownProcedure
    ));
}

#[test]
fn attaching_with_the_same_key_twice_adds_one_item() {
    let books = books();
    let plan_item_id = planned_item(&books);
    let appointment_id = book_for(&books, "book", &books.patient_id);
    let item = AppointmentItem::PlanItem(&plan_item_id);
    let first = attach(&books, "attach", &appointment_id, item).unwrap();
    let second = attach(&books, "attach", &appointment_id, item).unwrap();
    assert_eq!(first, second);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM appointment_item"), 1);
}

#[test]
fn a_second_plan_version_keeps_the_first_and_numbers_after_it() {
    let books = books();
    let first = first_version(&books, &books.chart_id);
    let plan_id: String = books
        .db
        .conn()
        .query_row("SELECT id FROM treatment_plan", [], |row| row.get(0))
        .unwrap();
    let second = save(
        &books,
        "second",
        PlanTarget::ExistingPlan { plan_id: &plan_id },
        "Option B",
        CODE,
    );
    let versions: Vec<(String, i64, String)> = {
        let mut statement = books
            .db
            .conn()
            .prepare(
                "SELECT id, version_number, label FROM treatment_plan_version ORDER BY version_number",
            )
            .unwrap();
        statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    assert_eq!(
        versions,
        vec![
            (first, 1, "Option A".to_string()),
            (second, 2, "Option B".to_string()),
        ]
    );
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM treatment_plan"), 1);
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM treatment_plan_item"),
        2
    );
}

#[test]
fn plan_projection_matches_a_replay_of_its_events() {
    let books = books();
    let first = first_version(&books, &books.chart_id);
    let plan_id: String = books
        .db
        .conn()
        .query_row("SELECT id FROM treatment_plan", [], |row| row.get(0))
        .unwrap();
    let second = save(
        &books,
        "second",
        PlanTarget::ExistingPlan { plan_id: &plan_id },
        "Option B",
        CODE,
    );
    accept(&books, "accept", &item_of(&books, &second)).unwrap();
    let stored = plans::stored_plan(&books.db, &READER, &plan_id)
        .unwrap()
        .unwrap();
    let replayed = plans::replay_plan(&books.db, &READER, &plan_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored, replayed);
    assert_eq!(stored.versions.len(), 2);
    assert_eq!(stored.versions[0].status, "superseded");
    assert_eq!(stored.versions[0].items[0].status, "proposed");
    assert_eq!(stored.versions[0].items[0].acceptances.len(), 0);
    assert_eq!(stored.versions[1].status, "current");
    assert_eq!(stored.versions[1].items[0].status, "accepted");
    assert_eq!(stored.versions[1].items[0].acceptances.len(), 1);
    assert_eq!(stored.versions[0].id, first);
}

fn assert_stored_plan_matches_replay(books: &Books, plan_id: &str, after: &str) {
    let stored = plans::stored_plan(&books.db, &READER, plan_id).unwrap();
    assert!(stored.is_some(), "no stored plan after {after}");
    assert_eq!(
        stored,
        plans::replay_plan(&books.db, &READER, plan_id).unwrap(),
        "stored plan differs from its replay after {after}"
    );
}

fn items_of(books: &Books, version_id: &str) -> Vec<String> {
    let mut statement = books
        .db
        .conn()
        .prepare("SELECT id FROM treatment_plan_item WHERE version_id = ?1 ORDER BY id")
        .unwrap();
    statement
        .query_map([version_id], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn stored_plan_lists_items_by_phase_then_the_order_they_were_entered() {
    let books = books();
    save_items(
        &books,
        "entered",
        &[
            PlannedItem {
                phase: 2,
                ..metal_item(None, None)
            },
            PlannedItem {
                phase: 1,
                ..metal_item(None, None)
            },
            PlannedItem {
                phase: 3,
                ..metal_item(None, None)
            },
        ],
    )
    .unwrap();
    let plan_id: String = books
        .db
        .conn()
        .query_row("SELECT id FROM treatment_plan", [], |row| row.get(0))
        .unwrap();
    let stored = plans::stored_plan(&books.db, &READER, &plan_id)
        .unwrap()
        .unwrap();
    let replayed = plans::replay_plan(&books.db, &READER, &plan_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored, replayed);
    let phases: Vec<i64> = stored.versions[0]
        .items
        .iter()
        .map(|item| item.phase)
        .collect();
    assert_eq!(phases, [1, 2, 3]);
}

fn coded_item(procedure_code_id: &'static str, phase: i64) -> PlannedItem<'static> {
    PlannedItem {
        procedure_code_id,
        phase,
        target: None,
        material: None,
        alloy: None,
    }
}

fn crossed_phase_items() -> [PlannedItem<'static>; 3] {
    [
        coded_item(EARLIER_PHASE_TWO, 2),
        coded_item(CODE, 1),
        coded_item(LATER_PHASE_TWO, 2),
    ]
}

fn save_crossed_phases(books: &Books, key: &str, plan: PlanTarget) -> String {
    insert_code(&books.db, EARLIER_PHASE_TWO, "T0171");
    insert_code(&books.db, LATER_PHASE_TWO, "T0172");
    let items = crossed_phase_items();
    plans::save_plan_version(
        &books.db,
        &request(key, key),
        &PlanVersion {
            plan,
            label: "Option A",
            items: &items,
        },
    )
    .unwrap()
    .version_id
}

fn plan_id_of(books: &Books, version_id: &str) -> String {
    books
        .db
        .conn()
        .query_row(
            "SELECT plan_id FROM treatment_plan_version WHERE id = ?1",
            [version_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn code_order(items: &[prakari::plans::PlanItemProjection]) -> Vec<&str> {
    items
        .iter()
        .map(|item| item.procedure_code_id.as_str())
        .collect()
}

#[test]
fn open_and_stored_plan_items_follow_phase_then_entry_order() {
    let books = books();
    let version_id = save_crossed_phases(
        &books,
        "crossed",
        PlanTarget::NewPlan {
            chart_id: &books.chart_id,
        },
    );
    let plan_id = plan_id_of(&books, &version_id);
    let stored = plans::stored_plan(&books.db, &READER, &plan_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        stored,
        plans::replay_plan(&books.db, &READER, &plan_id)
            .unwrap()
            .unwrap()
    );
    let expected = [CODE, EARLIER_PHASE_TWO, LATER_PHASE_TWO];
    assert_eq!(code_order(&stored.versions[0].items), expected);
    let open = plans::open_planned_items(&books.db, &READER, &books.chart_id).unwrap();
    let open_codes: Vec<&str> = open
        .iter()
        .map(|item| item.procedure_code_id.as_str())
        .collect();
    assert_eq!(open_codes, expected);
    let earlier = stored.versions[0]
        .items
        .iter()
        .find(|item| item.procedure_code_id == EARLIER_PHASE_TWO)
        .unwrap();
    let later = stored.versions[0]
        .items
        .iter()
        .find(|item| item.procedure_code_id == LATER_PHASE_TWO)
        .unwrap();
    assert!(earlier.id > later.id);
}

#[test]
fn a_later_plan_version_keeps_phase_then_entry_order() {
    let books = books();
    let first = save_crossed_phases(
        &books,
        "crossed",
        PlanTarget::NewPlan {
            chart_id: &books.chart_id,
        },
    );
    let plan_id = plan_id_of(&books, &first);
    let items = crossed_phase_items();
    let second = plans::save_plan_version(
        &books.db,
        &request("carried", "carried"),
        &PlanVersion {
            plan: PlanTarget::ExistingPlan { plan_id: &plan_id },
            label: "Option B",
            items: &items,
        },
    )
    .unwrap()
    .version_id;
    let stored = plans::stored_plan(&books.db, &READER, &plan_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        stored,
        plans::replay_plan(&books.db, &READER, &plan_id)
            .unwrap()
            .unwrap()
    );
    let expected = [CODE, EARLIER_PHASE_TWO, LATER_PHASE_TWO];
    assert_eq!(code_order(&stored.versions[0].items), expected);
    assert_eq!(code_order(&stored.versions[1].items), expected);
    assert_ne!(
        stored.versions[0].items[1].id,
        stored.versions[1].items[1].id
    );
    let open = plans::open_planned_items(&books.db, &READER, &books.chart_id).unwrap();
    let open_ids: Vec<&str> = open.iter().map(|item| item.plan_item_id.as_str()).collect();
    let carried_ids: Vec<&str> = stored.versions[1]
        .items
        .iter()
        .map(|item| item.id.as_str())
        .collect();
    assert_eq!(open_ids, carried_ids);
    let carried_earlier = stored.versions[1]
        .items
        .iter()
        .find(|item| item.procedure_code_id == EARLIER_PHASE_TWO)
        .unwrap();
    let carried_later = stored.versions[1]
        .items
        .iter()
        .find(|item| item.procedure_code_id == LATER_PHASE_TWO)
        .unwrap();
    assert!(carried_earlier.id > carried_later.id);
    assert_ne!(first, second);
}

fn quadrant_item(procedure_code_id: &'static str) -> PlannedItem<'static> {
    PlannedItem {
        procedure_code_id,
        phase: 1,
        target: Some(AnatomicalTargetInput {
            numbering_system: Some("universal"),
            tooth: None,
            surfaces: None,
            region_kind: Some("quadrant"),
            region: Some("upper_right"),
        }),
        material: None,
        alloy: None,
    }
}

fn save_one(books: &Books, key: &str, plan: PlanTarget, label: &str, code: &'static str) -> String {
    let item = quadrant_item(code);
    plans::save_plan_version(
        &books.db,
        &request(key, key),
        &PlanVersion {
            plan,
            label,
            items: &[item],
        },
    )
    .unwrap()
    .version_id
}

fn creating_position(books: &Books, plan_id: &str) -> i64 {
    books
        .db
        .conn()
        .query_row(
            "SELECT position FROM chart_event \
             WHERE stream_type = 'treatment_plan' AND stream_id = ?1 AND stream_seq = 1",
            [plan_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn assert_latest_reads(books: &Books, version_id: &str, item_id: &str) {
    let latest = plans::latest_plan_version_id(&books.db, &READER, &books.chart_id)
        .unwrap()
        .unwrap();
    let open = plans::open_planned_items(&books.db, &READER, &books.chart_id).unwrap();
    let open_ids: Vec<&str> = open.iter().map(|item| item.plan_item_id.as_str()).collect();
    let state = chart_state::chart_state_on_building_day(
        &books.db,
        &READER,
        &books.chart_id,
        Some(SelectedPlan {
            version_id: &latest,
            view: PlanView::Current,
        }),
    )
    .unwrap();
    let painted: Vec<&str> = state
        .region("quadrant", Some("upper_right"))
        .into_iter()
        .flat_map(|region| region.layers.iter())
        .filter_map(|layer| match &layer.source {
            EntryId::PlanItem(id) => Some(id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(latest, version_id);
    assert_eq!(open_ids, [item_id]);
    assert_eq!(painted, [item_id]);
}

#[test]
fn latest_plan_reads_return_the_later_created_plan_when_its_id_sorts_earlier() {
    let books = books();
    insert_code(&books.db, EARLIER_CREATED_PLAN, "T0401");
    insert_code(&books.db, LATER_CREATED_PLAN_FIRST, "T0403");
    insert_code(&books.db, LATER_CREATED_PLAN_CURRENT, "T0405");
    insert_code(&books.db, EARLIER_PLAN_REVISED, "T0407");
    let earlier_version = save_one(
        &books,
        "earlier-plan",
        PlanTarget::NewPlan {
            chart_id: &books.chart_id,
        },
        "Earlier",
        EARLIER_CREATED_PLAN,
    );
    let earlier_plan = plan_id_of(&books, &earlier_version);
    let later_first = save_one(
        &books,
        "later-plan",
        PlanTarget::NewPlan {
            chart_id: &books.chart_id,
        },
        "Later",
        LATER_CREATED_PLAN_FIRST,
    );
    let later_plan = plan_id_of(&books, &later_first);
    assert!(earlier_plan > later_plan);
    assert!(creating_position(&books, &earlier_plan) < creating_position(&books, &later_plan));
    assert_latest_reads(&books, &later_first, &item_of(&books, &later_first));
    let later_current = save_one(
        &books,
        "later-revised",
        PlanTarget::ExistingPlan {
            plan_id: &later_plan,
        },
        "Later revised",
        LATER_CREATED_PLAN_CURRENT,
    );
    assert!(later_first > later_current);
    assert_latest_reads(&books, &later_current, &item_of(&books, &later_current));
    let earlier_revised = save_one(
        &books,
        "earlier-revised",
        PlanTarget::ExistingPlan {
            plan_id: &earlier_plan,
        },
        "Earlier revised",
        EARLIER_PLAN_REVISED,
    );
    assert!(later_current > earlier_revised);
    assert_latest_reads(&books, &later_current, &item_of(&books, &later_current));
}

#[test]
fn the_plan_rows_equal_the_replay_of_its_stream_after_every_command() {
    let books = books();
    let first = plans::save_plan_version(
        &books.db,
        &request("first", "first"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &books.chart_id,
            },
            label: "Option A",
            items: &[
                PlannedItem {
                    procedure_code_id: CODE,
                    phase: 1,
                    target: Some(AnatomicalTargetInput {
                        numbering_system: Some("universal"),
                        tooth: Some("30"),
                        surfaces: Some("MOD"),
                        region_kind: None,
                        region: None,
                    }),
                    material: None,
                    alloy: None,
                },
                PlannedItem {
                    phase: 2,
                    ..metal_item(
                        Some(Material::PorcelainFusedToMetal),
                        Some(AlloyGrade::HighNoble),
                    )
                },
                region_item("arch", Some("upper")),
            ],
        },
    )
    .unwrap()
    .version_id;
    let plan_id: String = books
        .db
        .conn()
        .query_row("SELECT id FROM treatment_plan", [], |row| row.get(0))
        .unwrap();
    assert_stored_plan_matches_replay(&books, &plan_id, "saving the first version");
    let second = save(
        &books,
        "second",
        PlanTarget::ExistingPlan { plan_id: &plan_id },
        "Option B",
        CODE,
    );
    assert_stored_plan_matches_replay(&books, &plan_id, "saving a second version");
    let first_items = items_of(&books, &first);
    let refused = accept(&books, "accept-first", &first_items[1]);
    assert!(matches!(
        refusal(refused),
        ClinicalError::PlanVersionSuperseded
    ));
    assert_stored_plan_matches_replay(
        &books,
        &plan_id,
        "refusing an item on the superseded version",
    );
    accept(&books, "accept-second", &items_of(&books, &second)[0]).unwrap();
    assert_stored_plan_matches_replay(&books, &plan_id, "accepting an item of the current version");
    let stored = plans::stored_plan(&books.db, &READER, &plan_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.versions.len(), 2);
    assert_eq!(stored.versions[0].items.len(), 3);
    assert_eq!(stored.versions[0].status, "superseded");
    assert_eq!(stored.versions[0].items[1].status, "proposed");
    assert_eq!(stored.versions[0].items[1].acceptances.len(), 0);
    assert_eq!(stored.versions[1].status, "current");
    assert_eq!(stored.versions[1].items[0].status, "accepted");
    assert_eq!(stored.versions[1].items[0].acceptances.len(), 1);
    assert_ne!(stored.last_event_id, stored.versions[1].last_event_id);
}

#[test]
fn a_plan_item_target_is_stored_and_reproduced_by_replay() {
    let books = books();
    let version_id = plans::save_plan_version(
        &books.db,
        &request("plan", "plan"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &books.chart_id,
            },
            label: "Option A",
            items: &[
                PlannedItem {
                    procedure_code_id: CODE,
                    phase: 1,
                    target: Some(AnatomicalTargetInput {
                        numbering_system: Some("universal"),
                        tooth: Some("30"),
                        surfaces: Some("MOD"),
                        region_kind: None,
                        region: None,
                    }),
                    material: None,
                    alloy: None,
                },
                PlannedItem {
                    procedure_code_id: CODE,
                    phase: 2,
                    target: None,
                    material: None,
                    alloy: None,
                },
            ],
        },
    )
    .unwrap()
    .version_id;
    let plan_id: String = books
        .db
        .conn()
        .query_row("SELECT id FROM treatment_plan", [], |row| row.get(0))
        .unwrap();
    let stored = plans::stored_plan(&books.db, &READER, &plan_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        stored,
        plans::replay_plan(&books.db, &READER, &plan_id)
            .unwrap()
            .unwrap()
    );
    let items = &stored.versions[0].items;
    let targeted = items.iter().find(|item| item.phase == 1).unwrap();
    let untargeted = items.iter().find(|item| item.phase == 2).unwrap();
    assert_eq!(
        targeted.targets,
        [TargetProjection {
            numbering_system: Some("universal".to_string()),
            tooth: Some("30".to_string()),
            surfaces: Some("MOD".to_string()),
            region_kind: None,
            region: None,
            last_event_id: targeted.last_event_id.clone(),
        }]
    );
    assert!(untargeted.targets.is_empty());
    assert_eq!(
        count(
            &books.db,
            &format!(
                "SELECT COUNT(*) FROM anatomical_target WHERE plan_item_id IN \
                 (SELECT id FROM treatment_plan_item WHERE version_id = '{version_id}')"
            )
        ),
        1
    );
}

#[test]
fn accepting_an_accepted_plan_item_again_is_refused() {
    let books = books();
    let plan_item_id = planned_item(&books);
    accept(&books, "accept", &plan_item_id).unwrap();
    let outcome = accept(&books, "accept-again", &plan_item_id);
    assert!(matches!(
        refusal(outcome),
        ClinicalError::PlanItemNotAcceptable
    ));
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM treatment_plan_item_acceptance"
        ),
        1
    );
}

#[test]
fn accepting_an_unknown_plan_item_is_refused() {
    let books = books();
    let outcome = accept(&books, "accept", "missing");
    assert!(matches!(refusal(outcome), ClinicalError::UnknownPlanItem));
}

#[test]
fn accepting_with_the_same_key_twice_records_one_acceptance() {
    let books = books();
    let plan_item_id = planned_item(&books);
    accept(&books, "accept", &plan_item_id).unwrap();
    accept(&books, "accept", &plan_item_id).unwrap();
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM treatment_plan_item_acceptance"
        ),
        1
    );
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM chart_event WHERE type = 'item_accepted'"
        ),
        1
    );
}

#[test]
fn accepting_a_plan_item_writes_one_success_audit_naming_the_patient() {
    let books = books();
    let plan_item_id = planned_item(&books);
    accept(&books, "accept", &plan_item_id).unwrap();
    let (target_table, target_id, patient_id): (String, String, String) = books
        .db
        .conn()
        .query_row(
            "SELECT target_table, target_id, patient_id FROM audit_event \
             WHERE action = 'accept_plan_item' AND outcome = 'success'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(target_table, "treatment_plan_item");
    assert_eq!(target_id, plan_item_id);
    assert_eq!(patient_id, books.patient_id);
}

fn set_referred(
    books: &Books,
    key: &str,
    plan_item_id: &str,
    referred: bool,
) -> Result<String, CommandError> {
    plans::set_plan_item_referred(&books.db, &request(key, key), plan_item_id, referred)
}

fn stored_referred(books: &Books, plan_item_id: &str) -> bool {
    books
        .db
        .conn()
        .query_row(
            "SELECT referred FROM treatment_plan_item WHERE id = ?1",
            [plan_item_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn only_plan_id(books: &Books) -> String {
    books
        .db
        .conn()
        .query_row("SELECT id FROM treatment_plan", [], |row| row.get(0))
        .unwrap()
}

#[test]
fn a_new_plan_item_is_not_referred() {
    let books = books();
    let plan_item_id = planned_item(&books);
    assert!(!stored_referred(&books, &plan_item_id));
}

#[test]
fn setting_referred_marks_the_plan_item_and_clearing_it_unmarks_it() {
    let books = books();
    let plan_item_id = planned_item(&books);
    set_referred(&books, "refer", &plan_item_id, true).unwrap();
    assert!(stored_referred(&books, &plan_item_id));
    set_referred(&books, "unrefer", &plan_item_id, false).unwrap();
    assert!(!stored_referred(&books, &plan_item_id));
}

#[test]
fn referring_a_plan_item_leaves_its_lifecycle_state_alone() {
    let books = books();
    let plan_item_id = planned_item(&books);
    set_referred(&books, "refer", &plan_item_id, true).unwrap();
    accept(&books, "accept", &plan_item_id).unwrap();
    set_referred(&books, "refer-again", &plan_item_id, true).unwrap();
    let status: String = books
        .db
        .conn()
        .query_row(
            "SELECT status FROM treatment_plan_item WHERE id = ?1",
            [&plan_item_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(status, "accepted");
    assert!(stored_referred(&books, &plan_item_id));
}

#[test]
fn referring_a_plan_item_with_a_live_procedure_is_refused_and_writes_nothing() {
    let books = books();
    let plan_item_id = planned_item(&books);
    complete_for(&books, "complete", &books.chart_id, Some(&plan_item_id)).unwrap();
    let events_before = count(&books.db, "SELECT COUNT(*) FROM chart_event");
    let outcome = set_referred(&books, "refer", &plan_item_id, true);
    assert!(matches!(
        refusal(outcome),
        ClinicalError::PlanItemAlreadyCompleted
    ));
    assert!(!stored_referred(&books, &plan_item_id));
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM chart_event"),
        events_before
    );
    assert_eq!(failed_audits(&books, "set_plan_item_referred"), 1);
}

#[test]
fn referring_an_unknown_plan_item_is_refused() {
    let books = books();
    let outcome = set_referred(&books, "refer", "missing", true);
    assert!(matches!(refusal(outcome), ClinicalError::UnknownPlanItem));
}

#[test]
fn referring_a_plan_item_writes_one_event_and_one_success_audit_naming_the_patient() {
    let books = books();
    let plan_item_id = planned_item(&books);
    set_referred(&books, "refer", &plan_item_id, true).unwrap();
    set_referred(&books, "refer", &plan_item_id, true).unwrap();
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM chart_event WHERE type = 'item_referred_set'"
        ),
        1
    );
    let (target_table, target_id, patient_id): (String, String, String) = books
        .db
        .conn()
        .query_row(
            "SELECT target_table, target_id, patient_id FROM audit_event \
             WHERE action = 'set_plan_item_referred' AND outcome = 'success'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(target_table, "treatment_plan_item");
    assert_eq!(target_id, plan_item_id);
    assert_eq!(patient_id, books.patient_id);
}

#[test]
fn the_referred_flag_survives_a_replay_of_the_plan_events() {
    let books = books();
    let plan_item_id = planned_item(&books);
    let plan_id = only_plan_id(&books);
    set_referred(&books, "refer", &plan_item_id, true).unwrap();
    assert_stored_plan_matches_replay(&books, &plan_id, "referring");
    let stored = plans::stored_plan(&books.db, &READER, &plan_id)
        .unwrap()
        .unwrap();
    assert!(stored.versions[0].items[0].referred);
    set_referred(&books, "unrefer", &plan_item_id, false).unwrap();
    assert_stored_plan_matches_replay(&books, &plan_id, "clearing");
}

#[test]
fn a_referred_plan_item_stays_referred_when_a_later_entry_carries_it_to_a_new_version() {
    let books = books();
    let plan_item_id = planned_item(&books);
    set_referred(&books, "refer", &plan_item_id, true).unwrap();
    plans::add_chart_plan_items(
        &books.db,
        &request("more", "more"),
        &books.chart_id,
        "Option B",
        &one_item(CODE),
    )
    .unwrap();
    assert!(stored_referred(&books, &plan_item_id));
    assert_stored_plan_matches_replay(&books, &only_plan_id(&books), "carrying");
}

#[test]
fn saving_a_plan_version_on_an_imported_chart_is_refused() {
    let books = books();
    let imported = imported_chart(&books);
    let outcome = try_save(
        &books,
        "plan",
        PlanTarget::NewPlan {
            chart_id: &imported,
        },
        "Option A",
        CODE,
    );
    assert!(matches!(
        refusal(outcome),
        ClinicalError::ImportedChartIsReadOnly
    ));
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM treatment_plan"), 0);
}

#[test]
fn saving_a_plan_version_with_an_unknown_code_writes_nothing() {
    let books = books();
    let other_db = prakari_db();
    prakari_fixture_for_practice(&other_db, OTHER_PRACTICE);
    execute(
        &other_db,
        "INSERT INTO procedurecode (id, practice_id, code) VALUES (?1, ?2, 'T0010')",
        [OTHER_PRACTICE_CODE, OTHER_PRACTICE],
    );
    let outcome = try_save(
        &books,
        "plan",
        PlanTarget::NewPlan {
            chart_id: &books.chart_id,
        },
        "Option A",
        OTHER_PRACTICE_CODE,
    );
    assert!(matches!(
        refusal(outcome),
        ClinicalError::UnknownReference(Reference::ProcedureCode)
    ));
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM treatment_plan"), 0);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM chart_event"), 0);
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM command WHERE operation = 'save_plan_version'"
        ),
        0
    );
}

const ARCH_REGIONS: [&str; 2] = ["upper", "lower"];
const QUADRANT_REGIONS: [&str; 4] = ["upper_right", "upper_left", "lower_left", "lower_right"];
const SEXTANT_REGIONS: [&str; 6] = [
    "upper_right",
    "upper_anterior",
    "upper_left",
    "lower_left",
    "lower_anterior",
    "lower_right",
];

fn region_item<'a>(kind: &'a str, region: Option<&'a str>) -> PlannedItem<'a> {
    PlannedItem {
        procedure_code_id: CODE,
        phase: 1,
        target: Some(AnatomicalTargetInput {
            numbering_system: Some("universal"),
            tooth: None,
            surfaces: None,
            region_kind: Some(kind),
            region,
        }),
        material: None,
        alloy: None,
    }
}

fn save_items(books: &Books, key: &str, items: &[PlannedItem]) -> Result<String, CommandError> {
    plans::save_plan_version(
        &books.db,
        &request(key, key),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &books.chart_id,
            },
            label: "Option A",
            items,
        },
    )
    .map(|saved| saved.version_id)
}

fn plan_rows(books: &Books) -> Vec<i64> {
    [
        "chart_event",
        "treatment_plan",
        "treatment_plan_version",
        "treatment_plan_item",
        "anatomical_target",
    ]
    .iter()
    .map(|table| count(&books.db, &format!("SELECT COUNT(*) FROM {table}")))
    .collect()
}

#[test]
fn every_listed_region_is_stored_for_a_plan_item_of_its_kind() {
    let books = books();
    let kinds: [(&str, &[&str]); 3] = [
        ("arch", &ARCH_REGIONS),
        ("quadrant", &QUADRANT_REGIONS),
        ("sextant", &SEXTANT_REGIONS),
    ];
    let mut expected = Vec::new();
    for (kind, regions) in kinds {
        for region in regions {
            let key = format!("{kind}-{region}");
            save_items(&books, &key, &[region_item(kind, Some(region))]).unwrap();
            expected.push((kind.to_string(), region.to_string()));
        }
    }
    let mut stmt = books
        .db
        .conn()
        .prepare("SELECT region_kind, region FROM anatomical_target WHERE plan_item_id IS NOT NULL ORDER BY id")
        .unwrap();
    let stored: Vec<(String, String)> = stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(stored, expected);
}

#[test]
fn a_plan_item_with_a_region_outside_the_list_is_refused_because_a_malformed_region_must_never_reach_a_claim()
 {
    let books = books();
    let malformed: [(&str, Option<&str>); 8] = [
        ("quadrant", Some("UR")),
        ("quadrant", Some("upper-right")),
        ("quadrant", Some("upper_anterior")),
        ("quadrant", None),
        ("sextant", Some("upper_middle")),
        ("sextant", Some("1")),
        ("arch", Some("both")),
        ("arch", Some("upper_right")),
    ];
    let before = plan_rows(&books);
    for (kind, region) in malformed {
        let outcome = save_items(
            &books,
            "refused",
            &[
                region_item("arch", Some("upper")),
                region_item(kind, region),
            ],
        );
        assert!(
            matches!(
                outcome,
                Err(CommandError::Clinical(ClinicalError::InvalidRegion))
            ),
            "{kind} {region:?}: {outcome:?}"
        );
        assert_eq!(plan_rows(&books), before, "{kind} {region:?}");
    }
}

fn metal_item(material: Option<Material>, alloy: Option<AlloyGrade>) -> PlannedItem<'static> {
    PlannedItem {
        procedure_code_id: CODE,
        phase: 1,
        target: None,
        material,
        alloy,
    }
}

#[test]
fn an_alloy_grade_on_a_material_that_is_not_metal_bearing_is_refused_and_writes_nothing() {
    let books = books();
    let before = plan_rows(&books);
    let without_metal = Material::ALL
        .into_iter()
        .filter(|material| !material.takes_alloy())
        .map(Some)
        .chain([None]);
    for material in without_metal {
        for alloy in AlloyGrade::ALL {
            let outcome = save_items(
                &books,
                "refused",
                &[
                    metal_item(Some(Material::Gold), Some(alloy)),
                    metal_item(material, Some(alloy)),
                ],
            );
            assert!(
                matches!(
                    outcome,
                    Err(CommandError::Clinical(ClinicalError::AlloyNotAllowed))
                ),
                "{material:?} {alloy:?}: {outcome:?}"
            );
            assert_eq!(plan_rows(&books), before, "{material:?} {alloy:?}");
        }
    }
}

#[test]
fn material_and_alloy_on_a_plan_item_are_stored_and_reproduced_by_replay() {
    let books = books();
    save_items(
        &books,
        "pfm",
        &[
            metal_item(
                Some(Material::PorcelainFusedToMetal),
                Some(AlloyGrade::HighNoble),
            ),
            metal_item(Some(Material::Composite), None),
            metal_item(None, None),
        ],
    )
    .unwrap();
    let plan_id: String = books
        .db
        .conn()
        .query_row("SELECT id FROM treatment_plan", [], |row| row.get(0))
        .unwrap();
    let stored = plans::stored_plan(&books.db, &READER, &plan_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        stored,
        plans::replay_plan(&books.db, &READER, &plan_id)
            .unwrap()
            .unwrap()
    );
    let mut pairs: Vec<(Option<&str>, Option<&str>)> = stored.versions[0]
        .items
        .iter()
        .map(|item| (item.material.as_deref(), item.alloy.as_deref()))
        .collect();
    pairs.sort();
    assert_eq!(
        pairs,
        [
            (None, None),
            (Some("composite"), None),
            (Some("porcelain_fused_to_metal"), Some("high_noble")),
        ]
    );
}

#[test]
fn the_plan_item_table_refuses_an_alloy_without_a_metal_material_for_every_writer() {
    let books = books();
    let version_id = first_version(&books, &books.chart_id);
    let item_id = item_of(&books, &version_id);
    let set = |material: Option<&str>, alloy: Option<&str>| {
        books.db.conn().execute(
            "UPDATE treatment_plan_item SET material = ?1, alloy = ?2 WHERE id = ?3",
            rusqlite::params![material, alloy, item_id],
        )
    };
    assert!(set(Some("composite"), Some("high_noble")).is_err());
    assert!(set(Some("porcelain_ceramic"), Some("base")).is_err());
    assert!(set(Some("unknown"), Some("noble")).is_err());
    assert!(set(None, Some("noble")).is_err());
    assert!(set(Some("gold"), Some("platinum")).is_err());
    assert!(set(Some("plastic"), None).is_err());
    assert!(set(Some("gold"), Some("base")).is_ok());
    assert!(set(Some("porcelain_fused_to_metal"), Some("high_noble")).is_ok());
    assert!(set(Some("composite"), None).is_ok());
}

fn pfm_high_noble_item(books: &Books) -> String {
    let version_id = save_items(
        books,
        "pfm-plan",
        &[metal_item(
            Some(Material::PorcelainFusedToMetal),
            Some(AlloyGrade::HighNoble),
        )],
    )
    .unwrap();
    item_of(books, &version_id)
}

fn complete_with(
    books: &Books,
    key: &str,
    plan_item_id: Option<&str>,
    material: Option<Material>,
    alloy: Option<AlloyGrade>,
) -> Result<String, CommandError> {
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
            plan_item_id,
            material,
            alloy,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .map(|completion| completion.procedure_id)
}

#[test]
fn completing_a_plan_item_carries_its_material_and_alloy_onto_the_procedure_and_replay_agrees() {
    let books = books();
    let plan_item_id = pfm_high_noble_item(&books);
    let procedure_id = complete_with(&books, "complete", Some(&plan_item_id), None, None).unwrap();
    let stored = clinical::stored_procedure(&books.db, &READER, &procedure_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.material.as_deref(), Some("porcelain_fused_to_metal"));
    assert_eq!(stored.alloy.as_deref(), Some("high_noble"));
    assert_eq!(
        clinical::replay_procedure(&books.db, &READER, &procedure_id).unwrap(),
        Some(stored)
    );
}

#[test]
fn completing_a_plan_item_with_a_material_or_alloy_of_its_own_is_refused_and_writes_nothing() {
    let books = books();
    let plan_item_id = pfm_high_noble_item(&books);
    let before = count(&books.db, "SELECT COUNT(*) FROM chart_event");
    for (material, alloy) in [
        (Some(Material::Gold), None),
        (
            Some(Material::PorcelainFusedToMetal),
            Some(AlloyGrade::HighNoble),
        ),
        (None, Some(AlloyGrade::Base)),
    ] {
        let outcome = complete_with(&books, "complete", Some(&plan_item_id), material, alloy);
        assert!(
            matches!(refusal(outcome), ClinicalError::MaterialComesFromPlanItem),
            "{material:?} {alloy:?}"
        );
    }
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM procedure"), 0);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM chart_event"), before);
}

#[test]
fn completing_a_plan_item_that_already_has_a_live_procedure_is_refused_and_writes_nothing() {
    let books = books();
    let plan_item_id = planned_item(&books);
    let first = complete_for(&books, "complete", &books.chart_id, Some(&plan_item_id)).unwrap();
    let outcome = complete_for(
        &books,
        "complete-again",
        &books.chart_id,
        Some(&plan_item_id),
    );
    assert!(matches!(
        refusal(outcome),
        ClinicalError::PlanItemAlreadyCompleted
    ));
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM procedure"), 1);
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM procedure_plan_item"),
        1
    );
    let linked: String = books
        .db
        .conn()
        .query_row(
            "SELECT plan_item_id FROM procedure_plan_item WHERE procedure_id = ?1",
            [&first],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(linked, plan_item_id);
    assert_eq!(failed_audits(&books, "complete_procedure"), 1);
}

#[test]
fn completing_a_plan_item_again_is_allowed_after_its_procedure_is_entered_in_error() {
    let books = books();
    let plan_item_id = planned_item(&books);
    let first = complete_for(&books, "complete", &books.chart_id, Some(&plan_item_id)).unwrap();
    clinical_corrections::enter_in_error(
        &books.db,
        &request("error", "error"),
        ClinicalStream::Procedure(&first),
        "wrong tooth",
    )
    .unwrap();
    let second = complete_for(
        &books,
        "complete-again",
        &books.chart_id,
        Some(&plan_item_id),
    )
    .unwrap();
    assert_ne!(first, second);
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM procedure_plan_item"),
        1
    );
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM procedure_plan_item link \
             JOIN procedure ON procedure.id = link.procedure_id \
             WHERE procedure.status <> 'entered_in_error'"
        ),
        1
    );
}

#[test]
fn accepting_an_item_on_a_superseded_plan_version_is_refused_and_writes_nothing() {
    let books = books();
    let first = first_version(&books, &books.chart_id);
    let plan_id: String = books
        .db
        .conn()
        .query_row("SELECT id FROM treatment_plan", [], |row| row.get(0))
        .unwrap();
    let second = save(
        &books,
        "second",
        PlanTarget::ExistingPlan { plan_id: &plan_id },
        "Option B",
        CODE,
    );
    let outcome = accept(&books, "accept-old", &item_of(&books, &first));
    assert!(matches!(
        refusal(outcome),
        ClinicalError::PlanVersionSuperseded
    ));
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM treatment_plan_item_acceptance"
        ),
        0
    );
    let old_status: String = books
        .db
        .conn()
        .query_row(
            "SELECT status FROM treatment_plan_item WHERE id = ?1",
            [item_of(&books, &first)],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(old_status, "proposed");
    accept(&books, "accept-current", &item_of(&books, &second)).unwrap();
    let statuses: Vec<(i64, String)> = {
        let mut statement = books
            .db
            .conn()
            .prepare(
                "SELECT version_number, status FROM treatment_plan_version ORDER BY version_number",
            )
            .unwrap();
        statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    assert_eq!(
        statuses,
        vec![(1, "superseded".to_string()), (2, "current".to_string()),]
    );
    assert_eq!(failed_audits(&books, "accept_plan_item"), 1);
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM treatment_plan_item_acceptance"
        ),
        1
    );
}

#[test]
fn a_plan_item_cannot_be_stored_as_removed_or_done() {
    let books = books();
    let item = planned_item(&books);
    for status in ["removed", "done"] {
        let outcome = books.db.conn().execute(
            "UPDATE treatment_plan_item SET status = ?1 WHERE id = ?2",
            rusqlite::params![status, item],
        );
        assert!(outcome.is_err(), "{status}");
    }
}

#[test]
fn a_plan_keeps_one_current_version_and_rejects_any_other_status() {
    let books = books();
    let first = first_version(&books, &books.chart_id);
    let plan_id: String = books
        .db
        .conn()
        .query_row("SELECT id FROM treatment_plan", [], |row| row.get(0))
        .unwrap();
    save(
        &books,
        "second",
        PlanTarget::ExistingPlan { plan_id: &plan_id },
        "Option B",
        CODE,
    );
    let second_current = books.db.conn().execute(
        "UPDATE treatment_plan_version SET status = 'current' WHERE id = ?1",
        [&first],
    );
    assert!(second_current.is_err());
    for status in ["proposed", "accepted", "declined"] {
        let outcome = books.db.conn().execute(
            "UPDATE treatment_plan_version SET status = ?1 WHERE id = ?2",
            rusqlite::params![status, first],
        );
        assert!(outcome.is_err(), "{status}");
    }
}

#[test]
fn a_second_live_procedure_link_for_one_plan_item_is_refused_until_the_first_is_entered_in_error() {
    let books = books();
    let plan_item_id = planned_item(&books);
    let first = complete_for(&books, "complete", &books.chart_id, Some(&plan_item_id)).unwrap();
    let other = complete_for(&books, "other", &books.chart_id, None).unwrap();
    let event_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT last_event_id FROM procedure WHERE id = ?1",
            [&other],
            |row| row.get(0),
        )
        .unwrap();
    let refused = books.db.conn().execute(
        "INSERT INTO procedure_plan_item (procedure_id, plan_item_id, last_event_id) \
         VALUES (?1, ?2, ?3)",
        rusqlite::params![other, plan_item_id, event_id],
    );
    assert!(refused.is_err());
    clinical_corrections::enter_in_error(
        &books.db,
        &request("error", "error"),
        ClinicalStream::Procedure(&first),
        "wrong tooth",
    )
    .unwrap();
    books
        .db
        .conn()
        .execute(
            "INSERT INTO procedure_plan_item (procedure_id, plan_item_id, last_event_id) \
             VALUES (?1, ?2, ?3)",
            rusqlite::params![other, plan_item_id, event_id],
        )
        .unwrap();
}

struct PlanItemStep {
    state: PlanItemState,
    event: PlanItemEvent,
    version_current: bool,
    live_procedure_linked: bool,
    next: Result<PlanItemState, PlanRefusal>,
}

const PLAN_ITEM_TABLE: [PlanItemStep; 36] = [
    PlanItemStep {
        state: PlanItemState::Proposed,
        event: PlanItemEvent::Accept,
        version_current: true,
        live_procedure_linked: false,
        next: Ok(PlanItemState::Accepted),
    },
    PlanItemStep {
        state: PlanItemState::Proposed,
        event: PlanItemEvent::Accept,
        version_current: true,
        live_procedure_linked: true,
        next: Err(PlanRefusal::ItemAlreadyCompleted),
    },
    PlanItemStep {
        state: PlanItemState::Proposed,
        event: PlanItemEvent::Accept,
        version_current: false,
        live_procedure_linked: false,
        next: Err(PlanRefusal::VersionSuperseded),
    },
    PlanItemStep {
        state: PlanItemState::Proposed,
        event: PlanItemEvent::Accept,
        version_current: false,
        live_procedure_linked: true,
        next: Err(PlanRefusal::VersionSuperseded),
    },
    PlanItemStep {
        state: PlanItemState::Proposed,
        event: PlanItemEvent::Decline,
        version_current: true,
        live_procedure_linked: false,
        next: Ok(PlanItemState::Declined),
    },
    PlanItemStep {
        state: PlanItemState::Proposed,
        event: PlanItemEvent::Decline,
        version_current: true,
        live_procedure_linked: true,
        next: Err(PlanRefusal::ItemAlreadyCompleted),
    },
    PlanItemStep {
        state: PlanItemState::Proposed,
        event: PlanItemEvent::Decline,
        version_current: false,
        live_procedure_linked: false,
        next: Err(PlanRefusal::VersionSuperseded),
    },
    PlanItemStep {
        state: PlanItemState::Proposed,
        event: PlanItemEvent::Decline,
        version_current: false,
        live_procedure_linked: true,
        next: Err(PlanRefusal::VersionSuperseded),
    },
    PlanItemStep {
        state: PlanItemState::Proposed,
        event: PlanItemEvent::Complete,
        version_current: true,
        live_procedure_linked: false,
        next: Ok(PlanItemState::Proposed),
    },
    PlanItemStep {
        state: PlanItemState::Proposed,
        event: PlanItemEvent::Complete,
        version_current: true,
        live_procedure_linked: true,
        next: Err(PlanRefusal::ItemAlreadyCompleted),
    },
    PlanItemStep {
        state: PlanItemState::Proposed,
        event: PlanItemEvent::Complete,
        version_current: false,
        live_procedure_linked: false,
        next: Ok(PlanItemState::Proposed),
    },
    PlanItemStep {
        state: PlanItemState::Proposed,
        event: PlanItemEvent::Complete,
        version_current: false,
        live_procedure_linked: true,
        next: Err(PlanRefusal::ItemAlreadyCompleted),
    },
    PlanItemStep {
        state: PlanItemState::Accepted,
        event: PlanItemEvent::Accept,
        version_current: true,
        live_procedure_linked: false,
        next: Err(PlanRefusal::ItemNotAcceptable),
    },
    PlanItemStep {
        state: PlanItemState::Accepted,
        event: PlanItemEvent::Accept,
        version_current: true,
        live_procedure_linked: true,
        next: Err(PlanRefusal::ItemAlreadyCompleted),
    },
    PlanItemStep {
        state: PlanItemState::Accepted,
        event: PlanItemEvent::Accept,
        version_current: false,
        live_procedure_linked: false,
        next: Err(PlanRefusal::VersionSuperseded),
    },
    PlanItemStep {
        state: PlanItemState::Accepted,
        event: PlanItemEvent::Accept,
        version_current: false,
        live_procedure_linked: true,
        next: Err(PlanRefusal::VersionSuperseded),
    },
    PlanItemStep {
        state: PlanItemState::Accepted,
        event: PlanItemEvent::Decline,
        version_current: true,
        live_procedure_linked: false,
        next: Ok(PlanItemState::Declined),
    },
    PlanItemStep {
        state: PlanItemState::Accepted,
        event: PlanItemEvent::Decline,
        version_current: true,
        live_procedure_linked: true,
        next: Err(PlanRefusal::ItemAlreadyCompleted),
    },
    PlanItemStep {
        state: PlanItemState::Accepted,
        event: PlanItemEvent::Decline,
        version_current: false,
        live_procedure_linked: false,
        next: Err(PlanRefusal::VersionSuperseded),
    },
    PlanItemStep {
        state: PlanItemState::Accepted,
        event: PlanItemEvent::Decline,
        version_current: false,
        live_procedure_linked: true,
        next: Err(PlanRefusal::VersionSuperseded),
    },
    PlanItemStep {
        state: PlanItemState::Accepted,
        event: PlanItemEvent::Complete,
        version_current: true,
        live_procedure_linked: false,
        next: Ok(PlanItemState::Accepted),
    },
    PlanItemStep {
        state: PlanItemState::Accepted,
        event: PlanItemEvent::Complete,
        version_current: true,
        live_procedure_linked: true,
        next: Err(PlanRefusal::ItemAlreadyCompleted),
    },
    PlanItemStep {
        state: PlanItemState::Accepted,
        event: PlanItemEvent::Complete,
        version_current: false,
        live_procedure_linked: false,
        next: Ok(PlanItemState::Accepted),
    },
    PlanItemStep {
        state: PlanItemState::Accepted,
        event: PlanItemEvent::Complete,
        version_current: false,
        live_procedure_linked: true,
        next: Err(PlanRefusal::ItemAlreadyCompleted),
    },
    PlanItemStep {
        state: PlanItemState::Declined,
        event: PlanItemEvent::Accept,
        version_current: true,
        live_procedure_linked: false,
        next: Ok(PlanItemState::Accepted),
    },
    PlanItemStep {
        state: PlanItemState::Declined,
        event: PlanItemEvent::Accept,
        version_current: true,
        live_procedure_linked: true,
        next: Err(PlanRefusal::ItemAlreadyCompleted),
    },
    PlanItemStep {
        state: PlanItemState::Declined,
        event: PlanItemEvent::Accept,
        version_current: false,
        live_procedure_linked: false,
        next: Err(PlanRefusal::VersionSuperseded),
    },
    PlanItemStep {
        state: PlanItemState::Declined,
        event: PlanItemEvent::Accept,
        version_current: false,
        live_procedure_linked: true,
        next: Err(PlanRefusal::VersionSuperseded),
    },
    PlanItemStep {
        state: PlanItemState::Declined,
        event: PlanItemEvent::Decline,
        version_current: true,
        live_procedure_linked: false,
        next: Err(PlanRefusal::ItemNotDeclinable),
    },
    PlanItemStep {
        state: PlanItemState::Declined,
        event: PlanItemEvent::Decline,
        version_current: true,
        live_procedure_linked: true,
        next: Err(PlanRefusal::ItemAlreadyCompleted),
    },
    PlanItemStep {
        state: PlanItemState::Declined,
        event: PlanItemEvent::Decline,
        version_current: false,
        live_procedure_linked: false,
        next: Err(PlanRefusal::VersionSuperseded),
    },
    PlanItemStep {
        state: PlanItemState::Declined,
        event: PlanItemEvent::Decline,
        version_current: false,
        live_procedure_linked: true,
        next: Err(PlanRefusal::VersionSuperseded),
    },
    PlanItemStep {
        state: PlanItemState::Declined,
        event: PlanItemEvent::Complete,
        version_current: true,
        live_procedure_linked: false,
        next: Ok(PlanItemState::Declined),
    },
    PlanItemStep {
        state: PlanItemState::Declined,
        event: PlanItemEvent::Complete,
        version_current: true,
        live_procedure_linked: true,
        next: Err(PlanRefusal::ItemAlreadyCompleted),
    },
    PlanItemStep {
        state: PlanItemState::Declined,
        event: PlanItemEvent::Complete,
        version_current: false,
        live_procedure_linked: false,
        next: Ok(PlanItemState::Declined),
    },
    PlanItemStep {
        state: PlanItemState::Declined,
        event: PlanItemEvent::Complete,
        version_current: false,
        live_procedure_linked: true,
        next: Err(PlanRefusal::ItemAlreadyCompleted),
    },
];

#[test]
fn every_plan_item_state_and_event_follows_the_transition_table() {
    assert_eq!(
        PLAN_ITEM_TABLE.len(),
        PlanItemState::ALL.len() * PlanItemEvent::ALL.len() * 2 * 2
    );
    for state in PlanItemState::ALL {
        for event in PlanItemEvent::ALL {
            for version_current in [false, true] {
                for live_procedure_linked in [false, true] {
                    let rows: Vec<&PlanItemStep> = PLAN_ITEM_TABLE
                        .iter()
                        .filter(|row| {
                            row.state == state
                                && row.event == event
                                && row.version_current == version_current
                                && row.live_procedure_linked == live_procedure_linked
                        })
                        .collect();
                    assert_eq!(
                        rows.len(),
                        1,
                        "{state:?} {event:?} {version_current} {live_procedure_linked}"
                    );
                    let ctx = PlanItemContext {
                        version_current,
                        live_procedure_linked,
                    };
                    assert_eq!(
                        transition(state, event, &ctx),
                        rows[0].next,
                        "{state:?} {event:?} {ctx:?}"
                    );
                }
            }
        }
    }
}

struct ReferralActions {
    state: PlanItemState,
    version_current: bool,
    live_procedure_linked: bool,
    referred: bool,
    actions: &'static [&'static str],
}

const REFERRAL_ACTIONS: [ReferralActions; 24] = [
    ReferralActions {
        state: PlanItemState::Proposed,
        version_current: true,
        live_procedure_linked: false,
        referred: false,
        actions: &["accept", "decline", "complete", "refer"],
    },
    ReferralActions {
        state: PlanItemState::Proposed,
        version_current: true,
        live_procedure_linked: false,
        referred: true,
        actions: &["accept", "decline", "complete", "unrefer"],
    },
    ReferralActions {
        state: PlanItemState::Proposed,
        version_current: true,
        live_procedure_linked: true,
        referred: false,
        actions: &[],
    },
    ReferralActions {
        state: PlanItemState::Proposed,
        version_current: true,
        live_procedure_linked: true,
        referred: true,
        actions: &[],
    },
    ReferralActions {
        state: PlanItemState::Proposed,
        version_current: false,
        live_procedure_linked: false,
        referred: false,
        actions: &["complete", "refer"],
    },
    ReferralActions {
        state: PlanItemState::Proposed,
        version_current: false,
        live_procedure_linked: false,
        referred: true,
        actions: &["complete", "unrefer"],
    },
    ReferralActions {
        state: PlanItemState::Proposed,
        version_current: false,
        live_procedure_linked: true,
        referred: false,
        actions: &[],
    },
    ReferralActions {
        state: PlanItemState::Proposed,
        version_current: false,
        live_procedure_linked: true,
        referred: true,
        actions: &[],
    },
    ReferralActions {
        state: PlanItemState::Accepted,
        version_current: true,
        live_procedure_linked: false,
        referred: false,
        actions: &["decline", "complete", "refer"],
    },
    ReferralActions {
        state: PlanItemState::Accepted,
        version_current: true,
        live_procedure_linked: false,
        referred: true,
        actions: &["decline", "complete", "unrefer"],
    },
    ReferralActions {
        state: PlanItemState::Accepted,
        version_current: true,
        live_procedure_linked: true,
        referred: false,
        actions: &[],
    },
    ReferralActions {
        state: PlanItemState::Accepted,
        version_current: true,
        live_procedure_linked: true,
        referred: true,
        actions: &[],
    },
    ReferralActions {
        state: PlanItemState::Accepted,
        version_current: false,
        live_procedure_linked: false,
        referred: false,
        actions: &["complete", "refer"],
    },
    ReferralActions {
        state: PlanItemState::Accepted,
        version_current: false,
        live_procedure_linked: false,
        referred: true,
        actions: &["complete", "unrefer"],
    },
    ReferralActions {
        state: PlanItemState::Accepted,
        version_current: false,
        live_procedure_linked: true,
        referred: false,
        actions: &[],
    },
    ReferralActions {
        state: PlanItemState::Accepted,
        version_current: false,
        live_procedure_linked: true,
        referred: true,
        actions: &[],
    },
    ReferralActions {
        state: PlanItemState::Declined,
        version_current: true,
        live_procedure_linked: false,
        referred: false,
        actions: &["accept", "complete", "refer"],
    },
    ReferralActions {
        state: PlanItemState::Declined,
        version_current: true,
        live_procedure_linked: false,
        referred: true,
        actions: &["accept", "complete", "unrefer"],
    },
    ReferralActions {
        state: PlanItemState::Declined,
        version_current: true,
        live_procedure_linked: true,
        referred: false,
        actions: &[],
    },
    ReferralActions {
        state: PlanItemState::Declined,
        version_current: true,
        live_procedure_linked: true,
        referred: true,
        actions: &[],
    },
    ReferralActions {
        state: PlanItemState::Declined,
        version_current: false,
        live_procedure_linked: false,
        referred: false,
        actions: &["complete", "refer"],
    },
    ReferralActions {
        state: PlanItemState::Declined,
        version_current: false,
        live_procedure_linked: false,
        referred: true,
        actions: &["complete", "unrefer"],
    },
    ReferralActions {
        state: PlanItemState::Declined,
        version_current: false,
        live_procedure_linked: true,
        referred: false,
        actions: &[],
    },
    ReferralActions {
        state: PlanItemState::Declined,
        version_current: false,
        live_procedure_linked: true,
        referred: true,
        actions: &[],
    },
];

#[test]
fn allowed_actions_offer_refer_or_unrefer_exactly_when_the_referral_guard_accepts() {
    assert_eq!(REFERRAL_ACTIONS.len(), PlanItemState::ALL.len() * 2 * 2 * 2);
    for state in PlanItemState::ALL {
        for version_current in [false, true] {
            for live_procedure_linked in [false, true] {
                for referred in [false, true] {
                    let rows: Vec<&ReferralActions> = REFERRAL_ACTIONS
                        .iter()
                        .filter(|row| {
                            row.state == state
                                && row.version_current == version_current
                                && row.live_procedure_linked == live_procedure_linked
                                && row.referred == referred
                        })
                        .collect();
                    assert_eq!(
                        rows.len(),
                        1,
                        "{state:?} {version_current} {live_procedure_linked} {referred}"
                    );
                    let ctx = PlanItemContext {
                        version_current,
                        live_procedure_linked,
                    };
                    let got: Vec<&str> = allowed_actions(state, &ctx, referred)
                        .iter()
                        .map(|action| action.as_str())
                        .collect();
                    assert_eq!(
                        got, rows[0].actions,
                        "{state:?} {version_current} {live_procedure_linked} {referred}"
                    );
                }
            }
        }
    }
}

#[test]
fn plan_item_allowed_actions_are_exactly_the_events_transition_accepts() {
    for state in PlanItemState::ALL {
        for version_current in [false, true] {
            for live_procedure_linked in [false, true] {
                for referred in [false, true] {
                    let ctx = PlanItemContext {
                        version_current,
                        live_procedure_linked,
                    };
                    let allowed = allowed_actions(state, &ctx, referred);
                    for event in PlanItemEvent::ALL {
                        let listed = allowed
                            .iter()
                            .any(|action| action.as_str() == event.as_str());
                        assert_eq!(
                            listed,
                            transition(state, event, &ctx).is_ok(),
                            "{state:?} {event:?} {ctx:?} referred {referred}"
                        );
                    }
                    let extra: Vec<&str> = allowed
                        .iter()
                        .map(|action| action.as_str())
                        .filter(|name| !matches!(*name, "accept" | "decline" | "complete"))
                        .collect();
                    let expected: &[&str] = if live_procedure_linked {
                        &[]
                    } else if referred {
                        &["unrefer"]
                    } else {
                        &["refer"]
                    };
                    assert_eq!(extra, expected, "{state:?} {ctx:?} referred {referred}");
                }
            }
        }
    }
}

const CHART_PLAN_LABEL: &str = "Chart plan";
const FOLLOWING_PHASE_ONE: &str = "01JA0000000000000000000173";
const SURFACE_CODE: &str = "01JA0000000000000000000174";

fn phased<'a>(code: &'a str, phase: i64) -> PlannedItem<'a> {
    PlannedItem {
        procedure_code_id: code,
        phase,
        target: None,
        material: None,
        alloy: None,
    }
}

fn chart_entry(books: &Books, key: &str, items: &[PlannedItem]) -> String {
    plans::add_chart_plan_items(
        &books.db,
        &request(key, key),
        &books.chart_id,
        CHART_PLAN_LABEL,
        items,
    )
    .unwrap()
    .version_id
}

fn command_of(books: &Books, key: &str) -> String {
    books
        .db
        .conn()
        .query_row(
            "SELECT id FROM command WHERE idempotency_key = ?1 AND operation = 'save_plan_version'",
            [key],
            |row| row.get(0),
        )
        .unwrap()
}

fn undo_entry(books: &Books, key: &str, undone_key: &str) -> Result<String, CommandError> {
    plans::undo_plan_entry(
        &books.db,
        &request(key, key),
        &command_of(books, undone_key),
        "undo the plan entry",
    )
}

fn open_codes(books: &Books) -> Vec<String> {
    plans::open_planned_items(&books.db, &READER, &books.chart_id)
        .unwrap()
        .into_iter()
        .map(|item| item.procedure_code_id)
        .collect()
}

fn latest_version(books: &Books) -> Option<String> {
    plans::latest_plan_version_id(&books.db, &READER, &books.chart_id).unwrap()
}

fn plan_count(books: &Books) -> i64 {
    count(&books.db, "SELECT COUNT(*) FROM treatment_plan")
}

fn versions_of(books: &Books, plan_id: &str) -> i64 {
    books
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM treatment_plan_version WHERE plan_id = ?1",
            [plan_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn version_label(books: &Books, version_id: &str) -> String {
    books
        .db
        .conn()
        .query_row(
            "SELECT label FROM treatment_plan_version WHERE id = ?1",
            [version_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn item_status(books: &Books, plan_item_id: &str) -> String {
    books
        .db
        .conn()
        .query_row(
            "SELECT status FROM treatment_plan_item WHERE id = ?1",
            [plan_item_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn current_version(books: &Books, plan_id: &str) -> prakari::plans::PlanVersionProjection {
    let stored = plans::stored_plan(&books.db, &READER, plan_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        stored,
        plans::replay_plan(&books.db, &READER, plan_id)
            .unwrap()
            .unwrap()
    );
    stored
        .versions
        .into_iter()
        .find(|version| version.status == "current")
        .unwrap()
}

fn tooth_target(tooth: &'static str) -> AnatomicalTargetInput<'static> {
    AnatomicalTargetInput {
        numbering_system: Some("universal"),
        tooth: Some(tooth),
        surfaces: None,
        region_kind: None,
        region: None,
    }
}

#[test]
fn the_first_chart_plan_entry_creates_a_plan_when_none_is_open() {
    let books = books();
    assert_eq!(plan_count(&books), 0);
    assert_eq!(latest_version(&books), None);
    let version_id = chart_entry(&books, "first", &one_item(CODE));
    assert_eq!(plan_count(&books), 1);
    assert_eq!(latest_version(&books).as_deref(), Some(version_id.as_str()));
    assert_eq!(open_codes(&books), vec![CODE.to_string()]);
    assert_eq!(version_label(&books, &version_id), CHART_PLAN_LABEL);
}

#[test]
fn two_chart_plan_entries_in_a_row_share_one_plan_and_keep_entry_order() {
    let books = books();
    insert_code(&books.db, EARLIER_PHASE_TWO, "T0171");
    let first = chart_entry(&books, "first", &one_item(CODE));
    let first_item = item_of(&books, &first);
    let plan_id = plan_id_of(&books, &first);
    let second = chart_entry(&books, "second", &one_item(EARLIER_PHASE_TWO));
    assert_eq!(plan_count(&books), 1);
    assert_eq!(versions_of(&books, &plan_id), 2);
    assert_eq!(plan_id_of(&books, &second), plan_id);
    assert_eq!(version_label(&books, &second), CHART_PLAN_LABEL);
    let current = current_version(&books, &plan_id);
    assert_eq!(current.id, second);
    assert_eq!(code_order(&current.items), [CODE, EARLIER_PHASE_TWO]);
    assert_eq!(current.items[0].id, first_item);
    assert_ne!(current.items[1].id, first_item);
    assert!(current.items.iter().all(|item| item.status == "proposed"));
    assert_eq!(
        open_codes(&books),
        vec![CODE.to_string(), EARLIER_PHASE_TWO.to_string()]
    );
    let first_command = command_of(&books, "first");
    let second_command = command_of(&books, "second");
    assert!(!plans::reader_can_undo_plan_entry(&books.db, PRAKARI_ACTOR, &first_command).unwrap());
    assert!(plans::reader_can_undo_plan_entry(&books.db, PRAKARI_ACTOR, &second_command).unwrap());
}

#[test]
fn undoing_a_second_entry_after_an_undone_one_keeps_a_carried_item_linked_to_a_procedure() {
    let books = books();
    insert_code(&books.db, EARLIER_PHASE_TWO, "T0171");
    let first = chart_entry(&books, "first", &one_item(CODE));
    let linked_item = item_of(&books, &first);
    accept(&books, "accept", &linked_item).unwrap();
    complete_for(&books, "complete", &books.chart_id, Some(&linked_item)).unwrap();
    chart_entry(&books, "a", &one_item(EARLIER_PHASE_TWO));
    undo_entry(&books, "undo-a", "a").unwrap();
    chart_entry(&books, "b", &one_item(EARLIER_PHASE_TWO));
    undo_entry(&books, "undo-b", "b").unwrap();
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM procedure_plan_item"),
        1
    );
    let home: String = books
        .db
        .conn()
        .query_row(
            "SELECT version_id FROM treatment_plan_item WHERE id = ?1",
            [&linked_item],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(home, first);
}

#[test]
fn undo_refuses_without_changing_plan_rows_when_a_carried_item_has_no_live_earlier_version() {
    let books = books();
    let first = chart_entry(&books, "first", &one_item(CODE));
    let carried_item = item_of(&books, &first);
    let second = chart_entry(&books, "second", &one_item(CODE));
    let plan_id = plan_id_of(&books, &second);
    execute(
        &books.db,
        "DELETE FROM treatment_plan_version WHERE id = ?1",
        [&first],
    );
    let snapshot = || {
        [
            "treatment_plan",
            "treatment_plan_version",
            "treatment_plan_item",
            "treatment_plan_item_acceptance",
            "anatomical_target",
            "chart_event",
            "command",
        ]
        .map(|table| {
            let mut statement = books
                .db
                .conn()
                .prepare(&format!("SELECT * FROM {table} ORDER BY id"))
                .unwrap();
            let columns = statement.column_count();
            statement
                .query_map([], |row| {
                    (0..columns)
                        .map(|column| row.get::<_, rusqlite::types::Value>(column))
                        .collect::<rusqlite::Result<Vec<_>>>()
                })
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap()
        })
    };
    assert_eq!(versions_of(&books, &plan_id), 1);
    assert_eq!(
        books
            .db
            .conn()
            .query_row(
                "SELECT version_id FROM treatment_plan_item WHERE id = ?1",
                [&carried_item],
                |row| row.get::<_, String>(0),
            )
            .unwrap(),
        second
    );
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM treatment_plan_item"),
        2
    );
    let before = snapshot();
    let failed_before = failed_audits(&books, "undo");
    let result = undo_entry(&books, "undo-second", "second");
    match result {
        Err(CommandError::Database(rusqlite::Error::InvalidParameterName(message))) => {
            assert_eq!(message, "plan item has earlier versions but none is live");
        }
        other => panic!("expected the missing live earlier version database error, got {other:?}"),
    }
    assert_eq!(snapshot(), before);
    assert_eq!(failed_audits(&books, "undo"), failed_before + 1);
}

#[test]
fn carried_items_stay_ahead_of_new_items_inside_each_phase() {
    let books = books();
    insert_code(&books.db, EARLIER_PHASE_TWO, "T0171");
    insert_code(&books.db, LATER_PHASE_TWO, "T0172");
    insert_code(&books.db, FOLLOWING_PHASE_ONE, "T0173");
    let first = [phased(EARLIER_PHASE_TWO, 2), phased(CODE, 1)];
    chart_entry(&books, "first", &first);
    let second = [phased(LATER_PHASE_TWO, 2), phased(FOLLOWING_PHASE_ONE, 1)];
    chart_entry(&books, "second", &second);
    assert_eq!(plan_count(&books), 1);
    assert_eq!(
        open_codes(&books),
        vec![
            CODE.to_string(),
            FOLLOWING_PHASE_ONE.to_string(),
            EARLIER_PHASE_TWO.to_string(),
            LATER_PHASE_TWO.to_string(),
        ]
    );
}

#[test]
fn a_later_chart_entry_keeps_the_carried_items_tooth_material_and_alloy() {
    let books = books();
    insert_code(&books.db, EARLIER_PHASE_TWO, "T0171");
    let first = chart_entry(
        &books,
        "crown",
        &[PlannedItem {
            procedure_code_id: CODE,
            phase: 2,
            target: Some(tooth_target("3")),
            material: Some(Material::PorcelainFusedToMetal),
            alloy: Some(AlloyGrade::HighNoble),
        }],
    );
    let first_item = item_of(&books, &first);
    chart_entry(&books, "next", &one_item(EARLIER_PHASE_TWO));
    let open = plans::open_planned_items(&books.db, &READER, &books.chart_id).unwrap();
    assert_eq!(open.len(), 2);
    assert_eq!(open[0].procedure_code_id, EARLIER_PHASE_TWO);
    assert_eq!(open[1].procedure_code_id, CODE);
    assert_eq!(open[1].plan_item_id, first_item);
    assert_eq!(open[1].tooth.as_deref(), Some("3"));
    assert_eq!(open[1].material, Some(Material::PorcelainFusedToMetal));
    assert_eq!(open[1].alloy, Some(AlloyGrade::HighNoble));
    assert_eq!(item_status(&books, &open[1].plan_item_id), "proposed");
    assert_eq!(item_status(&books, &first_item), "proposed");
}

#[test]
fn an_accepted_item_stays_accepted_when_the_next_chart_entry_joins_the_same_plan() {
    let books = books();
    insert_code(&books.db, EARLIER_PHASE_TWO, "T0171");
    let first = chart_entry(&books, "first", &one_item(CODE));
    let first_item = item_of(&books, &first);
    let plan_id = plan_id_of(&books, &first);
    accept(&books, "accept", &first_item).unwrap();
    let second = chart_entry(&books, "second", &one_item(EARLIER_PHASE_TWO));
    assert_eq!(plan_count(&books), 1);
    assert_eq!(plan_id_of(&books, &second), plan_id);
    assert_eq!(item_status(&books, &first_item), "accepted");
    let current = current_version(&books, &plan_id);
    assert_eq!(code_order(&current.items), [CODE, EARLIER_PHASE_TWO]);
    assert_eq!(current.items[0].id, first_item);
    assert_eq!(current.items[0].status, "accepted");
    assert_ne!(current.items[1].id, first_item);
    assert_eq!(current.items[1].status, "proposed");
}

#[test]
fn a_chart_entry_does_not_add_items_to_a_plan_with_no_current_version() {
    let books = books();
    insert_code(&books.db, EARLIER_PHASE_TWO, "T0171");
    let first = chart_entry(&books, "first", &one_item(CODE));
    let first_plan = plan_id_of(&books, &first);
    undo_entry(&books, "undo-first", "first").unwrap();
    assert_eq!(latest_version(&books), None);
    assert!(open_codes(&books).is_empty());
    assert_eq!(versions_of(&books, &first_plan), 0);
    let second = chart_entry(&books, "second", &one_item(EARLIER_PHASE_TWO));
    assert_eq!(plan_count(&books), 2);
    assert_ne!(plan_id_of(&books, &second), first_plan);
    assert_eq!(open_codes(&books), vec![EARLIER_PHASE_TWO.to_string()]);
}

#[test]
fn a_chart_entry_skips_a_closed_plan_and_adds_to_the_latest_open_plan() {
    let books = books();
    insert_code(&books.db, EARLIER_PHASE_TWO, "T0171");
    insert_code(&books.db, LATER_PHASE_TWO, "T0172");
    let open = chart_entry(&books, "open", &one_item(CODE));
    let open_plan = plan_id_of(&books, &open);
    let closed = save(
        &books,
        "closed",
        PlanTarget::NewPlan {
            chart_id: &books.chart_id,
        },
        "Closed",
        EARLIER_PHASE_TWO,
    );
    let closed_plan = plan_id_of(&books, &closed);
    undo_entry(&books, "undo-closed", "closed").unwrap();
    assert_eq!(versions_of(&books, &closed_plan), 0);
    let added = chart_entry(&books, "added", &one_item(LATER_PHASE_TWO));
    assert_eq!(plan_id_of(&books, &added), open_plan);
    assert_eq!(versions_of(&books, &open_plan), 2);
    assert_eq!(plan_count(&books), 2);
    let current = current_version(&books, &open_plan);
    assert_eq!(code_order(&current.items), [CODE, LATER_PHASE_TWO]);
    assert_eq!(versions_of(&books, &closed_plan), 0);
}

#[test]
fn a_chart_entry_adds_to_the_latest_open_plan_not_an_older_one() {
    let books = books();
    insert_code(&books.db, EARLIER_PHASE_TWO, "T0171");
    insert_code(&books.db, LATER_PHASE_TWO, "T0172");
    let older = chart_entry(&books, "older", &one_item(CODE));
    let older_plan = plan_id_of(&books, &older);
    let latest = save(
        &books,
        "latest",
        PlanTarget::NewPlan {
            chart_id: &books.chart_id,
        },
        "Later plan",
        EARLIER_PHASE_TWO,
    );
    let latest_plan = plan_id_of(&books, &latest);
    let added = chart_entry(&books, "added", &one_item(LATER_PHASE_TWO));
    assert_eq!(plan_id_of(&books, &added), latest_plan);
    assert_eq!(
        code_order(&current_version(&books, &older_plan).items),
        [CODE]
    );
    assert_eq!(
        code_order(&current_version(&books, &latest_plan).items),
        [EARLIER_PHASE_TWO, LATER_PHASE_TWO]
    );
}

#[test]
fn a_superseded_version_does_not_receive_the_next_chart_entry() {
    let books = books();
    insert_code(&books.db, EARLIER_PHASE_TWO, "T0171");
    insert_code(&books.db, LATER_PHASE_TWO, "T0172");
    let first = chart_entry(&books, "first", &one_item(CODE));
    let plan_id = plan_id_of(&books, &first);
    let replaced = save(
        &books,
        "replaced",
        PlanTarget::ExistingPlan { plan_id: &plan_id },
        "Replaced",
        EARLIER_PHASE_TWO,
    );
    let replaced_item = item_of(&books, &replaced);
    let added = chart_entry(&books, "added", &one_item(LATER_PHASE_TWO));
    let stored = plans::stored_plan(&books.db, &READER, &plan_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        stored,
        plans::replay_plan(&books.db, &READER, &plan_id)
            .unwrap()
            .unwrap()
    );
    assert_eq!(stored.versions.len(), 3);
    assert_eq!(stored.versions[0].id, first);
    assert_eq!(stored.versions[0].status, "superseded");
    assert_eq!(code_order(&stored.versions[0].items), [CODE]);
    assert_eq!(stored.versions[1].id, replaced);
    assert_eq!(stored.versions[1].status, "superseded");
    assert!(stored.versions[1].items.is_empty());
    assert_eq!(stored.versions[2].id, added);
    assert_eq!(stored.versions[2].status, "current");
    assert_eq!(stored.versions[2].items[0].id, replaced_item);
    assert_eq!(
        code_order(&stored.versions[2].items),
        [EARLIER_PHASE_TWO, LATER_PHASE_TWO]
    );
}

#[test]
fn undoing_the_second_chart_plan_entry_leaves_the_first_items_on_the_current_version() {
    let books = books();
    insert_code(&books.db, EARLIER_PHASE_TWO, "T0171");
    let first = chart_entry(&books, "first", &one_item(CODE));
    let first_item = item_of(&books, &first);
    let plan_id = plan_id_of(&books, &first);
    chart_entry(&books, "second", &one_item(EARLIER_PHASE_TWO));
    undo_entry(&books, "undo-second", "second").unwrap();
    assert_eq!(versions_of(&books, &plan_id), 1);
    assert_eq!(latest_version(&books).as_deref(), Some(first.as_str()));
    let current = current_version(&books, &plan_id);
    assert_eq!(current.id, first);
    assert_eq!(current.items.len(), 1);
    assert_eq!(current.items[0].id, first_item);
    assert_eq!(current.items[0].procedure_code_id, CODE);
    assert_eq!(open_codes(&books), vec![CODE.to_string()]);
    assert!(
        !plans::reader_can_undo_plan_entry(&books.db, PRAKARI_ACTOR, &command_of(&books, "first"))
            .unwrap()
    );
}

#[test]
fn undoing_the_only_chart_plan_entry_removes_its_items() {
    let books = books();
    let first = chart_entry(&books, "only", &one_item(CODE));
    let plan_id = plan_id_of(&books, &first);
    undo_entry(&books, "undo-only", "only").unwrap();
    assert_eq!(plan_count(&books), 1);
    assert_eq!(versions_of(&books, &plan_id), 0);
    assert_eq!(latest_version(&books), None);
    assert!(open_codes(&books).is_empty());
    let stored = plans::stored_plan(&books.db, &READER, &plan_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        stored,
        plans::replay_plan(&books.db, &READER, &plan_id)
            .unwrap()
            .unwrap()
    );
    assert!(stored.versions.is_empty());
}

#[test]
fn a_later_chart_entry_refuses_undo_of_the_earlier_entry() {
    let books = books();
    insert_code(&books.db, EARLIER_PHASE_TWO, "T0171");
    chart_entry(&books, "first", &one_item(CODE));
    chart_entry(&books, "second", &one_item(EARLIER_PHASE_TWO));
    assert!(matches!(
        refusal(undo_entry(&books, "undo-first", "first")),
        ClinicalError::StreamChangedAfterCommand
    ));
    assert_eq!(
        open_codes(&books),
        vec![CODE.to_string(), EARLIER_PHASE_TWO.to_string()]
    );
}

#[test]
fn accepting_an_item_refuses_undo_of_the_entry_that_added_it() {
    let books = books();
    let version_id = chart_entry(&books, "first", &one_item(CODE));
    accept(&books, "accept", &item_of(&books, &version_id)).unwrap();
    assert!(matches!(
        refusal(undo_entry(&books, "undo-first", "first")),
        ClinicalError::StreamChangedAfterCommand
    ));
    assert_eq!(open_codes(&books), vec![CODE.to_string()]);
}

#[test]
fn a_second_undo_of_the_same_plan_entry_is_refused() {
    let books = books();
    chart_entry(&books, "only", &one_item(CODE));
    undo_entry(&books, "undo-only", "only").unwrap();
    assert!(matches!(
        refusal(undo_entry(&books, "undo-again", "only")),
        ClinicalError::StreamChangedAfterCommand
    ));
    assert!(open_codes(&books).is_empty());
}

#[test]
fn undo_of_a_chart_plan_entry_requires_a_reason() {
    let books = books();
    chart_entry(&books, "only", &one_item(CODE));
    let outcome = plans::undo_plan_entry(
        &books.db,
        &request("undo-blank", "undo-blank"),
        &command_of(&books, "only"),
        "  ",
    );
    assert!(matches!(refusal(outcome), ClinicalError::ReasonRequired));
    assert_eq!(open_codes(&books), vec![CODE.to_string()]);
}

#[test]
fn an_appointment_link_refuses_undo_of_the_chart_plan_entry() {
    let books = books();
    let version_id = chart_entry(&books, "linked", &one_item(CODE));
    let item_id = item_of(&books, &version_id);
    let appointment_id = book_for(&books, "visit", &books.patient_id);
    attach(
        &books,
        "attach",
        &appointment_id,
        AppointmentItem::PlanItem(&item_id),
    )
    .unwrap();
    assert!(matches!(
        refusal(undo_entry(&books, "undo-linked", "linked")),
        ClinicalError::StreamChangedAfterCommand
    ));
    assert_eq!(open_codes(&books), vec![CODE.to_string()]);
}

#[test]
fn a_completed_plan_item_refuses_undo_of_its_chart_entry() {
    let books = books();
    let version_id = chart_entry(&books, "done", &one_item(CODE));
    complete_for(
        &books,
        "complete",
        &books.chart_id,
        Some(&item_of(&books, &version_id)),
    )
    .unwrap();
    assert!(
        !plans::reader_can_undo_plan_entry(&books.db, PRAKARI_ACTOR, &command_of(&books, "done"))
            .unwrap()
    );
    assert!(matches!(
        refusal(undo_entry(&books, "undo-done", "done")),
        ClinicalError::StreamChangedAfterCommand
    ));
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM treatment_plan_item"),
        1
    );
}

#[test]
fn a_completed_item_stays_off_the_open_list_when_the_next_chart_entry_joins_the_plan() {
    let books = books();
    insert_code(&books.db, EARLIER_PHASE_TWO, "T0171");
    let first = chart_entry(&books, "first", &one_item(CODE));
    let first_item = item_of(&books, &first);
    let plan_id = plan_id_of(&books, &first);
    complete_for(&books, "complete", &books.chart_id, Some(&first_item)).unwrap();
    assert!(open_codes(&books).is_empty());
    let second = chart_entry(&books, "second", &one_item(EARLIER_PHASE_TWO));
    let current = current_version(&books, &plan_id);
    assert_eq!(current.id, second);
    assert_eq!(current.items[0].id, first_item);
    assert_eq!(current.items[0].status, "proposed");
    assert_eq!(version_of_item(&books, &first_item), second);
    assert_eq!(code_order(&current.items), [CODE, EARLIER_PHASE_TWO]);
    assert_eq!(open_codes(&books), vec![EARLIER_PHASE_TWO.to_string()]);
    assert_eq!(linked_procedure_item(&books), first_item);
}

#[test]
fn a_booked_item_keeps_its_appointment_and_completing_it_finishes_that_item() {
    let books = books();
    insert_code(&books.db, EARLIER_PHASE_TWO, "T0171");
    let first = chart_entry(&books, "first", &one_item(CODE));
    let first_item = item_of(&books, &first);
    let plan_id = plan_id_of(&books, &first);
    let appointment_id = book_for(&books, "visit", &books.patient_id);
    attach(
        &books,
        "attach",
        &appointment_id,
        AppointmentItem::PlanItem(&first_item),
    )
    .unwrap();
    let second = chart_entry(&books, "second", &one_item(EARLIER_PHASE_TWO));
    assert_eq!(booked_item(&books, &appointment_id), first_item);
    let current = current_version(&books, &plan_id);
    assert_eq!(current.id, second);
    assert_eq!(current.items[0].id, first_item);
    assert_eq!(version_of_item(&books, &first_item), second);
    complete_for(&books, "complete", &books.chart_id, Some(&first_item)).unwrap();
    assert_eq!(linked_procedure_item(&books), first_item);
    assert_eq!(booked_item(&books, &appointment_id), first_item);
    assert_eq!(open_codes(&books), vec![EARLIER_PHASE_TWO.to_string()]);
    assert_eq!(item_status(&books, &first_item), "proposed");
}

#[test]
fn undoing_the_second_chart_entry_returns_an_accepted_item_still_accepted() {
    let books = books();
    insert_code(&books.db, EARLIER_PHASE_TWO, "T0171");
    let first = chart_entry(&books, "first", &one_item(CODE));
    let first_item = item_of(&books, &first);
    let plan_id = plan_id_of(&books, &first);
    accept(&books, "accept", &first_item).unwrap();
    chart_entry(&books, "second", &one_item(EARLIER_PHASE_TWO));
    undo_entry(&books, "undo-second", "second").unwrap();
    let current = current_version(&books, &plan_id);
    assert_eq!(current.id, first);
    assert_eq!(current.items.len(), 1);
    assert_eq!(current.items[0].id, first_item);
    assert_eq!(current.items[0].status, "accepted");
    assert_eq!(current.items[0].acceptances.len(), 1);
    assert_eq!(open_codes(&books), vec![CODE.to_string()]);
}

#[test]
fn undoing_the_second_chart_entry_keeps_the_booked_items_appointment() {
    let books = books();
    insert_code(&books.db, EARLIER_PHASE_TWO, "T0171");
    let first = chart_entry(&books, "first", &one_item(CODE));
    let first_item = item_of(&books, &first);
    let plan_id = plan_id_of(&books, &first);
    let appointment_id = book_for(&books, "visit", &books.patient_id);
    attach(
        &books,
        "attach",
        &appointment_id,
        AppointmentItem::PlanItem(&first_item),
    )
    .unwrap();
    chart_entry(&books, "second", &one_item(EARLIER_PHASE_TWO));
    undo_entry(&books, "undo-second", "second").unwrap();
    let current = current_version(&books, &plan_id);
    assert_eq!(current.id, first);
    assert_eq!(current.items[0].id, first_item);
    assert_eq!(version_of_item(&books, &first_item), first);
    assert_eq!(booked_item(&books, &appointment_id), first_item);
    assert_eq!(open_codes(&books), vec![CODE.to_string()]);
}

#[test]
fn undoing_the_second_chart_entry_leaves_a_completed_item_off_the_open_list() {
    let books = books();
    insert_code(&books.db, EARLIER_PHASE_TWO, "T0171");
    let first = chart_entry(&books, "first", &one_item(CODE));
    let first_item = item_of(&books, &first);
    let plan_id = plan_id_of(&books, &first);
    complete_for(&books, "complete", &books.chart_id, Some(&first_item)).unwrap();
    chart_entry(&books, "second", &one_item(EARLIER_PHASE_TWO));
    undo_entry(&books, "undo-second", "second").unwrap();
    let current = current_version(&books, &plan_id);
    assert_eq!(current.id, first);
    assert_eq!(current.items.len(), 1);
    assert_eq!(current.items[0].id, first_item);
    assert_eq!(version_of_item(&books, &first_item), first);
    assert_eq!(linked_procedure_item(&books), first_item);
    assert!(open_codes(&books).is_empty());
}

fn version_of_item(books: &Books, plan_item_id: &str) -> String {
    books
        .db
        .conn()
        .query_row(
            "SELECT version_id FROM treatment_plan_item WHERE id = ?1",
            [plan_item_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn booked_item(books: &Books, appointment_id: &str) -> String {
    books
        .db
        .conn()
        .query_row(
            "SELECT plan_item_id FROM appointment_item WHERE appointment_id = ?1",
            [appointment_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn linked_procedure_item(books: &Books) -> String {
    books
        .db
        .conn()
        .query_row("SELECT plan_item_id FROM procedure_plan_item", [], |row| {
            row.get(0)
        })
        .unwrap()
}

#[test]
fn a_chart_entry_warning_index_counts_only_the_new_item() {
    let books = books();
    chart_entry(&books, "first", &one_item(CODE));
    execute(
        &books.db,
        "INSERT INTO procedurecode (id, practice_id, code, treatment_area, surface_count) \
         VALUES (?1, ?2, 'T0174', 'surface', 2)",
        rusqlite::params![SURFACE_CODE, PRAKARI_PRACTICE],
    );
    let saved = plans::add_chart_plan_items(
        &books.db,
        &request("second", "second"),
        &books.chart_id,
        CHART_PLAN_LABEL,
        &[PlannedItem {
            procedure_code_id: SURFACE_CODE,
            phase: 1,
            target: Some(AnatomicalTargetInput {
                numbering_system: Some("universal"),
                tooth: Some("14"),
                surfaces: Some("O"),
                region_kind: None,
                region: None,
            }),
            material: None,
            alloy: None,
        }],
    )
    .unwrap();
    assert_eq!(
        saved.warnings,
        [PlanItemWarning {
            item_index: 0,
            warning: PlanWarning::CodeAnatomy(CodeAnatomyWarning::SurfaceCountMismatch {
                expected: 2,
                actual: 1
            })
        }]
    );
}

struct PlanVersionStep {
    state: PlanVersionState,
    event: PlanVersionEvent,
    later_event_counts: bool,
    next: Result<PlanVersionState, PlanRefusal>,
}

const PLAN_VERSION_TABLE: [PlanVersionStep; 18] = [
    PlanVersionStep {
        state: PlanVersionState::Current,
        event: PlanVersionEvent::Supersede,
        later_event_counts: false,
        next: Ok(PlanVersionState::Superseded),
    },
    PlanVersionStep {
        state: PlanVersionState::Current,
        event: PlanVersionEvent::Supersede,
        later_event_counts: true,
        next: Ok(PlanVersionState::Superseded),
    },
    PlanVersionStep {
        state: PlanVersionState::Current,
        event: PlanVersionEvent::Restore,
        later_event_counts: false,
        next: Err(PlanRefusal::VersionNotRestorable),
    },
    PlanVersionStep {
        state: PlanVersionState::Current,
        event: PlanVersionEvent::Restore,
        later_event_counts: true,
        next: Err(PlanRefusal::VersionNotRestorable),
    },
    PlanVersionStep {
        state: PlanVersionState::Current,
        event: PlanVersionEvent::Undo,
        later_event_counts: false,
        next: Ok(PlanVersionState::Dropped),
    },
    PlanVersionStep {
        state: PlanVersionState::Current,
        event: PlanVersionEvent::Undo,
        later_event_counts: true,
        next: Err(PlanRefusal::VersionNotUndoable),
    },
    PlanVersionStep {
        state: PlanVersionState::Superseded,
        event: PlanVersionEvent::Supersede,
        later_event_counts: false,
        next: Err(PlanRefusal::VersionNotSupersedable),
    },
    PlanVersionStep {
        state: PlanVersionState::Superseded,
        event: PlanVersionEvent::Supersede,
        later_event_counts: true,
        next: Err(PlanRefusal::VersionNotSupersedable),
    },
    PlanVersionStep {
        state: PlanVersionState::Superseded,
        event: PlanVersionEvent::Restore,
        later_event_counts: false,
        next: Ok(PlanVersionState::Current),
    },
    PlanVersionStep {
        state: PlanVersionState::Superseded,
        event: PlanVersionEvent::Restore,
        later_event_counts: true,
        next: Ok(PlanVersionState::Current),
    },
    PlanVersionStep {
        state: PlanVersionState::Superseded,
        event: PlanVersionEvent::Undo,
        later_event_counts: false,
        next: Err(PlanRefusal::VersionNotUndoable),
    },
    PlanVersionStep {
        state: PlanVersionState::Superseded,
        event: PlanVersionEvent::Undo,
        later_event_counts: true,
        next: Err(PlanRefusal::VersionNotUndoable),
    },
    PlanVersionStep {
        state: PlanVersionState::Dropped,
        event: PlanVersionEvent::Supersede,
        later_event_counts: false,
        next: Err(PlanRefusal::VersionNotSupersedable),
    },
    PlanVersionStep {
        state: PlanVersionState::Dropped,
        event: PlanVersionEvent::Supersede,
        later_event_counts: true,
        next: Err(PlanRefusal::VersionNotSupersedable),
    },
    PlanVersionStep {
        state: PlanVersionState::Dropped,
        event: PlanVersionEvent::Restore,
        later_event_counts: false,
        next: Err(PlanRefusal::VersionNotRestorable),
    },
    PlanVersionStep {
        state: PlanVersionState::Dropped,
        event: PlanVersionEvent::Restore,
        later_event_counts: true,
        next: Err(PlanRefusal::VersionNotRestorable),
    },
    PlanVersionStep {
        state: PlanVersionState::Dropped,
        event: PlanVersionEvent::Undo,
        later_event_counts: false,
        next: Err(PlanRefusal::VersionNotUndoable),
    },
    PlanVersionStep {
        state: PlanVersionState::Dropped,
        event: PlanVersionEvent::Undo,
        later_event_counts: true,
        next: Err(PlanRefusal::VersionNotUndoable),
    },
];

#[test]
fn every_plan_version_state_and_event_follows_the_transition_table() {
    assert_eq!(
        PLAN_VERSION_TABLE.len(),
        PlanVersionState::ALL.len() * PlanVersionEvent::ALL.len() * 2
    );
    for state in PlanVersionState::ALL {
        for event in PlanVersionEvent::ALL {
            for later_event_counts in [false, true] {
                let rows: Vec<&PlanVersionStep> = PLAN_VERSION_TABLE
                    .iter()
                    .filter(|row| {
                        row.state == state
                            && row.event == event
                            && row.later_event_counts == later_event_counts
                    })
                    .collect();
                assert_eq!(rows.len(), 1, "{state:?} {event:?} {later_event_counts}");
                assert_eq!(
                    transition_version(state, event, PlanVersionContext { later_event_counts },),
                    rows[0].next,
                    "{state:?} {event:?} {later_event_counts}"
                );
            }
        }
    }
}

#[test]
fn plan_version_allowed_actions_are_exactly_the_events_transition_accepts() {
    for state in PlanVersionState::ALL {
        for later_event_counts in [false, true] {
            let ctx = PlanVersionContext { later_event_counts };
            let allowed = allowed_version_actions(state, ctx);
            for event in PlanVersionEvent::ALL {
                assert_eq!(
                    allowed.contains(&event),
                    transition_version(state, event, ctx).is_ok(),
                    "{state:?} {event:?} {later_event_counts}"
                );
            }
            for event in &allowed {
                assert!(PlanVersionEvent::ALL.contains(event));
            }
        }
    }
}

#[test]
fn region_plan_item_without_notation_uses_universal_numbering() {
    let books = books();
    let mut item = region_item("quadrant", Some("upper_right"));
    item.target.as_mut().unwrap().numbering_system = None;
    save_items(&books, "region-default-notation", &[item]).unwrap();
    let notation: String = books
        .db
        .conn()
        .query_row(
            "SELECT numbering_system FROM anatomical_target WHERE plan_item_id IS NOT NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(notation, "universal");
}

#[test]
fn accepted_projection_rows_have_ulids_and_are_read_in_entry_order() {
    let books = books();
    let item_id = planned_item(&books);
    accept(&books, "accept", &item_id).unwrap();
    let plan_id = only_plan_id(&books);
    let (first_id, first_event): (String, String) = books
        .db
        .conn()
        .query_row(
            "SELECT id, last_event_id FROM treatment_plan_item_acceptance",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(first_id.len(), 26);
    let second_event: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM chart_event WHERE stream_id = ?1 ORDER BY position LIMIT 1",
            [&plan_id],
            |row| row.get(0),
        )
        .unwrap();
    let second_id = prakari::ids::new_ulid(&books.db).unwrap();
    assert!(first_id > second_id);
    execute(
        &books.db,
        "INSERT INTO treatment_plan_item_acceptance (id, position, plan_item_id, decision, last_event_id) VALUES (?1, (SELECT MAX(position) + 1 FROM treatment_plan_item_acceptance), ?2, 'accepted', ?3)",
        rusqlite::params![second_id, item_id, second_event],
    );
    let stored = plans::stored_plan(&books.db, &READER, &plan_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        stored.versions[0].items[0].acceptances,
        vec![
            plans::AcceptanceProjection {
                decision: "accepted".to_string(),
                reason: None,
                follow_up_on: None,
                estimate_id: None,
                last_event_id: first_event
            },
            plans::AcceptanceProjection {
                decision: "accepted".to_string(),
                reason: None,
                follow_up_on: None,
                estimate_id: None,
                last_event_id: second_event
            },
        ]
    );
    let instants: Vec<String> = books
        .db
        .conn()
        .prepare("SELECT DISTINCT recorded_at FROM chart_event WHERE stream_id = ?1")
        .unwrap()
        .query_map([&plan_id], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(instants, vec!["2026-11-04T02:00:00.000Z"]);
}

#[test]
fn acceptance_positions_are_unique_positive_and_the_table_has_no_rowid() {
    let books = books();
    let item_id = planned_item(&books);
    accept(&books, "accept", &item_id).unwrap();
    assert_eq!(
        count(
            &books.db,
            "SELECT position FROM treatment_plan_item_acceptance"
        ),
        1
    );
    for (key, expected_position) in [("second", 2), ("third", 3)] {
        let version_id = save(
            &books,
            key,
            PlanTarget::NewPlan {
                chart_id: &books.chart_id,
            },
            key,
            CODE,
        );
        accept(
            &books,
            &format!("accept-{key}"),
            &item_of(&books, &version_id),
        )
        .unwrap();
        assert_eq!(
            count(
                &books.db,
                "SELECT MAX(position) FROM treatment_plan_item_acceptance"
            ),
            expected_position
        );
    }
    let duplicate = books.db.conn().execute("INSERT INTO treatment_plan_item_acceptance (id, position, plan_item_id, decision, last_event_id) SELECT ?1, position, plan_item_id, decision, last_event_id FROM treatment_plan_item_acceptance WHERE position = 1", [prakari::ids::new_ulid(&books.db).unwrap()]);
    assert_eq!(
        duplicate.unwrap_err().sqlite_error_code(),
        Some(rusqlite::ErrorCode::ConstraintViolation)
    );
    let zero = books.db.conn().execute(
        "UPDATE treatment_plan_item_acceptance SET position = 0 WHERE position = 1",
        [],
    );
    assert_eq!(
        zero.unwrap_err().sqlite_error_code(),
        Some(rusqlite::ErrorCode::ConstraintViolation)
    );
    let null = books.db.conn().execute(
        "UPDATE treatment_plan_item_acceptance SET position = NULL WHERE position = 1",
        [],
    );
    assert_eq!(
        null.unwrap_err().sqlite_error_code(),
        Some(rusqlite::ErrorCode::ConstraintViolation)
    );
    let flags: (String, i64, i64) = books.db.conn().query_row("SELECT info.type, tables.strict, tables.wr FROM pragma_table_info('treatment_plan_item_acceptance') info JOIN pragma_table_list tables ON tables.name = 'treatment_plan_item_acceptance' WHERE info.name = 'id'", [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))).unwrap();
    assert_eq!(flags, ("TEXT".to_string(), 1, 1));
}

#[test]
fn a_plan_can_be_undone_after_its_completion_was_undone() {
    let books = books();
    let before =
        chart_state::chart_state_on_building_day(&books.db, &READER, &books.chart_id, None)
            .unwrap();
    let version_id = chart_entry(&books, "plan", &one_item(CODE));
    let plan_id = plan_id_of(&books, &version_id);
    let item_id = item_of(&books, &version_id);
    let procedure_id = complete_for(&books, "complete", &books.chart_id, Some(&item_id)).unwrap();
    let completion_command: String = books.db.conn().query_row(
        "SELECT id FROM command WHERE idempotency_key = ?1 AND operation = 'complete_procedure'",
        ["complete"],
        |row| row.get(0),
    ).unwrap();
    clinical_corrections::undo(
        &books.db,
        &request("undo-complete", "undo-complete"),
        &completion_command,
        "wrong tooth",
    )
    .unwrap();
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM procedure_plan_item"),
        0
    );
    assert_eq!(
        clinical::stored_procedure(&books.db, &READER, &procedure_id)
            .unwrap()
            .unwrap()
            .status,
        "entered_in_error"
    );
    assert!(
        plans::reader_can_undo_plan_entry(&books.db, PRAKARI_ACTOR, &command_of(&books, "plan"))
            .unwrap()
    );
    undo_entry(&books, "undo-plan", "plan").unwrap();
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM treatment_plan_item"),
        0
    );
    assert_eq!(
        chart_state::chart_state_on_building_day(&books.db, &READER, &books.chart_id, None)
            .unwrap(),
        before
    );
    assert_stored_plan_matches_replay(&books, &plan_id, "undoing completion then plan");
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM procedure_plan_item"),
        0
    );
    assert_eq!(
        clinical::replay_procedure(&books.db, &READER, &procedure_id).unwrap(),
        clinical::stored_procedure(&books.db, &READER, &procedure_id).unwrap()
    );
}

#[test]
fn a_plan_can_be_undone_after_its_completion_is_explicitly_entered_in_error() {
    let books = books();
    let before =
        chart_state::chart_state_on_building_day(&books.db, &READER, &books.chart_id, None)
            .unwrap();
    let version_id = chart_entry(&books, "plan", &one_item(CODE));
    let item_id = item_of(&books, &version_id);
    let procedure_id = complete_for(&books, "complete", &books.chart_id, Some(&item_id)).unwrap();
    clinical_corrections::enter_in_error(
        &books.db,
        &request("error", "error"),
        ClinicalStream::Procedure(&procedure_id),
        "wrong tooth",
    )
    .unwrap();
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM procedure_plan_item"),
        0
    );
    undo_entry(&books, "undo-plan", "plan").unwrap();
    assert_eq!(
        count(&books.db, "SELECT COUNT(*) FROM treatment_plan_item"),
        0
    );
    assert_eq!(
        chart_state::chart_state_on_building_day(&books.db, &READER, &books.chart_id, None)
            .unwrap(),
        before
    );
    assert_eq!(
        clinical::replay_procedure(&books.db, &READER, &procedure_id).unwrap(),
        clinical::stored_procedure(&books.db, &READER, &procedure_id).unwrap()
    );
}

const ALLOWED_SCHEDULE: &str = "01JA0000000000000000000931";
const DECISION_CARRIER: &str = "01JA0000000000000000000932";
const DECISION_PLAN: &str = "01JA0000000000000000000933";
const DECISION_COVERAGE: &str = "01JA0000000000000000000934";
const SECOND_DECISION_CODE: &str = "01JA0000000000000000000935";
const THIRD_DECISION_CODE: &str = "01JA0000000000000000000936";
const SECOND_DECISION_FEE: i64 = 2_500;
const THIRD_DECISION_FEE: i64 = 700;
const ALLOWED_CENTS: i64 = 8_000;
const DECISION_DEDUCTIBLE_CENTS: i64 = 1_000;
const WRITEOFF_CENTS: i64 = 2_000;
const INSURER_CENTS: i64 = 5_600;
const PATIENT_CENTS: i64 = 2_400;
const NO_PLAN_WRITE_USER: &str = "01JA0000000000000000000937";
const CHART_ONLY_USER: &str = "01JA0000000000000000000938";
const CHART_AND_PATIENT_USER: &str = "01JA0000000000000000000939";
const TODAY: &str = "2026-11-03";

fn insert_decision_coverage(
    books: &Books,
    chart_id: &str,
    ordinal: &str,
    from: &str,
    to: Option<&str>,
    coinsurance_percent: Option<i64>,
) {
    execute(
        &books.db,
        "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, 'Allowed')",
        [ALLOWED_SCHEDULE, PRAKARI_PRACTICE],
    );
    insert_fee(&books.db, ALLOWED_SCHEDULE, CODE, Some(ALLOWED_CENTS));
    execute(
        &books.db,
        "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Delta')",
        [DECISION_CARRIER, PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT INTO insurance_plan \
         (id, practice_id, carrier_id, name, allowed_fee_schedule_id, deductible_kind, \
          deductible_cents, coinsurance_kind, coinsurance_percent, annual_max_kind, annual_max_cents) \
         VALUES (?1, ?2, ?3, 'PPO', ?4, 'amount', ?5, ?6, ?7, 'unlimited', NULL)",
        rusqlite::params![
            DECISION_PLAN,
            PRAKARI_PRACTICE,
            DECISION_CARRIER,
            ALLOWED_SCHEDULE,
            DECISION_DEDUCTIBLE_CENTS,
            if coinsurance_percent.is_some() {
                "percent"
            } else {
                "unknown"
            },
            coinsurance_percent,
        ],
    );
    let subscriber = new_person(&books.db, "subscriber", "Sam");
    execute(
        &books.db,
        "INSERT INTO coverage \
         (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, \
          effective_from, effective_to) \
         VALUES (?1, ?2, ?3, ?4, 'self', ?5, ?6, ?7)",
        rusqlite::params![
            DECISION_COVERAGE,
            chart_id,
            DECISION_PLAN,
            subscriber,
            ordinal,
            from,
            to
        ],
    );
}

fn covered_books() -> Books {
    let books = books();
    insert_decision_coverage(
        &books,
        &books.chart_id,
        "primary",
        "2020-01-01",
        None,
        Some(80),
    );
    books
}

fn decline(
    books: &Books,
    key: &str,
    plan_item_id: &str,
    reason: Option<&str>,
    follow_up_on: Option<&str>,
) -> Result<String, CommandError> {
    plans::decline_plan_item(
        &books.db,
        &request(key, key),
        plan_item_id,
        reason,
        follow_up_on.map(date),
        &ExpectedFigures::default(),
    )
}

type DecisionRow = (String, Option<String>, Option<String>, Option<String>);

fn decision_rows(books: &Books, plan_item_id: &str) -> Vec<DecisionRow> {
    books
        .db
        .conn()
        .prepare(
            "SELECT decision, reason, follow_up_on, estimate_id \
             FROM treatment_plan_item_acceptance WHERE plan_item_id = ?1 ORDER BY position",
        )
        .unwrap()
        .query_map([plan_item_id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn estimate_count(books: &Books) -> i64 {
    count(&books.db, "SELECT COUNT(*) FROM estimate")
}

fn event_count(books: &Books, event_type: &str) -> i64 {
    count(
        &books.db,
        &format!("SELECT COUNT(*) FROM chart_event WHERE type = '{event_type}'"),
    )
}

fn summary_plan(books: &Books) -> prakari::chart_summary::SummaryPlan {
    prakari::chart_summary::chart_summary(&books.db, &READER, &books.chart_id)
        .unwrap()
        .plan
        .unwrap()
}

fn summary_item<'a>(
    plan: &'a prakari::chart_summary::SummaryPlan,
    plan_item_id: &str,
) -> &'a prakari::chart_summary::SummaryPlanItem {
    plan.items
        .iter()
        .find(|item| item.plan_item_id == plan_item_id)
        .unwrap()
}

#[test]
fn declining_a_proposed_item_stores_the_reason_and_follow_up_date_on_the_decision() {
    let books = books();
    let item = planned_item(&books);
    decline(
        &books,
        "decline",
        &item,
        Some("finances"),
        Some("2027-03-01"),
    )
    .unwrap();
    assert_eq!(item_status(&books, &item), "declined");
    assert_eq!(
        decision_rows(&books, &item),
        vec![(
            "declined".to_string(),
            Some("finances".to_string()),
            Some("2027-03-01".to_string()),
            None
        )]
    );
    let payload: (String, String, Option<String>) = books
        .db
        .conn()
        .query_row(
            "SELECT json_extract(payload, '$.reason'), json_extract(payload, '$.follow_up_on'), \
                    json_extract(payload, '$.estimate_id') \
             FROM chart_event WHERE type = 'item_declined'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        payload,
        ("finances".to_string(), "2027-03-01".to_string(), None)
    );
}

#[test]
fn declining_without_a_reason_or_follow_up_stores_neither() {
    let books = books();
    let item = planned_item(&books);
    decline(&books, "decline", &item, None, None).unwrap();
    assert_eq!(
        decision_rows(&books, &item),
        vec![("declined".to_string(), None, None, None)]
    );
}

#[test]
fn a_blank_reason_is_stored_as_no_reason() {
    let books = books();
    let item = planned_item(&books);
    decline(&books, "blank", &item, Some("   "), None).unwrap();
    assert_eq!(decision_rows(&books, &item)[0].1, None);
}

#[test]
fn a_padded_reason_is_stored_trimmed() {
    let books = books();
    let item = planned_item(&books);
    decline(&books, "padded", &item, Some("  finances \n"), None).unwrap();
    assert_eq!(
        decision_rows(&books, &item)[0].1,
        Some("finances".to_string())
    );
}

#[test]
fn a_decline_writes_one_item_declined_event_and_one_success_audit_naming_the_patient() {
    let books = books();
    let item = planned_item(&books);
    decline(&books, "decline", &item, None, None).unwrap();
    assert_eq!(event_count(&books, "item_declined"), 1);
    assert_eq!(event_count(&books, "item_accepted"), 0);
    let audit: (String, String, String) = books
        .db
        .conn()
        .query_row(
            "SELECT target_table, target_id, patient_id FROM audit_event \
             WHERE action = 'decline_plan_item' AND outcome = 'success'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        audit,
        (
            "treatment_plan_item".to_string(),
            item.clone(),
            books.patient_id.clone()
        )
    );
}

#[test]
fn a_declined_item_can_be_accepted_and_both_decisions_stay_in_order() {
    let books = books();
    let item = planned_item(&books);
    decline(&books, "decline", &item, Some("finances"), None).unwrap();
    accept(&books, "accept", &item).unwrap();
    assert_eq!(item_status(&books, &item), "accepted");
    let decisions = decision_rows(&books, &item);
    assert_eq!(
        decisions
            .iter()
            .map(|row| (row.0.as_str(), row.1.as_deref()))
            .collect::<Vec<_>>(),
        vec![("declined", Some("finances")), ("accepted", None)]
    );
}

#[test]
fn an_accepted_item_can_be_declined_while_no_procedure_is_linked() {
    let books = books();
    let item = planned_item(&books);
    accept(&books, "accept", &item).unwrap();
    decline(&books, "decline", &item, Some("changed mind"), None).unwrap();
    assert_eq!(item_status(&books, &item), "declined");
}

#[test]
fn declining_an_accepted_item_with_a_live_procedure_is_refused_and_stores_nothing() {
    let books = covered_books();
    let item = planned_item(&books);
    accept(&books, "accept", &item).unwrap();
    complete_for(&books, "complete", &books.chart_id, Some(&item)).unwrap();
    let events = count(&books.db, "SELECT COUNT(*) FROM chart_event");
    let estimates = estimate_count(&books);
    let outcome = decline(&books, "decline", &item, None, None);
    assert!(matches!(
        refusal(outcome),
        ClinicalError::PlanItemAlreadyCompleted
    ));
    assert_eq!(item_status(&books, &item), "accepted");
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM chart_event"), events);
    assert_eq!(estimate_count(&books), estimates);
    assert_eq!(failed_audits(&books, "decline_plan_item"), 1);
}

#[test]
fn declining_a_declined_item_is_refused_and_stores_neither_a_decision_nor_an_estimate() {
    let books = covered_books();
    let item = planned_item(&books);
    decline(&books, "decline", &item, None, None).unwrap();
    let outcome = decline(&books, "again", &item, Some("again"), None);
    assert!(matches!(
        refusal(outcome),
        ClinicalError::PlanItemNotDeclinable
    ));
    assert_eq!(decision_rows(&books, &item).len(), 1);
    assert_eq!(estimate_count(&books), 1);
    assert_eq!(failed_audits(&books, "decline_plan_item"), 1);
}

#[test]
fn deciding_an_item_on_a_superseded_version_is_refused_for_accept_and_decline() {
    let books = books();
    let first = first_version(&books, &books.chart_id);
    let old_item = item_of(&books, &first);
    let plan_id = only_plan_id(&books);
    save(
        &books,
        "second",
        PlanTarget::ExistingPlan { plan_id: &plan_id },
        "Option B",
        CODE,
    );
    assert!(matches!(
        refusal(decline(&books, "decline", &old_item, None, None)),
        ClinicalError::PlanVersionSuperseded
    ));
    assert!(matches!(
        refusal(accept(&books, "accept", &old_item)),
        ClinicalError::PlanVersionSuperseded
    ));
    assert_eq!(item_status(&books, &old_item), "proposed");
}

#[test]
fn declining_an_unknown_plan_item_is_refused() {
    let books = books();
    let outcome = decline(&books, "decline", "missing", None, None);
    assert!(matches!(refusal(outcome), ClinicalError::UnknownPlanItem));
}

#[test]
fn replaying_the_plan_stream_rebuilds_every_decision_row_with_its_reason_follow_up_and_estimate() {
    let books = covered_books();
    let item = planned_item(&books);
    let plan_id = only_plan_id(&books);
    decline(
        &books,
        "decline",
        &item,
        Some("finances"),
        Some("2027-03-01"),
    )
    .unwrap();
    assert_stored_plan_matches_replay(&books, &plan_id, "declining");
    accept(&books, "accept", &item).unwrap();
    assert_stored_plan_matches_replay(&books, &plan_id, "accepting after a decline");
    decline(&books, "decline-again", &item, None, None).unwrap();
    assert_stored_plan_matches_replay(&books, &plan_id, "declining after an accept");
    let stored = plans::stored_plan(&books.db, &READER, &plan_id)
        .unwrap()
        .unwrap();
    let decisions = &stored.versions[0].items[0].acceptances;
    assert_eq!(
        decisions
            .iter()
            .map(|decision| (
                decision.decision.as_str(),
                decision.reason.as_deref(),
                decision.follow_up_on.as_deref(),
                decision.estimate_id.is_some()
            ))
            .collect::<Vec<_>>(),
        vec![
            ("declined", Some("finances"), Some("2027-03-01"), true),
            ("accepted", None, None, true),
            ("declined", None, None, true),
        ]
    );
}

#[derive(Clone, Copy)]
enum Decide {
    Accept,
    Decline,
}

#[test]
fn a_decision_stores_the_estimate_it_computed_under_its_own_command() {
    for decide in [Decide::Accept, Decide::Decline] {
        let books = covered_books();
        let item = planned_item(&books);
        match decide {
            Decide::Accept => accept(&books, "decide", &item).unwrap(),
            Decide::Decline => decline(&books, "decide", &item, None, None).unwrap(),
        };
        let estimate_id = decision_rows(&books, &item)[0].3.clone().unwrap();
        type Stored = (
            i64,
            i64,
            i64,
            i64,
            i64,
            String,
            Option<String>,
            String,
            String,
        );
        let stored: Stored = books
            .db
            .conn()
            .query_row(
                "SELECT fee_cents, writeoff_cents, insurer_cents, patient_cents, allowed_cents, \
                        service_date, provider_id, office_id, procedure_code_id \
                 FROM estimate WHERE id = ?1",
                [&estimate_id],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                        row.get(6)?,
                        row.get(7)?,
                        row.get(8)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(
            stored,
            (
                PRACTICE_FEE,
                WRITEOFF_CENTS,
                INSURER_CENTS,
                PATIENT_CENTS,
                ALLOWED_CENTS,
                TODAY.to_string(),
                None,
                PRAKARI_OFFICE.to_string(),
                CODE.to_string()
            )
        );
        let commands: (String, String, String) = books
            .db
            .conn()
            .query_row(
                "SELECT estimate.command_id, event.command_id, \
                        json_extract(event.payload, '$.estimate_id') \
                 FROM estimate, chart_event event \
                 WHERE event.type IN ('item_accepted', 'item_declined')",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(commands.0, commands.1);
        assert_eq!(commands.2, estimate_id);
        assert_eq!(estimate_count(&books), 1);
        assert_eq!(
            count(
                &books.db,
                "SELECT COUNT(*) FROM audit_event WHERE action = 'store_estimate'"
            ),
            0
        );
    }
}

#[test]
fn a_decision_without_coverage_succeeds_and_leaves_the_estimate_id_null() {
    let books = books();
    let item = planned_item(&books);
    accept(&books, "accept", &item).unwrap();
    assert_eq!(
        decision_rows(&books, &item),
        vec![("accepted".to_string(), None, None, None)]
    );
    assert_eq!(estimate_count(&books), 0);
}

#[test]
fn a_decision_on_an_item_with_no_catalog_fee_succeeds_and_leaves_the_estimate_id_null() {
    let books = covered_books();
    execute(
        &books.db,
        "UPDATE fee SET amount_cents = NULL WHERE fee_schedule_id = ?1 AND procedure_code_id = ?2",
        [PRACTICE_SCHEDULE, CODE],
    );
    let item = planned_item(&books);
    decline(&books, "decline", &item, None, None).unwrap();
    assert_eq!(item_status(&books, &item), "declined");
    assert_eq!(decision_rows(&books, &item)[0].3, None);
    assert_eq!(estimate_count(&books), 0);
}

#[test]
fn a_decision_whose_allowed_schedule_lacks_the_code_succeeds_with_no_estimate() {
    let books = covered_books();
    execute(
        &books.db,
        "UPDATE fee SET amount_cents = NULL WHERE fee_schedule_id = ?1",
        [ALLOWED_SCHEDULE],
    );
    let item = planned_item(&books);
    accept(&books, "accept", &item).unwrap();
    assert_eq!(item_status(&books, &item), "accepted");
    assert_eq!(decision_rows(&books, &item)[0].3, None);
}

const COVERAGE_WINDOWS: [(&str, &str, Option<&str>, bool); 4] = [
    ("secondary", "2020-01-01", None, false),
    ("primary", "2026-11-04", None, false),
    ("primary", "2020-01-01", Some("2026-11-03"), false),
    ("primary", "2020-01-01", Some("2026-11-04"), true),
];

#[test]
fn only_a_primary_coverage_active_on_the_office_day_gives_the_decision_an_estimate() {
    for (ordinal, from, to, stores) in COVERAGE_WINDOWS {
        let books = books();
        insert_decision_coverage(&books, &books.chart_id, ordinal, from, to, Some(80));
        let item = planned_item(&books);
        accept(&books, "accept", &item).unwrap();
        assert_eq!(
            decision_rows(&books, &item)[0].3.is_some(),
            stores,
            "{ordinal} {from} {to:?}"
        );
    }
}

#[test]
fn another_charts_coverage_gives_the_decision_no_estimate() {
    let books = books();
    let (_, other_chart) = other_patient_chart(&books);
    insert_decision_coverage(
        &books,
        &other_chart,
        "primary",
        "2020-01-01",
        None,
        Some(80),
    );
    let item = planned_item(&books);
    accept(&books, "accept", &item).unwrap();
    assert_eq!(decision_rows(&books, &item)[0].3, None);
}

#[test]
fn unknown_coverage_terms_store_an_estimate_with_no_payer_split() {
    let books = books();
    insert_decision_coverage(&books, &books.chart_id, "primary", "2020-01-01", None, None);
    let item = planned_item(&books);
    accept(&books, "accept", &item).unwrap();
    let estimate_id = decision_rows(&books, &item)[0].3.clone().unwrap();
    let split: (i64, Option<i64>, Option<i64>) = books
        .db
        .conn()
        .query_row(
            "SELECT writeoff_cents, insurer_cents, patient_cents FROM estimate WHERE id = ?1",
            [&estimate_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(split, (WRITEOFF_CENTS, None, None));
}

#[test]
fn a_decision_without_plan_write_is_denied_and_writes_nothing() {
    let books = books();
    let item = planned_item(&books);
    insert_user(&books.db, NO_PLAN_WRITE_USER, "Reader");
    create_role(&books.db, "no-plan", "No plan", &[Permission::ChartView]);
    assign_role(&books.db, NO_PLAN_WRITE_USER, "no-plan", None);
    let events = count(&books.db, "SELECT COUNT(*) FROM chart_event");
    for outcome in [
        plans::decline_plan_item(
            &books.db,
            &request_by(NO_PLAN_WRITE_USER, "decline", "decline"),
            &item,
            None,
            None,
            &ExpectedFigures::default(),
        ),
        plans::accept_plan_item(
            &books.db,
            &request_by(NO_PLAN_WRITE_USER, "accept", "accept"),
            &item,
            &ExpectedFigures::default(),
        ),
    ] {
        assert!(matches!(
            outcome,
            Err(CommandError::Forbidden {
                permission: Permission::PlanWrite
            })
        ));
    }
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM chart_event"), events);
    assert_eq!(item_status(&books, &item), "proposed");
    let denied: Vec<(String, String)> = books
        .db
        .conn()
        .prepare(
            "SELECT action, permission FROM audit_event \
             WHERE outcome = 'denied' AND user_id = ?1 ORDER BY position",
        )
        .unwrap()
        .query_map([NO_PLAN_WRITE_USER], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        denied,
        vec![
            ("decline_plan_item".to_string(), "plan.write".to_string()),
            ("accept_plan_item".to_string(), "plan.write".to_string()),
        ]
    );
}

fn decision_plan(books: &Books) -> [String; 4] {
    for (code, text, fee) in [
        (SECOND_DECISION_CODE, "T0003", SECOND_DECISION_FEE),
        (THIRD_DECISION_CODE, "T0004", THIRD_DECISION_FEE),
    ] {
        insert_code(&books.db, code, text);
        insert_fee(&books.db, PRACTICE_SCHEDULE, code, Some(fee));
    }
    let slots = [
        (CODE, 1),
        (SECOND_DECISION_CODE, 1),
        (THIRD_DECISION_CODE, 1),
        (CODE, 2),
    ];
    let items = slots.map(|(procedure_code_id, phase)| PlannedItem {
        procedure_code_id,
        phase,
        target: None,
        material: None,
        alloy: None,
    });
    let version = plans::save_plan_version(
        &books.db,
        &request("decision-plan", "decision-plan"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &books.chart_id,
            },
            label: "Decisions",
            items: &items,
        },
    )
    .unwrap()
    .version_id;
    slots.map(|(code, phase)| {
        books
            .db
            .conn()
            .query_row(
                "SELECT id FROM treatment_plan_item \
                 WHERE version_id = ?1 AND procedure_code_id = ?2 AND phase = ?3",
                rusqlite::params![version, code, phase],
                |row| row.get(0),
            )
            .unwrap()
    })
}

#[test]
fn unaccepted_cents_totals_proposed_and_declined_items_and_skips_accepted_and_completed_ones() {
    let books = books();
    let [_, declined, accepted, declined_then_completed] = decision_plan(&books);
    assert_eq!(
        summary_plan(&books).unaccepted_cents,
        PRACTICE_FEE + SECOND_DECISION_FEE + THIRD_DECISION_FEE + PRACTICE_FEE
    );
    decline(&books, "decline", &declined, None, None).unwrap();
    accept(&books, "accept", &accepted).unwrap();
    decline(&books, "decline-last", &declined_then_completed, None, None).unwrap();
    complete_for(
        &books,
        "complete",
        &books.chart_id,
        Some(&declined_then_completed),
    )
    .unwrap();
    assert_eq!(
        summary_plan(&books).unaccepted_cents,
        PRACTICE_FEE + SECOND_DECISION_FEE
    );
}

#[test]
fn the_summary_item_shows_its_latest_decision_with_reason_follow_up_and_office_day() {
    let books = books();
    let [first, second, _, _] = decision_plan(&books);
    decline(
        &books,
        "decline",
        &first,
        Some("finances"),
        Some("2027-03-01"),
    )
    .unwrap();
    let plan = summary_plan(&books);
    assert_eq!(
        summary_item(&plan, &first).decision,
        Some(prakari::chart_summary::SummaryDecision {
            decision: "declined".to_string(),
            reason: Some("finances".to_string()),
            follow_up_on: Some(date("2027-03-01")),
            decided_on: date(TODAY),
        })
    );
    assert_eq!(summary_item(&plan, &second).decision, None);
    accept(&books, "accept", &first).unwrap();
    let plan = summary_plan(&books);
    assert_eq!(
        summary_item(&plan, &first).decision,
        Some(prakari::chart_summary::SummaryDecision {
            decision: "accepted".to_string(),
            reason: None,
            follow_up_on: None,
            decided_on: date(TODAY),
        })
    );
}

#[test]
fn a_decision_made_in_the_evening_is_dated_the_office_day_not_the_utc_day() {
    let books = books();
    let item = planned_item(&books);
    accept(&books, "accept", &item).unwrap();
    let recorded_at: String = books
        .db
        .conn()
        .query_row(
            "SELECT recorded_at FROM chart_event WHERE type = 'item_accepted'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(recorded_at, "2026-11-04T02:00:00.000Z");
    let plan = summary_plan(&books);
    assert_eq!(
        summary_item(&plan, &item)
            .decision
            .as_ref()
            .unwrap()
            .decided_on,
        date(TODAY)
    );
}

#[test]
fn allowed_actions_follow_the_transition_table_for_each_item_state() {
    let books = books();
    let [proposed, declined, accepted, completed] = decision_plan(&books);
    decline(&books, "decline", &declined, None, None).unwrap();
    accept(&books, "accept", &accepted).unwrap();
    accept(&books, "accept-last", &completed).unwrap();
    complete_for(&books, "complete", &books.chart_id, Some(&completed)).unwrap();
    let plan = summary_plan(&books);
    assert_eq!(
        summary_item(&plan, &proposed).allowed_actions,
        vec![
            PlanItemAction::Accept,
            PlanItemAction::Decline,
            PlanItemAction::Refer
        ]
    );
    assert_eq!(
        summary_item(&plan, &declined).allowed_actions,
        vec![PlanItemAction::Accept, PlanItemAction::Refer]
    );
    assert_eq!(
        summary_item(&plan, &accepted).allowed_actions,
        vec![PlanItemAction::Decline, PlanItemAction::Refer]
    );
    assert_eq!(
        summary_item(&plan, &completed).allowed_actions,
        Vec::<PlanItemAction>::new()
    );
}

#[test]
fn the_summary_offers_refer_or_unrefer_from_the_stored_flag_in_every_item_state() {
    let books = books();
    let [proposed, declined, accepted, completed] = decision_plan(&books);
    set_referred(&books, "refer-declined", &declined, true).unwrap();
    set_referred(&books, "refer-completed", &completed, true).unwrap();
    decline(&books, "decline", &declined, None, None).unwrap();
    accept(&books, "accept", &accepted).unwrap();
    accept(&books, "accept-last", &completed).unwrap();
    complete_for(&books, "complete", &books.chart_id, Some(&completed)).unwrap();
    let plan = summary_plan(&books);
    let proposed_item = summary_item(&plan, &proposed);
    let declined_item = summary_item(&plan, &declined);
    let accepted_item = summary_item(&plan, &accepted);
    let completed_item = summary_item(&plan, &completed);
    assert_eq!(
        (
            proposed_item.code.as_str(),
            proposed_item.phase,
            proposed_item.status.as_str(),
            proposed_item.completed_on,
            proposed_item.allowed_actions.clone(),
            stored_referred(&books, &proposed)
        ),
        (
            "T0002",
            1,
            "proposed",
            None,
            vec![
                PlanItemAction::Accept,
                PlanItemAction::Decline,
                PlanItemAction::Refer
            ],
            false
        )
    );
    assert_eq!(
        (
            declined_item.code.as_str(),
            declined_item.phase,
            declined_item.status.as_str(),
            declined_item.completed_on,
            declined_item.allowed_actions.clone(),
            stored_referred(&books, &declined)
        ),
        (
            "T0003",
            1,
            "declined",
            None,
            vec![PlanItemAction::Accept, PlanItemAction::Unrefer],
            true
        )
    );
    assert_eq!(
        (
            accepted_item.code.as_str(),
            accepted_item.phase,
            accepted_item.status.as_str(),
            accepted_item.completed_on,
            accepted_item.allowed_actions.clone(),
            stored_referred(&books, &accepted)
        ),
        (
            "T0004",
            1,
            "accepted",
            None,
            vec![PlanItemAction::Decline, PlanItemAction::Refer],
            false
        )
    );
    assert_eq!(
        (
            completed_item.code.as_str(),
            completed_item.phase,
            completed_item.status.as_str(),
            completed_item.completed_on,
            completed_item.allowed_actions.clone(),
            stored_referred(&books, &completed)
        ),
        (
            "T0002",
            2,
            "accepted",
            Some(date(TODAY)),
            Vec::<PlanItemAction>::new(),
            true
        )
    );
}

#[test]
fn the_summary_estimate_is_the_split_the_decision_stores_on_the_fee_the_summary_prices() {
    let books = covered_books();
    execute(
        &books.db,
        "INSERT INTO fee (fee_schedule_id, procedure_code_id, provider_id, effective_from, amount_cents) \
         VALUES (?1, ?2, ?3, '2020-01-01', 7777)",
        [PRACTICE_SCHEDULE, CODE, PRAKARI_PROVIDER],
    );
    let item = planned_item(&books);
    let plan = summary_plan(&books);
    let shown = &plan.items[0];
    let estimate = shown.estimate.unwrap();
    assert_eq!(shown.fee_cents, Some(PRACTICE_FEE));
    assert_eq!(
        (
            estimate.writeoff_cents,
            estimate.insurer_cents,
            estimate.patient_cents
        ),
        (WRITEOFF_CENTS, INSURER_CENTS, PATIENT_CENTS)
    );
    accept(&books, "accept", &item).unwrap();
    let stored: (i64, i64, i64, i64) = books
        .db
        .conn()
        .query_row(
            "SELECT fee_cents, writeoff_cents, insurer_cents, patient_cents FROM estimate",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(
        stored,
        (
            shown.fee_cents.unwrap(),
            estimate.writeoff_cents,
            estimate.insurer_cents,
            estimate.patient_cents
        )
    );
}

#[test]
fn the_summary_estimate_is_self_pay_without_coverage() {
    let books = books();
    planned_item(&books);
    let item = &summary_plan(&books).items[0];
    assert_eq!(
        item.estimate,
        Some(prakari::coverage::PayerAmounts {
            writeoff_cents: 0,
            insurer_cents: 0,
            patient_cents: PRACTICE_FEE,
        })
    );
    assert_eq!(item.estimate_basis, Some(prakari::coverage::Basis::SelfPay));
}

#[test]
fn the_summary_estimate_is_absent_without_a_catalog_fee() {
    let books = covered_books();
    execute(
        &books.db,
        "UPDATE fee SET amount_cents = NULL WHERE fee_schedule_id = ?1 AND procedure_code_id = ?2",
        [PRACTICE_SCHEDULE, CODE],
    );
    planned_item(&books);
    let plan = summary_plan(&books);
    assert_eq!(
        (plan.items[0].fee_cents, plan.items[0].estimate),
        (None, None)
    );
}

#[test]
fn the_summary_estimate_is_absent_when_the_coverage_terms_are_unknown() {
    let books = books();
    insert_decision_coverage(&books, &books.chart_id, "primary", "2020-01-01", None, None);
    planned_item(&books);
    let plan = summary_plan(&books);
    assert_eq!(
        (plan.items[0].fee_cents, plan.items[0].estimate),
        (Some(PRACTICE_FEE), None)
    );
}

#[test]
fn the_summary_estimate_uses_only_the_primary_coverage_active_on_the_office_day() {
    for (ordinal, from, to, shown) in COVERAGE_WINDOWS {
        let books = books();
        insert_decision_coverage(&books, &books.chart_id, ordinal, from, to, Some(80));
        planned_item(&books);
        let item = &summary_plan(&books).items[0];
        let insured = item.estimate.is_some()
            && item.estimate_basis != Some(prakari::coverage::Basis::SelfPay);
        assert_eq!(insured, shown, "{ordinal} {from} {to:?}");
        if !shown {
            assert_eq!(
                item.estimate,
                Some(prakari::coverage::PayerAmounts {
                    writeoff_cents: 0,
                    insurer_cents: 0,
                    patient_cents: PRACTICE_FEE,
                })
            );
            assert_eq!(item.estimate_basis, Some(prakari::coverage::Basis::SelfPay));
        }
    }
}

#[test]
fn the_summary_estimate_ignores_another_charts_coverage() {
    let books = books();
    let (_, other_chart) = other_patient_chart(&books);
    insert_decision_coverage(
        &books,
        &other_chart,
        "primary",
        "2020-01-01",
        None,
        Some(80),
    );
    planned_item(&books);
    let item = &summary_plan(&books).items[0];
    assert_eq!(
        item.estimate,
        Some(prakari::coverage::PayerAmounts {
            writeoff_cents: 0,
            insurer_cents: 0,
            patient_cents: PRACTICE_FEE,
        })
    );
    assert_eq!(item.estimate_basis, Some(prakari::coverage::Basis::SelfPay));
}

#[test]
fn the_summary_hides_the_estimate_without_patient_view_but_keeps_decisions_and_actions() {
    let books = covered_books();
    let item = planned_item(&books);
    decline(&books, "decline", &item, Some("finances"), None).unwrap();
    for (user, permissions, sees_estimate) in [
        (CHART_ONLY_USER, vec![Permission::ChartView], false),
        (
            CHART_AND_PATIENT_USER,
            vec![Permission::ChartView, Permission::PatientView],
            true,
        ),
    ] {
        insert_user(&books.db, user, user);
        create_role(&books.db, user, user, &permissions);
        assign_role(&books.db, user, user, None);
        let reader = prakari::commands::Reader { user_id: user };
        let plan = prakari::chart_summary::chart_summary(&books.db, &reader, &books.chart_id)
            .unwrap()
            .plan
            .unwrap();
        let shown = &plan.items[0];
        assert_eq!(shown.estimate.is_some(), sees_estimate, "{user}");
        assert_eq!(shown.decision.as_ref().unwrap().decision, "declined");
        assert_eq!(
            shown.allowed_actions,
            vec![PlanItemAction::Accept, PlanItemAction::Refer]
        );
        assert_eq!(shown.fee_cents, Some(PRACTICE_FEE));
    }
}

const ESTIMATE_NOTE: &str = "Figured from the plan's one coinsurance rate, its deductible and annual max, after what is on file as used in the benefit year from Jan 1, 2026. The payer's EOB decides.";
const CLAIM_ESTIMATE_NOTE: &str = "Figured from the plan's one coinsurance rate, its deductible and annual max, after what is on file as used in the benefit year. The payer's EOB decides.";
const TERMS_UNKNOWN_NOTE: &str = "The plan's deductible, coinsurance or annual max is not on file.";
const NO_COVERAGE_NOTE: &str = "No coverage on file for this date.";
const NO_FEE_NOTE: &str = "No fee for this code in the fee schedule in use.";
const NO_ALLOWED_FEE_NOTE: &str = "The plan's allowed-fee schedule has no fee for this code.";

#[test]
fn the_summary_estimate_basis_is_estimate_with_the_plan_rules_sentence_when_the_single_rate_was_applied()
 {
    let books = covered_books();
    planned_item(&books);
    let shown = &summary_plan(&books).items[0];
    let estimate = shown.estimate.unwrap();
    assert_eq!(
        (
            estimate.writeoff_cents,
            estimate.insurer_cents,
            estimate.patient_cents
        ),
        (WRITEOFF_CENTS, INSURER_CENTS, PATIENT_CENTS)
    );
    assert_eq!(shown.fee_cents, Some(PRACTICE_FEE));
    assert_ne!(shown.fee_cents, Some(estimate.patient_cents));
    let basis = shown.estimate_basis.as_ref().unwrap();
    assert_eq!(basis.kind(), "estimate");
    assert_eq!(basis.note(), ESTIMATE_NOTE);
}

#[test]
fn the_summary_estimate_basis_is_unknown_naming_the_terms_when_the_coverage_terms_are_unknown() {
    let books = books();
    insert_decision_coverage(&books, &books.chart_id, "primary", "2020-01-01", None, None);
    planned_item(&books);
    let shown = &summary_plan(&books).items[0];
    assert_eq!(shown.fee_cents, Some(PRACTICE_FEE));
    assert_eq!(shown.estimate, None);
    let basis = shown.estimate_basis.as_ref().unwrap();
    assert_eq!(basis.kind(), "unknown");
    assert_eq!(basis.note(), TERMS_UNKNOWN_NOTE);
    assert_ne!(basis.note(), NO_COVERAGE_NOTE);
    assert_ne!(basis.note(), NO_FEE_NOTE);
}

const SELF_PAY_NOTE: &str = "No insurance coverage on file for this date; full fee is the patient's.";

#[test]
fn the_summary_estimate_basis_is_self_pay_with_fee_or_no_coverage_without_fee() {
    let books = books();
    planned_item(&books);
    let shown = &summary_plan(&books).items[0];
    assert_eq!(shown.fee_cents, Some(PRACTICE_FEE));
    assert_eq!(
        shown.estimate,
        Some(prakari::coverage::PayerAmounts {
            writeoff_cents: 0,
            insurer_cents: 0,
            patient_cents: PRACTICE_FEE,
        })
    );
    let basis = shown.estimate_basis.as_ref().unwrap();
    assert_eq!(basis.kind(), "self_pay");
    assert_eq!(basis.note(), SELF_PAY_NOTE);
    assert_ne!(basis.note(), NO_FEE_NOTE);

    execute(
        &books.db,
        "UPDATE fee SET amount_cents = NULL WHERE fee_schedule_id = ?1 AND procedure_code_id = ?2",
        [PRACTICE_SCHEDULE, CODE],
    );
    let no_fee_shown = &summary_plan(&books).items[0];
    assert_eq!(no_fee_shown.fee_cents, None);
    assert_eq!(no_fee_shown.estimate, None);
    let no_fee_basis = no_fee_shown.estimate_basis.as_ref().unwrap();
    assert_eq!(no_fee_basis.kind(), "unknown");
    assert_eq!(no_fee_basis.note(), NO_COVERAGE_NOTE);
}

#[test]
fn the_summary_estimate_basis_is_unknown_naming_no_fee_without_a_catalog_fee() {
    let books = covered_books();
    execute(
        &books.db,
        "UPDATE fee SET amount_cents = NULL WHERE fee_schedule_id = ?1 AND procedure_code_id = ?2",
        [PRACTICE_SCHEDULE, CODE],
    );
    planned_item(&books);
    let shown = &summary_plan(&books).items[0];
    assert_eq!(shown.fee_cents, None);
    assert_eq!(shown.estimate, None);
    let basis = shown.estimate_basis.as_ref().unwrap();
    assert_eq!(basis.kind(), "unknown");
    assert_eq!(basis.note(), NO_FEE_NOTE);
    assert_ne!(basis.note(), NO_COVERAGE_NOTE);
    assert_ne!(basis.note(), NO_ALLOWED_FEE_NOTE);
}

#[test]
fn the_summary_estimate_basis_is_unknown_naming_the_allowed_schedule_when_it_lacks_the_code() {
    let books = covered_books();
    execute(
        &books.db,
        "DELETE FROM fee WHERE fee_schedule_id = ?1 AND procedure_code_id = ?2",
        [ALLOWED_SCHEDULE, CODE],
    );
    planned_item(&books);
    let shown = &summary_plan(&books).items[0];
    assert_eq!(shown.fee_cents, Some(PRACTICE_FEE));
    assert_eq!(shown.estimate, None);
    let basis = shown.estimate_basis.as_ref().unwrap();
    assert_eq!(basis.kind(), "unknown");
    assert_eq!(basis.note(), NO_ALLOWED_FEE_NOTE);
    assert_ne!(basis.note(), NO_FEE_NOTE);
    assert_ne!(basis.note(), TERMS_UNKNOWN_NOTE);
}

#[test]
fn the_summary_estimate_basis_is_absent_without_patient_view() {
    let books = covered_books();
    planned_item(&books);
    for (user, permissions, sees_estimate) in [
        (CHART_ONLY_USER, vec![Permission::ChartView], false),
        (
            CHART_AND_PATIENT_USER,
            vec![Permission::ChartView, Permission::PatientView],
            true,
        ),
    ] {
        insert_user(&books.db, user, user);
        create_role(&books.db, user, user, &permissions);
        assign_role(&books.db, user, user, None);
        let reader = prakari::commands::Reader { user_id: user };
        let shown = &prakari::chart_summary::chart_summary(&books.db, &reader, &books.chart_id)
            .unwrap()
            .plan
            .unwrap()
            .items[0];
        assert_eq!(shown.fee_cents, Some(PRACTICE_FEE), "{user}");
        assert_eq!(shown.estimate.is_some(), sees_estimate, "{user}");
        assert_eq!(shown.estimate_basis.is_some(), sees_estimate, "{user}");
        if sees_estimate {
            let basis = shown.estimate_basis.as_ref().unwrap();
            assert_eq!(basis.kind(), "estimate");
            assert_eq!(basis.note(), ESTIMATE_NOTE);
            assert_eq!(shown.estimate.unwrap().patient_cents, PATIENT_CENTS);
        } else {
            assert_eq!(shown.estimate, None);
            assert_eq!(shown.estimate_basis, None);
        }
    }
}

const UNAPPLIED_PAYER_FUNDS: &str = "01JA0000000000000000000940";
const BANK: &str = "01JA0000000000000000000941";
const SECOND_CARRIER: &str = "01JA0000000000000000000942";
const SECOND_PLAN: &str = "01JA0000000000000000000943";
const SECOND_COVERAGE: &str = "01JA0000000000000000000944";
const EOB_ALLOWED_CENTS: i64 = 7_500;
const EOB_WRITE_OFF_CENTS: i64 = 3_100;
const EOB_PAID_CENTS: i64 = 4_300;
const EOB_PATIENT_CENTS: i64 = 2_600;
const SECOND_EOB_WRITE_OFF_CENTS: i64 = 3_300;
const SECOND_EOB_PAID_CENTS: i64 = 900;
const SECOND_EOB_PATIENT_CENTS: i64 = 1_500;
const FIRST_EOB: (i64, i64, i64) = (EOB_WRITE_OFF_CENTS, EOB_PAID_CENTS, EOB_PATIENT_CENTS);

fn eob_books(with_second_payer: bool) -> Books {
    let books = covered_books();
    for (id, role) in [
        (UNAPPLIED_PAYER_FUNDS, "unapplied_payer_funds"),
        (BANK, "bank"),
    ] {
        execute(
            &books.db,
            "INSERT INTO account (id, practice_id, role, name) VALUES (?1, ?2, ?3, ?3)",
            [id, PRAKARI_PRACTICE, role],
        );
    }
    file_billing_identifiers(&books.db);
    execute(
        &books.db,
        "UPDATE person SET birth_date = '1990-05-17', street = '1 Old Road', city = 'Boulder', \
                region = 'CO', postal_code = '80301' WHERE id = ?1",
        [&books.person_id],
    );
    if with_second_payer {
        execute(
            &books.db,
            "INSERT INTO carrier (id, practice_id, name) VALUES (?1, ?2, 'Aetna')",
            [SECOND_CARRIER, PRAKARI_PRACTICE],
        );
        execute(
            &books.db,
            "INSERT INTO insurance_plan \
             (id, practice_id, carrier_id, name, allowed_fee_schedule_id, deductible_kind, \
              deductible_cents, coinsurance_kind, coinsurance_percent, annual_max_kind) \
             VALUES (?1, ?2, ?3, 'Aetna PPO', ?4, 'amount', 0, 'percent', 50, 'unlimited')",
            [
                SECOND_PLAN,
                PRAKARI_PRACTICE,
                SECOND_CARRIER,
                ALLOWED_SCHEDULE,
            ],
        );
        execute(
            &books.db,
            "INSERT INTO coverage \
             (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, \
              ordinal, effective_from, member_id) \
             VALUES (?1, ?2, ?3, ?4, 'self', 'secondary', '2020-01-01', 'MEMBER-2')",
            [
                SECOND_COVERAGE,
                &books.chart_id,
                SECOND_PLAN,
                &books.person_id,
            ],
        );
    }
    books
}

fn submitted_claim_for(books: &Books, key: &str, plan_item_id: Option<&str>) -> (String, String) {
    let procedure_id = complete_for(books, key, &books.chart_id, plan_item_id).unwrap();
    charges::post_charge(
        &books.db,
        &request(&format!("{key}-charge"), "hash"),
        &procedure_id,
    )
    .unwrap();
    let claim_id = claims::create_claim(
        &books.db,
        &request(&format!("{key}-claim"), "hash"),
        &claims::NewClaim {
            chart_id: &books.chart_id,
            coverage_id: DECISION_COVERAGE,
            procedure_ids: &[&procedure_id],
        },
    )
    .unwrap();
    claims::submit_claim_paper(
        &books.db,
        &request(&format!("{key}-submit"), "hash"),
        &claim_id,
    )
    .unwrap();
    (procedure_id, claim_id)
}

fn post_eob_for(
    books: &Books,
    key: &str,
    claim_id: &str,
    procedure_id: &str,
    amounts: (i64, i64, i64),
) {
    post_eob_leaving_open(books, key, claim_id, procedure_id, amounts, 0);
}

fn post_eob_leaving_open(
    books: &Books,
    key: &str,
    claim_id: &str,
    procedure_id: &str,
    amounts: (i64, i64, i64),
    open_cents: i64,
) {
    let (write_off_cents, insurer_cents, patient_cents) = amounts;
    claims::post_eob(
        &books.db,
        &request(key, key),
        &claims::NewEob {
            claim_id,
            office_id: PRAKARI_OFFICE,
            payment: claims::EobPayment::NewReceipt(claims::InsurerPaymentMethod::Check),
            lines: &[claims::EobLine {
                procedure_id,
                allowed_cents: EOB_ALLOWED_CENTS,
                write_off_cents,
                insurer_cents,
                patient_cents,
                open_cents,
                reason_codes: &[],
            }],
        },
    )
    .unwrap();
}

fn figures(shown: &prakari::chart_summary::SummaryPlanItem) -> (i64, i64, i64) {
    let amounts = shown.estimate.unwrap();
    (
        amounts.writeoff_cents,
        amounts.insurer_cents,
        amounts.patient_cents,
    )
}

#[test]
fn after_post_eob_the_completed_items_figures_are_the_eobs_and_the_basis_is_from_eob() {
    let books = eob_books(false);
    let item = planned_item(&books);
    let (procedure_id, claim_id) = submitted_claim_for(&books, "item", Some(&item));
    post_eob_for(&books, "eob", &claim_id, &procedure_id, FIRST_EOB);
    let plan = summary_plan(&books);
    let shown = summary_item(&plan, &item);
    assert_eq!(figures(shown), FIRST_EOB);
    let basis = shown.estimate_basis.as_ref().unwrap();
    assert_eq!(basis.kind(), "from_eob");
    assert_eq!(basis.note(), "From the Delta EOB.");
}

#[test]
fn while_a_follow_claim_is_open_the_from_eob_note_says_a_second_payer_is_still_open() {
    let books = eob_books(true);
    let item = planned_item(&books);
    let (procedure_id, claim_id) = submitted_claim_for(&books, "item", Some(&item));
    post_eob_for(&books, "eob", &claim_id, &procedure_id, FIRST_EOB);
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM claim WHERE follows_claim_id IS NOT NULL AND status = 'created'"
        ),
        1
    );
    let plan = summary_plan(&books);
    let shown = summary_item(&plan, &item);
    assert_eq!(figures(shown), FIRST_EOB);
    let basis = shown.estimate_basis.as_ref().unwrap();
    assert_eq!(basis.kind(), "from_eob");
    assert_eq!(
        basis.note(),
        "From the Delta EOB; a second payer is still open."
    );
}

#[test]
fn once_the_second_payers_eob_is_posted_its_figures_replace_the_first_and_the_note_names_that_carrier()
 {
    let books = eob_books(true);
    let item = planned_item(&books);
    let (procedure_id, claim_id) = submitted_claim_for(&books, "item", Some(&item));
    post_eob_for(&books, "eob", &claim_id, &procedure_id, FIRST_EOB);
    let follow_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM claim WHERE follows_claim_id = ?1",
            [&claim_id],
            |row| row.get(0),
        )
        .unwrap();
    claims::submit_claim_paper(&books.db, &request("submit-follow", "hash"), &follow_id).unwrap();
    let second = (
        SECOND_EOB_WRITE_OFF_CENTS,
        SECOND_EOB_PAID_CENTS,
        SECOND_EOB_PATIENT_CENTS,
    );
    post_eob_for(&books, "follow-eob", &follow_id, &procedure_id, second);
    let plan = summary_plan(&books);
    let shown = summary_item(&plan, &item);
    assert_eq!(figures(shown), second);
    let basis = shown.estimate_basis.as_ref().unwrap();
    assert_eq!(basis.kind(), "from_eob");
    assert_eq!(basis.note(), "From the Aetna EOB.");
}

#[test]
fn an_adjudicated_claim_with_a_secondary_on_file_and_no_follow_claim_yet_says_a_second_payer_is_still_open()
 {
    let books = eob_books(true);
    let item = planned_item(&books);
    let (procedure_id, claim_id) = submitted_claim_for(&books, "item", Some(&item));
    claims::adjudicate_claim(
        &books.db,
        &request("adjudicate", "adjudicate"),
        &claim_id,
        &[claims::EobLine {
            procedure_id: &procedure_id,
            allowed_cents: EOB_ALLOWED_CENTS,
            write_off_cents: EOB_WRITE_OFF_CENTS,
            insurer_cents: EOB_PAID_CENTS,
            patient_cents: EOB_PATIENT_CENTS,
            open_cents: 0,
            reason_codes: &[],
        }],
    )
    .unwrap();
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM claim WHERE follows_claim_id IS NOT NULL"
        ),
        0
    );
    let plan = summary_plan(&books);
    let shown = summary_item(&plan, &item);
    assert_eq!(figures(shown), FIRST_EOB);
    assert_eq!(
        shown.estimate_basis.as_ref().unwrap().note(),
        "From the Delta EOB; a second payer is still open."
    );
}

#[test]
fn once_the_follow_claim_is_closed_the_note_names_the_carrier_and_no_longer_says_open() {
    let books = eob_books(true);
    let item = planned_item(&books);
    let (procedure_id, claim_id) = submitted_claim_for(&books, "item", Some(&item));
    post_eob_for(&books, "eob", &claim_id, &procedure_id, FIRST_EOB);
    let follow_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM claim WHERE follows_claim_id = ?1",
            [&claim_id],
            |row| row.get(0),
        )
        .unwrap();
    claims::close_claim(&books.db, &request("close-follow", "hash"), &follow_id).unwrap();
    let plan = summary_plan(&books);
    let shown = summary_item(&plan, &item);
    assert_eq!(figures(shown), FIRST_EOB);
    assert_eq!(
        shown.estimate_basis.as_ref().unwrap().note(),
        "From the Delta EOB."
    );
}

#[test]
fn a_primary_eob_that_leaves_nothing_closes_the_claim_with_no_follow_and_does_not_say_a_second_payer_is_open()
 {
    let books = eob_books(true);
    let item = planned_item(&books);
    let (procedure_id, claim_id) = submitted_claim_for(&books, "item", Some(&item));
    let nothing_left = (3_000, 7_000, 0);
    post_eob_for(&books, "eob", &claim_id, &procedure_id, nothing_left);
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM claim WHERE follows_claim_id IS NOT NULL"
        ),
        0
    );
    assert_eq!(
        count(
            &books.db,
            &format!(
                "SELECT COUNT(*) FROM claim WHERE id = '{claim_id}' AND status = 'closed' AND next_coverage_id IS NOT NULL"
            )
        ),
        1
    );
    let plan = summary_plan(&books);
    let shown = summary_item(&plan, &item);
    assert_eq!(figures(shown), nothing_left);
    assert_eq!(
        shown.estimate_basis.as_ref().unwrap().note(),
        "From the Delta EOB."
    );
}

const PARTIAL_EOB: (i64, i64, i64) = (EOB_WRITE_OFF_CENTS, EOB_PAID_CENTS, 1_600);
const PARTIAL_EOB_OPEN_CENTS: i64 = 1_000;

#[test]
fn a_partial_eob_says_part_of_the_line_is_still_open_and_stays_from_eob() {
    let books = eob_books(false);
    let item = planned_item(&books);
    let (procedure_id, claim_id) = submitted_claim_for(&books, "item", Some(&item));
    post_eob_leaving_open(
        &books,
        "eob",
        &claim_id,
        &procedure_id,
        PARTIAL_EOB,
        PARTIAL_EOB_OPEN_CENTS,
    );
    let plan = summary_plan(&books);
    let shown = summary_item(&plan, &item);
    assert_eq!(figures(shown), PARTIAL_EOB);
    let basis = shown.estimate_basis.as_ref().unwrap();
    assert_eq!(basis.kind(), "from_eob");
    assert_eq!(
        basis.note(),
        "From the Delta EOB; part of this line is still open."
    );
}

#[test]
fn a_partial_eob_with_a_second_payer_on_file_says_both_are_still_open() {
    let books = eob_books(true);
    let item = planned_item(&books);
    let (procedure_id, claim_id) = submitted_claim_for(&books, "item", Some(&item));
    post_eob_leaving_open(
        &books,
        "eob",
        &claim_id,
        &procedure_id,
        PARTIAL_EOB,
        PARTIAL_EOB_OPEN_CENTS,
    );
    let plan = summary_plan(&books);
    assert_eq!(
        summary_item(&plan, &item)
            .estimate_basis
            .as_ref()
            .unwrap()
            .note(),
        "From the Delta EOB; part of this line and a second payer are still open."
    );
}

#[test]
fn an_adjudicated_follow_claim_holds_its_write_off_while_the_note_says_only_part_of_the_line_is_open()
 {
    let books = eob_books(true);
    let item = planned_item(&books);
    let (procedure_id, claim_id) = submitted_claim_for(&books, "item", Some(&item));
    post_eob_for(&books, "eob", &claim_id, &procedure_id, FIRST_EOB);
    let follow_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM claim WHERE follows_claim_id = ?1",
            [&claim_id],
            |row| row.get(0),
        )
        .unwrap();
    claims::submit_claim_paper(&books.db, &request("submit-follow", "hash"), &follow_id).unwrap();
    let second = (
        SECOND_EOB_WRITE_OFF_CENTS,
        SECOND_EOB_PAID_CENTS,
        SECOND_EOB_PATIENT_CENTS - PARTIAL_EOB_OPEN_CENTS,
    );
    post_eob_leaving_open(
        &books,
        "follow-eob",
        &follow_id,
        &procedure_id,
        second,
        PARTIAL_EOB_OPEN_CENTS,
    );
    let cards = claims::patient_claims(&books.db, &READER, &books.patient_id)
        .unwrap()
        .claims;
    let follow = cards
        .iter()
        .find(|card| card.claim_id == follow_id)
        .unwrap();
    assert_eq!(follow.status, "adjudicated");
    assert_eq!(follow.held_write_off_cents, SECOND_EOB_WRITE_OFF_CENTS);
    let plan = summary_plan(&books);
    assert_eq!(
        summary_item(&plan, &item)
            .estimate_basis
            .as_ref()
            .unwrap()
            .note(),
        "From the Aetna EOB; part of this line is still open."
    );
}

#[test]
fn closing_a_partially_paid_claim_with_no_second_payer_drops_the_open_part_from_the_note() {
    let books = eob_books(false);
    let item = planned_item(&books);
    let (procedure_id, claim_id) = submitted_claim_for(&books, "item", Some(&item));
    post_eob_leaving_open(
        &books,
        "eob",
        &claim_id,
        &procedure_id,
        PARTIAL_EOB,
        PARTIAL_EOB_OPEN_CENTS,
    );
    claims::close_claim(&books.db, &request("close", "hash"), &claim_id).unwrap();
    let plan = summary_plan(&books);
    let shown = summary_item(&plan, &item);
    assert_eq!(figures(shown), PARTIAL_EOB);
    assert_eq!(
        shown.estimate_basis.as_ref().unwrap().note(),
        "From the Delta EOB."
    );
}

#[test]
fn closing_a_partially_paid_claim_with_a_second_payer_says_only_the_second_payer_is_open() {
    let books = eob_books(true);
    let item = planned_item(&books);
    let (procedure_id, claim_id) = submitted_claim_for(&books, "item", Some(&item));
    post_eob_leaving_open(
        &books,
        "eob",
        &claim_id,
        &procedure_id,
        PARTIAL_EOB,
        PARTIAL_EOB_OPEN_CENTS,
    );
    claims::close_claim(&books.db, &request("close", "hash"), &claim_id).unwrap();
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM claim WHERE follows_claim_id IS NOT NULL AND status = 'created'"
        ),
        1
    );
    let plan = summary_plan(&books);
    assert_eq!(
        summary_item(&plan, &item)
            .estimate_basis
            .as_ref()
            .unwrap()
            .note(),
        "From the Delta EOB; a second payer is still open."
    );
}

#[test]
fn before_any_eob_a_completed_item_with_a_submitted_claim_stays_an_estimate() {
    let books = eob_books(false);
    let item = planned_item(&books);
    submitted_claim_for(&books, "item", Some(&item));
    let plan = summary_plan(&books);
    let shown = summary_item(&plan, &item);
    assert_eq!(
        figures(shown),
        (WRITEOFF_CENTS, INSURER_CENTS, PATIENT_CENTS)
    );
    let basis = shown.estimate_basis.as_ref().unwrap();
    assert_eq!(basis.kind(), "estimate");
    assert_eq!(basis.note(), CLAIM_ESTIMATE_NOTE);
}

#[test]
fn an_eob_on_a_procedure_not_linked_to_the_item_leaves_the_item_an_estimate() {
    let books = eob_books(false);
    let item = planned_item(&books);
    submitted_claim_for(&books, "item", Some(&item));
    let (other_procedure_id, other_claim_id) = submitted_claim_for(&books, "other", None);
    post_eob_for(
        &books,
        "eob",
        &other_claim_id,
        &other_procedure_id,
        FIRST_EOB,
    );
    let plan = summary_plan(&books);
    let shown = summary_item(&plan, &item);
    assert_eq!(
        figures(shown),
        (WRITEOFF_CENTS, INSURER_CENTS, PATIENT_CENTS)
    );
    assert_eq!(shown.estimate_basis.as_ref().unwrap().kind(), "estimate");
}

#[test]
fn the_from_eob_figures_and_basis_are_absent_without_patient_view() {
    let books = eob_books(false);
    let item = planned_item(&books);
    let (procedure_id, claim_id) = submitted_claim_for(&books, "item", Some(&item));
    post_eob_for(&books, "eob", &claim_id, &procedure_id, FIRST_EOB);
    insert_user(&books.db, CHART_ONLY_USER, CHART_ONLY_USER);
    create_role(
        &books.db,
        CHART_ONLY_USER,
        CHART_ONLY_USER,
        &[Permission::ChartView],
    );
    assign_role(&books.db, CHART_ONLY_USER, CHART_ONLY_USER, None);
    let reader = prakari::commands::Reader {
        user_id: CHART_ONLY_USER,
    };
    let plan = prakari::chart_summary::chart_summary(&books.db, &reader, &books.chart_id)
        .unwrap()
        .plan
        .unwrap();
    let shown = summary_item(&plan, &item);
    assert_eq!(shown.estimate, None);
    assert_eq!(shown.estimate_basis, None);
}

#[test]
fn an_accepted_payload_carries_only_the_item_and_the_estimate_and_a_declined_one_adds_reason_and_follow_up()
 {
    let books = covered_books();
    let item = planned_item(&books);
    accept(&books, "accept", &item).unwrap();
    let keys = |event_type: &str| -> String {
        books
            .db
            .conn()
            .query_row(
                "SELECT group_concat(key) FROM (SELECT key FROM chart_event, \
                 json_each(chart_event.payload) WHERE chart_event.type = ?1 ORDER BY key)",
                [event_type],
                |row| row.get(0),
            )
            .unwrap()
    };
    assert_eq!(keys("item_accepted"), "estimate_id,item_id");
    decline(&books, "decline", &item, None, None).unwrap();
    assert_eq!(
        keys("item_declined"),
        "estimate_id,follow_up_on,item_id,reason"
    );
}

#[test]
fn a_completed_item_is_refused_both_decisions_in_every_state_and_offers_neither() {
    for first in [None, Some(Decide::Accept), Some(Decide::Decline)] {
        let books = books();
        let item = planned_item(&books);
        match first {
            Some(Decide::Accept) => {
                accept(&books, "first", &item).unwrap();
            }
            Some(Decide::Decline) => {
                decline(&books, "first", &item, None, None).unwrap();
            }
            None => {}
        }
        complete_for(&books, "complete", &books.chart_id, Some(&item)).unwrap();
        assert!(matches!(
            refusal(accept(&books, "accept", &item)),
            ClinicalError::PlanItemAlreadyCompleted
        ));
        assert!(matches!(
            refusal(decline(&books, "decline", &item, None, None)),
            ClinicalError::PlanItemAlreadyCompleted
        ));
        assert_eq!(
            summary_item(&summary_plan(&books), &item).allowed_actions,
            Vec::<PlanItemAction>::new()
        );
    }
}

fn shown_figures(books: &Books, plan_item_id: &str) -> ExpectedFigures {
    let plan = summary_plan(books);
    let shown = summary_item(&plan, plan_item_id);
    ExpectedFigures {
        fee_cents: shown.fee_cents,
        patient_cents: shown.estimate.map(|amounts| amounts.patient_cents),
    }
}

fn accept_expecting(
    books: &Books,
    key: &str,
    plan_item_id: &str,
    expected: &ExpectedFigures,
) -> Result<String, CommandError> {
    plans::accept_plan_item(&books.db, &request(key, key), plan_item_id, expected)
}

fn decline_expecting(
    books: &Books,
    key: &str,
    plan_item_id: &str,
    expected: &ExpectedFigures,
) -> Result<String, CommandError> {
    plans::decline_plan_item(
        &books.db,
        &request(key, key),
        plan_item_id,
        Some("finances"),
        None,
        expected,
    )
}

fn change_coinsurance(books: &Books, percent: i64) {
    execute(
        &books.db,
        "UPDATE insurance_plan SET coinsurance_percent = ?1 WHERE id = ?2",
        rusqlite::params![percent, DECISION_PLAN],
    );
}

fn set_practice_fee(books: &Books, cents: Option<i64>) {
    execute(
        &books.db,
        "UPDATE fee SET amount_cents = ?3 WHERE fee_schedule_id = ?1 AND procedure_code_id = ?2",
        rusqlite::params![PRACTICE_SCHEDULE, CODE, cents],
    );
}

fn decision_writes(books: &Books) -> (i64, i64, i64) {
    (
        count(
            &books.db,
            "SELECT COUNT(*) FROM chart_event WHERE type IN ('item_accepted', 'item_declined')",
        ),
        count(&books.db, "SELECT COUNT(*) FROM estimate"),
        count(
            &books.db,
            "SELECT COUNT(*) FROM treatment_plan_item_acceptance",
        ),
    )
}

#[test]
fn a_decision_that_posts_back_the_figures_the_summary_showed_is_accepted_in_every_coverage_case() {
    type Setup = fn(&Books);
    let cases: [(&str, Setup, bool, bool); 4] = [
        ("known terms", |_| {}, true, true),
        (
            "unknown terms",
            |books| {
                execute(
                    &books.db,
                    "UPDATE insurance_plan SET coinsurance_kind = 'unknown', coinsurance_percent = NULL",
                    [],
                );
            },
            true,
            false,
        ),
        (
            "no coverage",
            |books| {
                execute(&books.db, "DELETE FROM coverage", []);
            },
            true,
            true,
        ),
        (
            "no fee",
            |books| set_practice_fee(books, None),
            false,
            false,
        ),
    ];
    for (name, setup, has_fee, has_patient) in cases {
        for decide_accept in [true, false] {
            let books = covered_books();
            setup(&books);
            let item = planned_item(&books);
            let figures = shown_figures(&books, &item);
            assert_eq!(figures.fee_cents.is_some(), has_fee, "{name}");
            assert_eq!(figures.patient_cents.is_some(), has_patient, "{name}");
            let outcome = if decide_accept {
                accept_expecting(&books, "decide", &item, &figures)
            } else {
                decline_expecting(&books, "decide", &item, &figures)
            };
            outcome.unwrap_or_else(|failure| panic!("{name}: {failure:?}"));
            assert_eq!(decision_writes(&books).0, 1, "{name}");
        }
    }
}

#[test]
fn a_decision_is_refused_and_writes_nothing_when_the_coverage_changed_after_the_figures_were_shown()
{
    for decide_accept in [true, false] {
        let books = covered_books();
        let item = planned_item(&books);
        let shown = shown_figures(&books, &item);
        assert_eq!(shown.patient_cents, Some(PATIENT_CENTS));
        change_coinsurance(&books, 50);
        let outcome = if decide_accept {
            accept_expecting(&books, "decide", &item, &shown)
        } else {
            decline_expecting(&books, "decide", &item, &shown)
        };
        assert!(matches!(
            refusal(outcome),
            ClinicalError::PlanEstimateChanged
        ));
        assert_eq!(decision_writes(&books), (0, 0, 0));
        assert_eq!(item_status(&books, &item), "proposed");
        let current = shown_figures(&books, &item);
        assert_eq!(current.patient_cents, Some(4_500));
        accept_expecting(&books, "again", &item, &current).unwrap();
        assert_eq!(decision_writes(&books), (1, 1, 1));
    }
}

#[test]
fn a_changed_fee_alone_or_a_changed_patient_portion_alone_is_refused() {
    let books = covered_books();
    let item = planned_item(&books);
    let shown = shown_figures(&books, &item);
    set_practice_fee(&books, Some(9_000));
    assert_eq!(
        shown_figures(&books, &item).patient_cents,
        shown.patient_cents
    );
    let fee_only = ExpectedFigures {
        fee_cents: shown.fee_cents,
        patient_cents: None,
    };
    assert!(matches!(
        refusal(accept_expecting(&books, "fee", &item, &fee_only)),
        ClinicalError::PlanEstimateChanged
    ));
    set_practice_fee(&books, Some(PRACTICE_FEE));
    change_coinsurance(&books, 50);
    let patient_only = ExpectedFigures {
        fee_cents: None,
        patient_cents: shown.patient_cents,
    };
    assert!(matches!(
        refusal(accept_expecting(&books, "patient", &item, &patient_only)),
        ClinicalError::PlanEstimateChanged
    ));
    assert_eq!(decision_writes(&books), (0, 0, 0));
}

#[test]
fn a_sent_figure_that_no_longer_exists_is_a_change() {
    let books = covered_books();
    let item = planned_item(&books);
    let shown = shown_figures(&books, &item);
    execute(&books.db, "DELETE FROM coverage", []);
    assert!(matches!(
        refusal(accept_expecting(&books, "gone", &item, &shown)),
        ClinicalError::PlanEstimateChanged
    ));
    let fee_only = ExpectedFigures {
        fee_cents: shown.fee_cents,
        patient_cents: None,
    };
    accept_expecting(&books, "fee", &item, &fee_only).unwrap();
}

#[test]
fn a_completed_item_sent_with_a_wrong_figure_still_answers_the_lifecycle_refusal() {
    let books = covered_books();
    let item = planned_item(&books);
    accept(&books, "first", &item).unwrap();
    complete_for(&books, "complete", &books.chart_id, Some(&item)).unwrap();
    let wrong = ExpectedFigures {
        fee_cents: Some(1),
        patient_cents: Some(2),
    };
    assert!(matches!(
        refusal(accept_expecting(&books, "accept", &item, &wrong)),
        ClinicalError::PlanItemAlreadyCompleted
    ));
    assert!(matches!(
        refusal(decline_expecting(&books, "decline", &item, &wrong)),
        ClinicalError::PlanItemAlreadyCompleted
    ));
}

#[test]
fn a_decision_without_expected_figures_is_accepted_after_the_coverage_changed() {
    for decide_accept in [true, false] {
        let books = covered_books();
        let item = planned_item(&books);
        change_coinsurance(&books, 50);
        let none = ExpectedFigures::default();
        let outcome = if decide_accept {
            accept_expecting(&books, "decide", &item, &none)
        } else {
            decline_expecting(&books, "decide", &item, &none)
        };
        outcome.unwrap();
        assert_eq!(decision_writes(&books), (1, 1, 1));
    }
}

#[test]
fn a_figure_that_was_not_shown_and_now_exists_is_not_a_change() {
    let books = covered_books();
    set_practice_fee(&books, None);
    let item = planned_item(&books);
    let shown = shown_figures(&books, &item);
    assert_eq!(shown, ExpectedFigures::default());
    set_practice_fee(&books, Some(PRACTICE_FEE));
    accept_expecting(&books, "accept", &item, &shown).unwrap();
}

const OVERRIDE_FEE_SCHEDULE: &str = "01JA0000000000000000000940";
const OVERRIDE_FEE: i64 = 15_000;
const SECONDARY_PLAN: &str = "01JA0000000000000000000942";
const SECONDARY_COVERAGE: &str = "01JA0000000000000000000941";

fn decide_expecting(
    books: &Books,
    decide_accept: bool,
    plan_item_id: &str,
    expected: &ExpectedFigures,
) -> Result<String, CommandError> {
    if decide_accept {
        accept_expecting(books, "decide", plan_item_id, expected)
    } else {
        decline_expecting(books, "decide", plan_item_id, expected)
    }
}

#[test]
fn a_same_key_replay_of_an_accepted_or_declined_decision_replays_after_the_figures_changed() {
    for decide_accept in [true, false] {
        let books = covered_books();
        let item = planned_item(&books);
        let shown = shown_figures(&books, &item);
        let first = decide_expecting(&books, decide_accept, &item, &shown).unwrap();
        change_coinsurance(&books, 50);
        set_practice_fee(&books, Some(9_000));
        assert_ne!(shown_figures(&books, &item), shown);
        let replay = decide_expecting(&books, decide_accept, &item, &shown).unwrap();
        assert_eq!(replay, first);
        assert_eq!(decision_writes(&books), (1, 1, 1));
    }
}

#[test]
fn posting_back_the_shown_figures_is_accepted_with_a_chart_fee_schedule_override_in_effect() {
    for decide_accept in [true, false] {
        let books = covered_books();
        execute(
            &books.db,
            "INSERT INTO fee_schedule (id, practice_id, name) VALUES (?1, ?2, 'Override')",
            [OVERRIDE_FEE_SCHEDULE, PRAKARI_PRACTICE],
        );
        insert_fee(&books.db, OVERRIDE_FEE_SCHEDULE, CODE, Some(OVERRIDE_FEE));
        execute(
            &books.db,
            "UPDATE chart SET fee_schedule_override_id = ?1 WHERE id = ?2",
            [OVERRIDE_FEE_SCHEDULE, &books.chart_id],
        );
        let item = planned_item(&books);
        let shown = shown_figures(&books, &item);
        assert_eq!(shown.fee_cents, Some(OVERRIDE_FEE));
        decide_expecting(&books, decide_accept, &item, &shown).unwrap();
        assert_eq!(decision_writes(&books), (1, 1, 1));
    }
}

#[test]
fn posting_back_the_shown_figures_is_accepted_with_secondary_coverage_present() {
    for decide_accept in [true, false] {
        let books = covered_books();
        let subscriber = new_person(&books.db, "secondary subscriber", "Sue");
        execute(
            &books.db,
            "INSERT INTO insurance_plan \
             (id, practice_id, carrier_id, name, allowed_fee_schedule_id, deductible_kind, \
              deductible_cents, coinsurance_kind, coinsurance_percent, annual_max_kind, annual_max_cents) \
             VALUES (?1, ?2, ?3, 'Secondary', NULL, 'amount', 0, 'percent', 100, 'unlimited', NULL)",
            [SECONDARY_PLAN, PRAKARI_PRACTICE, DECISION_CARRIER],
        );
        execute(
            &books.db,
            "INSERT INTO coverage \
             (id, chart_id, insurance_plan_id, subscriber_person_id, subscriber_relationship, ordinal, \
              effective_from) \
             VALUES (?1, ?2, ?3, ?4, 'self', 'secondary', '2020-01-01')",
            [
                SECONDARY_COVERAGE,
                &books.chart_id,
                SECONDARY_PLAN,
                &subscriber,
            ],
        );
        let item = planned_item(&books);
        let shown = shown_figures(&books, &item);
        assert_eq!(shown.patient_cents, Some(PATIENT_CENTS));
        decide_expecting(&books, decide_accept, &item, &shown).unwrap();
        assert_eq!(decision_writes(&books), (1, 1, 1));
    }
}

const RAISED_PRACTICE_FEE: i64 = 15_250;
const RAISED_WRITEOFF_CENTS: i64 = 7_250;

fn set_clock(db: &mut prakari::db::Db, instant: &str) {
    use chrono::TimeZone;
    let at = chrono::NaiveDateTime::parse_from_str(instant, "%Y-%m-%dT%H:%M:%SZ").unwrap();
    db.set_clock(prakari::db::Clock::Fixed(
        chrono::Utc.from_utc_datetime(&at).fixed_offset(),
    ));
}

fn raise_practice_fee(books: &Books, key: &str, effective_from: &str, amount_cents: i64) {
    prakari::fee_catalog::set_fee(
        &books.db,
        &request(key, key),
        &prakari::fee_catalog::NewFee {
            fee_schedule_id: PRACTICE_SCHEDULE,
            procedure_code_id: CODE,
            effective_from: date(effective_from),
            amount_cents,
            office_id: None,
            provider_id: None,
        },
    )
    .unwrap();
}

#[test]
fn an_existing_plan_item_keeps_its_presented_date_fee_and_decision_estimate_after_a_later_ucr_fee_increase()
 {
    let mut books = covered_books();
    set_clock(&mut books.db, "2026-11-10T18:00:00Z");
    let first_item = planned_item(&books);
    let plan_before = summary_plan(&books);
    let shown_before = summary_item(&plan_before, &first_item);
    assert_eq!(shown_before.fee_cents, Some(PRACTICE_FEE));
    let before_amounts = shown_before.estimate.unwrap();
    assert_eq!(
        (
            before_amounts.writeoff_cents,
            before_amounts.insurer_cents,
            before_amounts.patient_cents
        ),
        (WRITEOFF_CENTS, INSURER_CENTS, PATIENT_CENTS)
    );

    set_clock(&mut books.db, "2026-11-15T18:00:00Z");
    raise_practice_fee(&books, "raise-ucr", "2026-11-15", RAISED_PRACTICE_FEE);

    let allowed_after: i64 = books
        .db
        .conn()
        .query_row(
            "SELECT amount_cents FROM fee \
             WHERE fee_schedule_id = ?1 AND procedure_code_id = ?2 \
             ORDER BY effective_from DESC LIMIT 1",
            [ALLOWED_SCHEDULE, CODE],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(allowed_after, ALLOWED_CENTS);

    let plan_after = summary_plan(&books);
    let after_raise = summary_item(&plan_after, &first_item);
    assert_eq!(after_raise.fee_cents, Some(PRACTICE_FEE));
    let after_amounts = after_raise.estimate.unwrap();
    assert_eq!(
        (
            after_amounts.writeoff_cents,
            after_amounts.insurer_cents,
            after_amounts.patient_cents
        ),
        (WRITEOFF_CENTS, INSURER_CENTS, PATIENT_CENTS)
    );

    plans::add_chart_plan_items(
        &books.db,
        &request("add-second", "add-second"),
        &books.chart_id,
        "Second item",
        &[PlannedItem {
            procedure_code_id: CODE,
            phase: 1,
            target: Some(AnatomicalTargetInput {
                numbering_system: Some("universal"),
                tooth: Some("15"),
                surfaces: None,
                region_kind: None,
                region: None,
            }),
            material: None,
            alloy: None,
        }],
    )
    .unwrap();
    let plan = summary_plan(&books);
    let carried = summary_item(&plan, &first_item);
    let second = plan
        .items
        .iter()
        .find(|item| item.plan_item_id != first_item)
        .unwrap();
    assert_eq!(carried.fee_cents, Some(PRACTICE_FEE));
    assert_eq!(carried.estimate.unwrap().writeoff_cents, WRITEOFF_CENTS);
    assert_eq!(second.fee_cents, Some(RAISED_PRACTICE_FEE));
    let second_amounts = second.estimate.unwrap();
    let second_insurer_cents = 6_400;
    let second_patient_cents = 1_600;
    assert_eq!(
        (
            second_amounts.writeoff_cents,
            second_amounts.insurer_cents,
            second_amounts.patient_cents
        ),
        (
            RAISED_WRITEOFF_CENTS,
            second_insurer_cents,
            second_patient_cents
        )
    );

    accept_expecting(
        &books,
        "accept-existing",
        &first_item,
        &ExpectedFigures {
            fee_cents: Some(PRACTICE_FEE),
            patient_cents: Some(PATIENT_CENTS),
        },
    )
    .unwrap();
    let first_estimate_id = decision_rows(&books, &first_item)[0].3.clone().unwrap();
    let stored_first: (i64, i64, i64, i64, i64) = books
        .db
        .conn()
        .query_row(
            "SELECT fee_cents, allowed_cents, writeoff_cents, insurer_cents, patient_cents \
             FROM estimate WHERE id = ?1",
            [&first_estimate_id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(
        stored_first,
        (
            PRACTICE_FEE,
            ALLOWED_CENTS,
            WRITEOFF_CENTS,
            INSURER_CENTS,
            PATIENT_CENTS
        )
    );

    let stale_second = accept_expecting(
        &books,
        "accept-second-stale",
        &second.plan_item_id,
        &ExpectedFigures {
            fee_cents: Some(PRACTICE_FEE),
            patient_cents: Some(second_patient_cents),
        },
    );
    assert!(matches!(
        refusal(stale_second),
        ClinicalError::PlanEstimateChanged
    ));
    accept_expecting(
        &books,
        "accept-second",
        &second.plan_item_id,
        &ExpectedFigures {
            fee_cents: Some(RAISED_PRACTICE_FEE),
            patient_cents: Some(second_patient_cents),
        },
    )
    .unwrap();
    let second_estimate_id = decision_rows(&books, &second.plan_item_id)[0]
        .3
        .clone()
        .unwrap();
    let stored_second: (i64, i64) = books
        .db
        .conn()
        .query_row(
            "SELECT fee_cents, writeoff_cents FROM estimate WHERE id = ?1",
            [&second_estimate_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(stored_second, (RAISED_PRACTICE_FEE, RAISED_WRITEOFF_CENTS));
}

#[test]
fn an_existing_plan_item_uses_the_office_local_recorded_date_across_a_utc_midnight_boundary() {
    let mut books = covered_books();
    set_clock(&mut books.db, "2026-11-15T02:00:00Z");
    let item = planned_item(&books);
    set_clock(&mut books.db, "2026-11-15T18:00:00Z");
    raise_practice_fee(&books, "raise-ucr-utc", "2026-11-15", RAISED_PRACTICE_FEE);

    let plan = summary_plan(&books);
    let shown = summary_item(&plan, &item);
    assert_eq!(shown.fee_cents, Some(PRACTICE_FEE));
    assert_eq!(shown.estimate.unwrap().writeoff_cents, WRITEOFF_CENTS);
}

#[test]
fn an_existing_plan_item_picks_up_coverage_added_today_while_keeping_its_presented_date_fee() {
    let mut books = books();
    set_clock(&mut books.db, "2026-11-10T18:00:00Z");
    let item = planned_item(&books);
    let plan_before = summary_plan(&books);
    let before = summary_item(&plan_before, &item);
    assert_eq!(before.fee_cents, Some(PRACTICE_FEE));
    assert_eq!(
        before.estimate,
        Some(prakari::coverage::PayerAmounts {
            writeoff_cents: 0,
            insurer_cents: 0,
            patient_cents: PRACTICE_FEE,
        })
    );
    assert_eq!(before.estimate_basis, Some(prakari::coverage::Basis::SelfPay));

    set_clock(&mut books.db, "2026-11-15T18:00:00Z");
    raise_practice_fee(&books, "raise-ucr-cov", "2026-11-15", RAISED_PRACTICE_FEE);
    insert_decision_coverage(
        &books,
        &books.chart_id,
        "primary",
        "2026-11-15",
        None,
        Some(80),
    );

    let plan_after = summary_plan(&books);
    let after = summary_item(&plan_after, &item);
    assert_eq!(after.fee_cents, Some(PRACTICE_FEE));
    let amounts = after.estimate.unwrap();
    assert_eq!(
        (
            amounts.writeoff_cents,
            amounts.insurer_cents,
            amounts.patient_cents
        ),
        (WRITEOFF_CENTS, INSURER_CENTS, PATIENT_CENTS)
    );
}

fn phase_insert(
    books: &Books,
    plan_id: &str,
    event_id: &str,
    (phase, target_on): (i64, &str),
) -> rusqlite::Result<usize> {
    books.db.conn().execute(
        "INSERT INTO treatment_plan_phase (plan_id, phase, target_on, last_event_id) \
         VALUES (?1, ?2, ?3, ?4)",
        rusqlite::params![plan_id, phase, target_on, event_id],
    )
}

fn plan_and_last_event(books: &Books) -> (String, String) {
    planned_item(books);
    books
        .db
        .conn()
        .query_row("SELECT id, last_event_id FROM treatment_plan", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap()
}

#[test]
fn a_plan_phase_row_below_phase_one_is_refused_by_the_schema() {
    let books = books();
    let (plan_id, event_id) = plan_and_last_event(&books);
    let failure = phase_insert(&books, &plan_id, &event_id, (0, "2027-01-15")).unwrap_err();
    assert!(failure.to_string().contains("phase >= 1"), "{failure}");
    assert_eq!(
        phase_insert(&books, &plan_id, &event_id, (1, "2027-01-15")).unwrap(),
        1
    );
}

#[test]
fn a_plan_phase_row_for_a_phase_the_plan_already_dates_is_refused_by_the_schema() {
    let books = books();
    let (plan_id, event_id) = plan_and_last_event(&books);
    phase_insert(&books, &plan_id, &event_id, (2, "2027-01-15")).unwrap();
    let failure = phase_insert(&books, &plan_id, &event_id, (2, "2027-02-20")).unwrap_err();
    assert!(
        failure.to_string().contains(
            "UNIQUE constraint failed: treatment_plan_phase.plan_id, treatment_plan_phase.phase"
        ),
        "{failure}"
    );
}

#[test]
fn plan_phase_rows_are_indexed_by_the_event_that_last_set_them() {
    let books = books();
    let columns: Vec<String> = books
        .db
        .conn()
        .prepare(
            "SELECT name FROM pragma_index_info('treatment_plan_phase_last_event') ORDER BY seqno",
        )
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(columns, vec!["last_event_id".to_string()]);
}

fn item_update(books: &Books, item_id: &str, set: &str) -> rusqlite::Result<usize> {
    books.db.conn().execute(
        &format!("UPDATE treatment_plan_item SET {set} WHERE id = ?1"),
        [item_id],
    )
}

#[test]
fn a_plan_item_alternative_to_itself_or_with_an_empty_longevity_note_is_refused_by_the_schema() {
    let books = books();
    let item_id = planned_item(&books);
    let own_id = item_update(&books, &item_id, "alternative_to_item_id = id").unwrap_err();
    assert!(
        own_id.to_string().contains("alternative_to_item_id <> id"),
        "{own_id}"
    );
    let empty = item_update(&books, &item_id, "longevity_note = ''").unwrap_err();
    assert!(
        empty.to_string().contains("longevity_note <> ''"),
        "{empty}"
    );
    assert_eq!(
        item_update(&books, &item_id, "longevity_note = '15 years'").unwrap(),
        1
    );
}

#[test]
fn plan_items_are_found_by_the_item_they_are_an_alternative_to() {
    let books = books();
    let columns: Vec<String> = books
        .db
        .conn()
        .prepare("SELECT name FROM pragma_index_info('treatment_plan_item_alternative_to') ORDER BY seqno")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(columns, vec!["alternative_to_item_id".to_string()]);
}

#[test]
fn a_phase_with_a_priced_item_and_an_unpriced_item_keeps_its_phase_estimate() {
    const NO_FEE_CODE: &str = "01JA0000000000000000000901";
    const NO_ALLOWED_CODE: &str = "01JA0000000000000000000902";

    let books = covered_books();
    execute(
        &books.db,
        "INSERT INTO procedurecode (id, practice_id, code) VALUES (?1, ?2, 'CHART')",
        [NO_FEE_CODE, PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT INTO procedurecode (id, practice_id, code) VALUES (?1, ?2, 'T0099')",
        [NO_ALLOWED_CODE, PRAKARI_PRACTICE],
    );
    execute(
        &books.db,
        "INSERT INTO fee (fee_schedule_id, procedure_code_id, effective_from, amount_cents) \
         VALUES (?1, ?2, '2020-01-01', 5000)",
        [PRACTICE_SCHEDULE, NO_ALLOWED_CODE],
    );

    let items_with_unpriced = [
        PlannedItem {
            procedure_code_id: CODE,
            phase: 1,
            target: None,
            material: None,
            alloy: None,
        },
        PlannedItem {
            procedure_code_id: NO_FEE_CODE,
            phase: 1,
            target: None,
            material: None,
            alloy: None,
        },
    ];
    let saved = plans::save_plan_version(
        &books.db,
        &request("plan-with-unpriced", "plan-with-unpriced"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &books.chart_id,
            },
            label: "Option A",
            items: &items_with_unpriced,
        },
    )
    .unwrap();

    let summary = summary_plan(&books);
    let priced_estimate = summary.items[0].estimate.unwrap();
    assert_eq!(summary.items[1].fee_cents, None);
    assert_eq!(summary.items[1].estimate, None);
    let phase = &summary.phases[0];
    assert_eq!(phase.fee_cents, PRACTICE_FEE);
    assert_eq!(phase.writeoff_cents, Some(priced_estimate.writeoff_cents));
    assert_eq!(phase.insurer_cents, Some(priced_estimate.insurer_cents));
    assert_eq!(phase.patient_cents, Some(priced_estimate.patient_cents));

    let plan_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT plan_id FROM treatment_plan_version WHERE id = ?1",
            [&saved.version_id],
            |row| row.get(0),
        )
        .unwrap();
    let items_with_priced_unknown = [
        items_with_unpriced[0].clone(),
        items_with_unpriced[1].clone(),
        PlannedItem {
            procedure_code_id: NO_ALLOWED_CODE,
            phase: 1,
            target: None,
            material: None,
            alloy: None,
        },
    ];
    plans::save_plan_version(
        &books.db,
        &request("plan-with-unknown-priced", "plan-with-unknown-priced"),
        &PlanVersion {
            plan: PlanTarget::ExistingPlan { plan_id: &plan_id },
            label: "Option A",
            items: &items_with_priced_unknown,
        },
    )
    .unwrap();

    let with_unknown = summary_plan(&books);
    let phase_unknown = &with_unknown.phases[0];
    assert_eq!(phase_unknown.fee_cents, PRACTICE_FEE + 5000);
    assert_eq!(phase_unknown.writeoff_cents, None);
    assert_eq!(phase_unknown.insurer_cents, None);
    assert_eq!(phase_unknown.patient_cents, None);
}
