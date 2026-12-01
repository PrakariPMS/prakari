use crate::common::*;
use prakari::charges;
use prakari::chart_events::{self, StoredEvent, StreamType};
use prakari::clinical::{
    self, AnatomicalTargetInput, ClinicalError, CompletedProcedure, RecordedFinding,
};
use prakari::clinical_corrections::{self, ClinicalStream, RevisedFinding, RevisedProcedure};
use prakari::commands::{CommandError, CommandRequest};
use prakari::db::Db;
use prakari::finding_types::{AlloyGrade, Material};
use prakari::journal;
use prakari::permissions::Permission;
use prakari::plans::{self, PlanTarget, PlanVersion, PlannedItem};

const UNIVERSAL: &str = "universal";
const OTHER_CODE: &str = "01JA0000000000000000000171";
const OTHER_CODE_FEE: i64 = 23_000;

fn tooth(number: &'static str, surfaces: Option<&'static str>) -> AnatomicalTargetInput<'static> {
    AnatomicalTargetInput {
        numbering_system: Some(UNIVERSAL),
        tooth: Some(number),
        surfaces,
        region_kind: None,
        region: None,
    }
}

fn complete(books: &Books) -> String {
    clinical::complete_procedure(
        &books.db,
        &request("complete", "hash"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: CODE,
            service_date: service_date(),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: tooth("14", Some("MOD")),
            plan_item_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id
}

fn existing_restoration(chart_id: &str) -> RecordedFinding<'_> {
    RecordedFinding {
        chart_id,
        finding_type: "existing_restoration",
        observed_on: date("2026-10-20"),
        target: Some(tooth("14", Some("MOD"))),
        material: Some(Material::Amalgam),
        alloy: None,
        label: None,
        missing_reason: None,
        missing_tooth_override: None,
    }
}

fn record(books: &Books) -> String {
    clinical::record_finding(
        &books.db,
        &request("record", "hash"),
        &existing_restoration(&books.chart_id),
    )
    .unwrap()
    .finding_id
}

fn revision(procedure_id: &str) -> RevisedProcedure<'_> {
    RevisedProcedure {
        procedure_id,
        procedure_code_id: CODE,
        service_date: date("2026-11-02"),
        provider_id: PRAKARI_OTHER_PROVIDER,
        office_id: PRAKARI_OFFICE,
        target: tooth("15", Some("O")),
        material: None,
        alloy: None,
        reason: "charted on the wrong tooth",
    }
}

fn finding_revision(finding_id: &str) -> RevisedFinding<'_> {
    RevisedFinding {
        finding_id,
        finding_type: "existing_crown",
        observed_on: date("2026-10-21"),
        target: Some(tooth("3", None)),
        material: Some(Material::PorcelainCeramic),
        alloy: None,
        label: None,
        missing_reason: None,
        reason: "it was a crown on 3",
    }
}

fn books_with_other_provider() -> Books {
    let books = books();
    insert_prakari_provider(&books.db, PRAKARI_OTHER_PROVIDER);
    books
}

fn events(db: &Db, stream_type: StreamType, stream_id: &str) -> Vec<StoredEvent> {
    chart_events::read_stream(db, stream_type, stream_id).unwrap()
}

fn chart_events(db: &Db) -> i64 {
    count(db, "SELECT COUNT(*) FROM chart_event")
}

fn creating_command(db: &Db, stream_type: StreamType, stream_id: &str) -> String {
    events(db, stream_type, stream_id)[0].command_id.clone()
}

fn refusal<T: std::fmt::Debug>(outcome: Result<T, CommandError>) -> ClinicalError {
    match outcome {
        Err(CommandError::Clinical(refusal)) => refusal,
        other => panic!("expected a clinical refusal, got {other:?}"),
    }
}

fn payload_text(db: &Db, event: &StoredEvent, path: &str) -> Option<String> {
    db.conn()
        .query_row(
            "SELECT json_extract(?1, ?2)",
            [&event.payload, path],
            |row| row.get(0),
        )
        .unwrap()
}

fn assert_procedure_replays(db: &Db, procedure_id: &str) {
    let stored = clinical::stored_procedure(db, &READER, procedure_id).unwrap();
    assert!(stored.is_some());
    assert_eq!(
        clinical::replay_procedure(db, &READER, procedure_id).unwrap(),
        stored
    );
}

fn assert_finding_replays(db: &Db, finding_id: &str) {
    let stored = clinical::stored_finding(db, &READER, finding_id).unwrap();
    assert!(stored.is_some());
    assert_eq!(
        clinical::replay_finding(db, &READER, finding_id).unwrap(),
        stored
    );
}

fn enter_in_error(
    books: &Books,
    key: &str,
    stream: ClinicalStream,
) -> Result<String, CommandError> {
    clinical_corrections::enter_in_error(&books.db, &request(key, "hash"), stream, "wrong patient")
}

fn resolve(books: &Books, key: &str, finding_id: &str) -> Result<String, CommandError> {
    clinical_corrections::resolve_finding(
        &books.db,
        &request(key, "hash"),
        finding_id,
        date("2026-11-03"),
        Some("restored today"),
    )
}

fn undo(books: &Books, key: &str, command_id: &str) -> Result<String, CommandError> {
    clinical_corrections::undo(&books.db, &request(key, "hash"), command_id, "undo")
}

fn status_of(db: &Db, table: &str, id: &str) -> String {
    db.conn()
        .query_row(
            &format!("SELECT status FROM {table} WHERE id = ?1"),
            [id],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn revising_a_procedure_appends_a_revised_event_and_keeps_the_completed_event_unchanged() {
    let books = books_with_other_provider();
    let procedure_id = complete(&books);
    let completed = events(&books.db, StreamType::Procedure, &procedure_id);
    clinical_corrections::revise_procedure(
        &books.db,
        &request("revise", "hash"),
        &revision(&procedure_id),
    )
    .unwrap();
    let stream = events(&books.db, StreamType::Procedure, &procedure_id);
    assert_eq!(stream.len(), 2);
    assert_eq!(stream[0], completed[0]);
    assert_eq!(stream[1].event_type, "revised");
    assert_eq!(
        payload_text(&books.db, &stream[1], "$.reason").as_deref(),
        Some("charted on the wrong tooth")
    );
    let stored = clinical::stored_procedure(&books.db, &READER, &procedure_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.status, "completed");
    assert_eq!(stored.service_date, "2026-11-02");
    assert_eq!(stored.provider_id, PRAKARI_OTHER_PROVIDER);
    assert_eq!(stored.last_event_id, stream[1].id);
    assert_eq!(stored.targets.len(), 1);
    assert_eq!(stored.targets[0].tooth.as_deref(), Some("15"));
    assert_eq!(stored.targets[0].surfaces.as_deref(), Some("O"));
    assert_eq!(stored.targets[0].last_event_id, stream[1].id);
}

#[test]
fn revising_a_procedure_to_another_code_reprices_it_from_the_catalog() {
    let books = books_with_other_provider();
    insert_code(&books.db, OTHER_CODE, "T0003");
    insert_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        OTHER_CODE,
        Some(OTHER_CODE_FEE),
    );
    let procedure_id = complete(&books);
    clinical_corrections::revise_procedure(
        &books.db,
        &request("revise", "hash"),
        &RevisedProcedure {
            procedure_code_id: OTHER_CODE,
            ..revision(&procedure_id)
        },
    )
    .unwrap();
    let stored = clinical::stored_procedure(&books.db, &READER, &procedure_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.procedure_code_id, OTHER_CODE);
    assert_eq!(stored.fee_cents, Some(OTHER_CODE_FEE));
    assert_procedure_replays(&books.db, &procedure_id);
}

#[test]
fn a_revision_that_keeps_the_target_leaves_the_target_row_written_by_the_earlier_event() {
    let books = books_with_other_provider();
    let procedure_id = complete(&books);
    let completed_event = events(&books.db, StreamType::Procedure, &procedure_id)[0]
        .id
        .clone();
    clinical_corrections::revise_procedure(
        &books.db,
        &request("revise", "hash"),
        &RevisedProcedure {
            target: tooth("14", Some("MOD")),
            ..revision(&procedure_id)
        },
    )
    .unwrap();
    let stored = clinical::stored_procedure(&books.db, &READER, &procedure_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.targets[0].last_event_id, completed_event);
    assert_ne!(stored.last_event_id, completed_event);
    assert_procedure_replays(&books.db, &procedure_id);
}

#[test]
fn replaying_a_revised_procedure_reproduces_the_stored_projection() {
    let books = books_with_other_provider();
    let procedure_id = complete(&books);
    clinical_corrections::revise_procedure(
        &books.db,
        &request("revise", "hash"),
        &revision(&procedure_id),
    )
    .unwrap();
    assert_procedure_replays(&books.db, &procedure_id);
}

#[test]
fn a_revision_without_a_reason_is_refused_and_appends_nothing() {
    let books = books_with_other_provider();
    let procedure_id = complete(&books);
    let before = chart_events(&books.db);
    let outcome = clinical_corrections::revise_procedure(
        &books.db,
        &request("revise", "hash"),
        &RevisedProcedure {
            reason: "  ",
            ..revision(&procedure_id)
        },
    );
    assert!(matches!(refusal(outcome), ClinicalError::ReasonRequired));
    assert_eq!(chart_events(&books.db), before);
}

#[test]
fn repeating_a_revision_with_the_same_key_appends_no_second_event() {
    let books = books_with_other_provider();
    let procedure_id = complete(&books);
    for _ in 0..2 {
        clinical_corrections::revise_procedure(
            &books.db,
            &request("revise", "hash"),
            &revision(&procedure_id),
        )
        .unwrap();
    }
    assert_eq!(
        events(&books.db, StreamType::Procedure, &procedure_id).len(),
        2
    );
}

#[test]
fn entering_a_procedure_in_error_marks_the_row_with_the_actor_instant_and_reason() {
    let books = books();
    let procedure_id = complete(&books);
    let completed = events(&books.db, StreamType::Procedure, &procedure_id);
    enter_in_error(&books, "error", ClinicalStream::Procedure(&procedure_id)).unwrap();
    let stream = events(&books.db, StreamType::Procedure, &procedure_id);
    assert_eq!(stream.len(), 2);
    assert_eq!(stream[0], completed[0]);
    let error = &stream[1];
    assert_eq!(error.event_type, "entered_in_error");
    assert_eq!(error.user_id, PRAKARI_ACTOR);
    assert_eq!(
        error.recorded_at,
        prakari::dates::instant_text(books.db.now_utc())
    );
    assert_eq!(
        payload_text(&books.db, error, "$.reason").as_deref(),
        Some("wrong patient")
    );
    let stored = clinical::stored_procedure(&books.db, &READER, &procedure_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.status, "entered_in_error");
    assert_eq!(stored.last_event_id, error.id);
    assert_procedure_replays(&books.db, &procedure_id);
}

#[test]
fn a_procedure_entered_in_error_refuses_any_further_correction() {
    let books = books_with_other_provider();
    let procedure_id = complete(&books);
    enter_in_error(&books, "error", ClinicalStream::Procedure(&procedure_id)).unwrap();
    let before = chart_events(&books.db);
    let revised = clinical_corrections::revise_procedure(
        &books.db,
        &request("revise", "hash"),
        &revision(&procedure_id),
    );
    assert!(matches!(
        refusal(revised),
        ClinicalError::EntryEnteredInError
    ));
    let again = enter_in_error(
        &books,
        "error-again",
        ClinicalStream::Procedure(&procedure_id),
    );
    assert!(matches!(refusal(again), ClinicalError::EntryEnteredInError));
    assert_eq!(chart_events(&books.db), before);
}

#[test]
fn a_procedure_with_a_posted_charge_cannot_be_entered_in_error_while_the_money_stands() {
    let books = books();
    let procedure_id = complete(&books);
    charges::post_charge(&books.db, &request("charge", "hash"), &procedure_id).unwrap();
    let before = chart_events(&books.db);
    let outcome = enter_in_error(&books, "error", ClinicalStream::Procedure(&procedure_id));
    assert!(matches!(
        refusal(outcome),
        ClinicalError::ProcedureHasPostedMoney
    ));
    assert_eq!(chart_events(&books.db), before);
    assert_eq!(
        status_of(&books.db, "procedure", &procedure_id),
        "completed"
    );
}

#[test]
fn a_revision_that_changes_the_date_and_provider_of_a_charged_procedure_is_refused_and_writes_nothing()
 {
    let books = books_with_other_provider();
    let procedure_id = complete(&books);
    charges::post_charge(&books.db, &request("charge", "hash"), &procedure_id).unwrap();
    let before = procedure(&books.db, &procedure_id);
    let events = chart_events(&books.db);
    let journal = journal_rows(&books.db);
    let outcome = clinical_corrections::revise_procedure(
        &books.db,
        &request("revise", "hash"),
        &revision(&procedure_id),
    );
    assert!(matches!(
        refusal(outcome),
        ClinicalError::ProcedureMoneyFieldChanged
    ));
    assert_eq!(procedure(&books.db, &procedure_id), before);
    assert_eq!(chart_events(&books.db), events);
    assert_eq!(journal_rows(&books.db), journal);
}

const CATALOG_FEE_AFTER_CHARGE: i64 = 99_000;

fn complete_crown(books: &Books) -> String {
    clinical::complete_procedure(
        &books.db,
        &request("complete", "hash"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: CODE,
            service_date: service_date(),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: tooth("14", Some("MOD")),
            plan_item_id: None,
            material: Some(Material::PorcelainFusedToMetal),
            alloy: Some(AlloyGrade::HighNoble),
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id
}

fn charge_and_reprice(books: &Books, procedure_id: &str) {
    charges::post_charge(&books.db, &request("charge", "hash"), procedure_id).unwrap();
    set_practice_fee(&books.db, CATALOG_FEE_AFTER_CHARGE);
}

fn procedure(db: &Db, procedure_id: &str) -> clinical::ProcedureProjection {
    clinical::stored_procedure(db, &READER, procedure_id)
        .unwrap()
        .unwrap()
}

fn journal_rows(db: &Db) -> (i64, i64) {
    (
        count(db, "SELECT COUNT(*) FROM journal_entry"),
        count(db, "SELECT COUNT(*) FROM journal_line"),
    )
}

fn catalog_fee_cents(db: &Db) -> i64 {
    db.conn()
        .query_row(
            "SELECT amount_cents FROM fee WHERE fee_schedule_id = ?1 AND procedure_code_id = ?2",
            [PRACTICE_SCHEDULE, CODE],
            |row| row.get(0),
        )
        .unwrap()
}

fn charged_crown(books: &Books) -> String {
    let procedure_id = complete_crown(books);
    charge_and_reprice(books, &procedure_id);
    procedure_id
}

fn crown_revision<'a>(
    procedure_id: &'a str,
    target: AnatomicalTargetInput<'a>,
) -> RevisedProcedure<'a> {
    RevisedProcedure {
        procedure_id,
        procedure_code_id: CODE,
        service_date: service_date(),
        provider_id: PRAKARI_PROVIDER,
        office_id: PRAKARI_OFFICE,
        target,
        material: Some(Material::PorcelainFusedToMetal),
        alloy: Some(AlloyGrade::HighNoble),
        reason: "charted on the wrong tooth",
    }
}

fn quadrant(region: &'static str) -> AnatomicalTargetInput<'static> {
    AnatomicalTargetInput {
        numbering_system: Some(UNIVERSAL),
        tooth: None,
        surfaces: None,
        region_kind: Some("quadrant"),
        region: Some(region),
    }
}

fn assert_money_field_writes_nothing(
    books: &Books,
    procedure_id: &str,
    revision: &RevisedProcedure,
) {
    let before = procedure(&books.db, procedure_id);
    let events = chart_events(&books.db);
    let journal = journal_rows(&books.db);
    let money = journal::standing_money_on_procedure(&books.db, procedure_id).unwrap();
    let outcome =
        clinical_corrections::revise_procedure(&books.db, &request("revise", "hash"), revision);
    assert!(matches!(
        refusal(outcome),
        ClinicalError::ProcedureMoneyFieldChanged
    ));
    assert_eq!(procedure(&books.db, procedure_id), before);
    assert_eq!(chart_events(&books.db), events);
    assert_eq!(journal_rows(&books.db), journal);
    assert_eq!(
        journal::standing_money_on_procedure(&books.db, procedure_id).unwrap(),
        money
    );
}

#[test]
fn correcting_the_tooth_and_surfaces_of_a_charged_procedure_keeps_its_fee_and_posts_nothing() {
    let books = books();
    let procedure_id = charged_crown(&books);
    let before = procedure(&books.db, &procedure_id);
    let money = journal::standing_money_on_procedure(&books.db, &procedure_id).unwrap();
    let journal = journal_rows(&books.db);
    assert_eq!(before.fee_cents, Some(PRACTICE_FEE));
    assert_eq!(catalog_fee_cents(&books.db), CATALOG_FEE_AFTER_CHARGE);
    assert_eq!(before.material.as_deref(), Some("porcelain_fused_to_metal"));
    assert_eq!(before.alloy.as_deref(), Some("high_noble"));
    clinical_corrections::revise_procedure(
        &books.db,
        &request("revise", "hash"),
        &crown_revision(&procedure_id, tooth("15", Some("O"))),
    )
    .unwrap();
    let after = procedure(&books.db, &procedure_id);
    let mut expected = before.clone();
    expected.targets[0].tooth = Some("15".to_string());
    expected.targets[0].surfaces = Some("O".to_string());
    expected.targets[0].last_event_id = after.targets[0].last_event_id.clone();
    expected.last_event_id = after.last_event_id.clone();
    assert_eq!(after, expected);
    assert_ne!(before.last_event_id, after.last_event_id);
    assert_ne!(
        before.targets[0].last_event_id,
        after.targets[0].last_event_id
    );
    assert_eq!(after.fee_cents, Some(PRACTICE_FEE));
    assert_eq!(catalog_fee_cents(&books.db), CATALOG_FEE_AFTER_CHARGE);
    assert_eq!(journal_rows(&books.db), journal);
    assert_eq!(
        journal::standing_money_on_procedure(&books.db, &procedure_id).unwrap(),
        money
    );
    assert!(money.posted);
    assert_procedure_replays(&books.db, &procedure_id);
}

#[test]
fn changing_only_the_code_of_a_charged_procedure_is_refused_and_writes_nothing() {
    let books = books();
    insert_code(&books.db, OTHER_CODE, "T0003");
    insert_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        OTHER_CODE,
        Some(OTHER_CODE_FEE),
    );
    let procedure_id = charged_crown(&books);
    assert_money_field_writes_nothing(
        &books,
        &procedure_id,
        &RevisedProcedure {
            procedure_code_id: OTHER_CODE,
            ..crown_revision(&procedure_id, tooth("14", Some("MOD")))
        },
    );
}

#[test]
fn changing_only_the_service_date_of_a_charged_procedure_is_refused_and_writes_nothing() {
    let books = books();
    let procedure_id = charged_crown(&books);
    assert_money_field_writes_nothing(
        &books,
        &procedure_id,
        &RevisedProcedure {
            service_date: date("2026-11-02"),
            ..crown_revision(&procedure_id, tooth("14", Some("MOD")))
        },
    );
}

#[test]
fn changing_only_the_provider_of_a_charged_procedure_is_refused_and_writes_nothing() {
    let books = books_with_other_provider();
    let procedure_id = charged_crown(&books);
    assert_money_field_writes_nothing(
        &books,
        &procedure_id,
        &RevisedProcedure {
            provider_id: PRAKARI_OTHER_PROVIDER,
            ..crown_revision(&procedure_id, tooth("14", Some("MOD")))
        },
    );
}

#[test]
fn changing_only_the_office_of_a_charged_procedure_is_refused_and_writes_nothing() {
    let books = books();
    insert_prakari_chicago_office(&books.db);
    let procedure_id = charged_crown(&books);
    assert_money_field_writes_nothing(
        &books,
        &procedure_id,
        &RevisedProcedure {
            office_id: PRAKARI_CHICAGO_OFFICE,
            ..crown_revision(&procedure_id, tooth("14", Some("MOD")))
        },
    );
}

#[test]
fn changing_the_material_and_alloy_of_a_charged_procedure_keeps_its_fee_and_posts_nothing() {
    let books = books();
    let procedure_id = charged_crown(&books);
    let before = procedure(&books.db, &procedure_id);
    let money = journal::standing_money_on_procedure(&books.db, &procedure_id).unwrap();
    let journal = journal_rows(&books.db);
    clinical_corrections::revise_procedure(
        &books.db,
        &request("revise", "hash"),
        &RevisedProcedure {
            material: Some(Material::Gold),
            alloy: Some(AlloyGrade::Noble),
            ..crown_revision(&procedure_id, tooth("14", Some("MOD")))
        },
    )
    .unwrap();
    let after = procedure(&books.db, &procedure_id);
    let mut expected = before.clone();
    expected.material = Some("gold".to_string());
    expected.alloy = Some("noble".to_string());
    expected.last_event_id = after.last_event_id.clone();
    assert_eq!(after, expected);
    assert_eq!(after.targets, before.targets);
    assert_ne!(before.last_event_id, after.last_event_id);
    assert_eq!(after.fee_cents, Some(PRACTICE_FEE));
    assert_eq!(catalog_fee_cents(&books.db), CATALOG_FEE_AFTER_CHARGE);
    assert_eq!(journal_rows(&books.db), journal);
    assert_eq!(
        journal::standing_money_on_procedure(&books.db, &procedure_id).unwrap(),
        money
    );
    assert_procedure_replays(&books.db, &procedure_id);
}

#[test]
fn changing_the_region_of_a_charged_procedure_keeps_its_fee_and_posts_nothing() {
    let books = books();
    let procedure_id = charged_crown(&books);
    let before = procedure(&books.db, &procedure_id);
    let money = journal::standing_money_on_procedure(&books.db, &procedure_id).unwrap();
    let journal = journal_rows(&books.db);
    clinical_corrections::revise_procedure(
        &books.db,
        &request("revise", "hash"),
        &crown_revision(&procedure_id, quadrant("upper_left")),
    )
    .unwrap();
    let after = procedure(&books.db, &procedure_id);
    let mut expected = before.clone();
    expected.targets[0].tooth = None;
    expected.targets[0].surfaces = None;
    expected.targets[0].region_kind = Some("quadrant".to_string());
    expected.targets[0].region = Some("upper_left".to_string());
    expected.targets[0].last_event_id = after.targets[0].last_event_id.clone();
    expected.last_event_id = after.last_event_id.clone();
    assert_eq!(after, expected);
    assert_eq!(after.fee_cents, Some(PRACTICE_FEE));
    assert_eq!(catalog_fee_cents(&books.db), CATALOG_FEE_AFTER_CHARGE);
    assert_eq!(journal_rows(&books.db), journal);
    assert_eq!(
        journal::standing_money_on_procedure(&books.db, &procedure_id).unwrap(),
        money
    );
    assert_procedure_replays(&books.db, &procedure_id);
}

#[test]
fn reversing_the_charge_lets_the_code_of_a_charged_procedure_change_and_the_fee_is_looked_up_again()
{
    let books = books();
    insert_code(&books.db, OTHER_CODE, "T0003");
    insert_fee(
        &books.db,
        PRACTICE_SCHEDULE,
        OTHER_CODE,
        Some(OTHER_CODE_FEE),
    );
    let procedure_id = charged_crown(&books);
    let before = procedure(&books.db, &procedure_id);
    let events = chart_events(&books.db);
    let journal = journal_rows(&books.db);
    let revision = RevisedProcedure {
        procedure_code_id: OTHER_CODE,
        ..crown_revision(&procedure_id, tooth("14", Some("MOD")))
    };
    let refused =
        clinical_corrections::revise_procedure(&books.db, &request("revise", "hash"), &revision);
    assert!(matches!(
        refusal(refused),
        ClinicalError::ProcedureMoneyFieldChanged
    ));
    assert_eq!(procedure(&books.db, &procedure_id), before);
    assert_eq!(chart_events(&books.db), events);
    assert_eq!(journal_rows(&books.db), journal);
    let entry_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT entry.id FROM journal_entry entry \
             JOIN command ON command.id = entry.command_id \
             WHERE command.operation = 'post_charge'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    journal::reverse_entry(
        &books.db,
        &request("reverse", "hash"),
        &entry_id,
        service_date(),
    )
    .unwrap();
    let after_reverse = journal_rows(&books.db);
    assert_eq!(after_reverse.0, journal.0 + 1);
    clinical_corrections::revise_procedure(&books.db, &request("revise-code", "hash"), &revision)
        .unwrap();
    let stored = procedure(&books.db, &procedure_id);
    assert_eq!(stored.procedure_code_id, OTHER_CODE);
    assert_eq!(stored.fee_cents, Some(OTHER_CODE_FEE));
    assert_eq!(journal_rows(&books.db), after_reverse);
    assert!(
        !journal::standing_money_on_procedure(&books.db, &procedure_id)
            .unwrap()
            .posted
    );
}

#[test]
fn a_procedure_whose_charge_was_reversed_can_be_entered_in_error() {
    let books = books();
    let procedure_id = complete(&books);
    let entry_id =
        charges::post_charge(&books.db, &request("charge", "hash"), &procedure_id).unwrap();
    journal::reverse_entry(
        &books.db,
        &request("reverse", "hash"),
        &entry_id,
        service_date(),
    )
    .unwrap();
    enter_in_error(&books, "error", ClinicalStream::Procedure(&procedure_id)).unwrap();
    assert_eq!(
        status_of(&books.db, "procedure", &procedure_id),
        "entered_in_error"
    );
}

#[test]
fn correcting_an_unknown_procedure_or_finding_is_refused() {
    let books = books();
    insert_prakari_any_corrector(&books.db);
    let unknown = "01JA00000000000000000000FF";
    let correct = |key, stream| {
        clinical_corrections::enter_in_error(
            &books.db,
            &request_by(PRAKARI_ANY_CORRECTOR, key, "hash"),
            stream,
            "wrong patient",
        )
    };
    assert!(matches!(
        refusal(correct("p", ClinicalStream::Procedure(unknown))),
        ClinicalError::UnknownProcedure
    ));
    assert!(matches!(
        refusal(correct("f", ClinicalStream::Finding(unknown))),
        ClinicalError::UnknownFinding
    ));
}

#[test]
fn revising_a_finding_appends_a_revised_event_and_rewrites_its_target() {
    let books = books();
    let finding_id = record(&books);
    let recorded = events(&books.db, StreamType::Finding, &finding_id);
    let before = clinical::stored_finding(&books.db, &READER, &finding_id)
        .unwrap()
        .unwrap();
    clinical_corrections::revise_finding(
        &books.db,
        &request("revise", "hash"),
        &finding_revision(&finding_id),
    )
    .unwrap();
    let stream = events(&books.db, StreamType::Finding, &finding_id);
    assert_eq!(stream.len(), 2);
    assert_eq!(stream[0], recorded[0]);
    assert_eq!(stream[1].event_type, "revised");
    assert_eq!(
        payload_text(&books.db, &stream[1], "$.reason").as_deref(),
        Some("it was a crown on 3")
    );
    let stored = clinical::stored_finding(&books.db, &READER, &finding_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.finding_type, "existing_crown");
    assert_eq!(stored.observed_on, "2026-10-21");
    assert_eq!(stored.material.as_deref(), Some("porcelain_ceramic"));
    assert_eq!(stored.recorded_at, before.recorded_at);
    assert_eq!(stored.status, "recorded");
    assert_eq!(stored.last_event_id, stream[1].id);
    assert_eq!(stored.targets.len(), 1);
    assert_eq!(stored.targets[0].tooth.as_deref(), Some("3"));
    assert_eq!(stored.targets[0].surfaces, None);
    assert_eq!(stored.targets[0].last_event_id, stream[1].id);
    assert_finding_replays(&books.db, &finding_id);
}

#[test]
fn a_finding_revision_must_satisfy_the_finding_type_scope_rules() {
    let books = books();
    let finding_id = record(&books);
    let before = chart_events(&books.db);
    let crown_with_surfaces = RevisedFinding {
        target: Some(tooth("3", Some("MO"))),
        ..finding_revision(&finding_id)
    };
    let caries_without_surfaces = RevisedFinding {
        finding_type: "caries",
        material: None,
        ..finding_revision(&finding_id)
    };
    let other_without_label = RevisedFinding {
        finding_type: "existing_other",
        material: None,
        ..finding_revision(&finding_id)
    };
    let region_only = RevisedFinding {
        target: Some(whole_mouth()),
        ..finding_revision(&finding_id)
    };
    for (key, revised, expected) in [
        ("crown", crown_with_surfaces, "SurfacesNotAllowed"),
        ("caries", caries_without_surfaces, "SurfacesRequired"),
        ("other", other_without_label, "LabelRequired"),
        ("region", region_only, "ToothTargetRequired"),
    ] {
        let outcome =
            clinical_corrections::revise_finding(&books.db, &request(key, "hash"), &revised);
        assert_eq!(format!("{:?}", refusal(outcome)), expected);
    }
    assert_eq!(chart_events(&books.db), before);
    assert_eq!(
        clinical::stored_finding(&books.db, &READER, &finding_id)
            .unwrap()
            .unwrap()
            .finding_type,
        "existing_restoration"
    );
}

fn upper_arch() -> AnatomicalTargetInput<'static> {
    AnatomicalTargetInput {
        numbering_system: Some(UNIVERSAL),
        tooth: None,
        surfaces: None,
        region_kind: Some("arch"),
        region: Some("upper"),
    }
}

fn record_upper_denture(books: &Books) -> String {
    clinical::record_finding(
        &books.db,
        &request("record-denture", "hash"),
        &RecordedFinding {
            finding_type: "existing_denture_full",
            target: Some(upper_arch()),
            material: None,
            ..existing_restoration(&books.chart_id)
        },
    )
    .unwrap()
    .finding_id
}

fn denture_revision<'a>(
    finding_id: &'a str,
    finding_type: &'a str,
    target: Option<AnatomicalTargetInput<'a>>,
) -> RevisedFinding<'a> {
    RevisedFinding {
        finding_type,
        target,
        material: None,
        ..finding_revision(finding_id)
    }
}

#[test]
fn a_denture_revision_cannot_move_the_denture_onto_a_tooth() {
    let books = books();
    let finding_id = record_upper_denture(&books);
    let before = chart_events(&books.db);
    for (key, target) in [
        ("tooth", Some(tooth("3", None))),
        ("surfaces", Some(tooth("3", Some("MO")))),
        ("whole-mouth", Some(whole_mouth())),
        ("untargeted", None),
    ] {
        let outcome = clinical_corrections::revise_finding(
            &books.db,
            &request(key, "hash"),
            &denture_revision(&finding_id, "existing_denture_partial", target),
        );
        assert_eq!(
            format!("{:?}", refusal(outcome)),
            "ArchTargetRequired",
            "{key}"
        );
    }
    assert_eq!(chart_events(&books.db), before);
}

#[test]
fn a_tooth_finding_revision_cannot_move_onto_an_arch() {
    let books = books();
    let finding_id = record(&books);
    let outcome = clinical_corrections::revise_finding(
        &books.db,
        &request("to-arch", "hash"),
        &RevisedFinding {
            target: Some(upper_arch()),
            ..finding_revision(&finding_id)
        },
    );
    assert_eq!(format!("{:?}", refusal(outcome)), "ToothTargetRequired");
}

#[test]
fn a_denture_revision_may_switch_arch_and_type() {
    let books = books();
    let finding_id = record_upper_denture(&books);
    let lower = AnatomicalTargetInput {
        region: Some("lower"),
        ..upper_arch()
    };
    clinical_corrections::revise_finding(
        &books.db,
        &request("lower-partial", "hash"),
        &denture_revision(&finding_id, "existing_denture_partial", Some(lower)),
    )
    .unwrap();
    let stored = clinical::stored_finding(&books.db, &READER, &finding_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.finding_type, "existing_denture_partial");
    let region: String = books
        .db
        .conn()
        .query_row(
            "SELECT region FROM anatomical_target WHERE finding_id = ?1",
            [&finding_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(region, "lower");
}

#[test]
fn resolving_a_finding_marks_it_resolved_on_the_given_date() {
    let books = books();
    let finding_id = record(&books);
    resolve(&books, "resolve", &finding_id).unwrap();
    let stream = events(&books.db, StreamType::Finding, &finding_id);
    assert_eq!(stream.len(), 2);
    assert_eq!(stream[1].event_type, "resolved");
    assert_eq!(
        payload_text(&books.db, &stream[1], "$.resolved_on").as_deref(),
        Some("2026-11-03")
    );
    assert_eq!(
        payload_text(&books.db, &stream[1], "$.reason").as_deref(),
        Some("restored today")
    );
    let stored = clinical::stored_finding(&books.db, &READER, &finding_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.status, "resolved");
    assert_eq!(stored.resolved_on.as_deref(), Some("2026-11-03"));
    assert_eq!(stored.last_event_id, stream[1].id);
    assert_finding_replays(&books.db, &finding_id);
}

#[test]
fn resolving_without_a_reason_is_allowed() {
    let books = books();
    let finding_id = record(&books);
    clinical_corrections::resolve_finding(
        &books.db,
        &request("resolve", "hash"),
        &finding_id,
        date("2026-11-03"),
        None,
    )
    .unwrap();
    assert_eq!(status_of(&books.db, "finding", &finding_id), "resolved");
}

#[test]
fn replay_refuses_a_resolved_event_after_the_finding_was_entered_in_error() {
    let books = books();
    let finding_id = record(&books);
    enter_in_error(&books, "error", ClinicalStream::Finding(&finding_id)).unwrap();
    let stored = clinical::stored_finding(&books.db, &READER, &finding_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.status, "entered_in_error");
    append_raw_event(&books.db, &finding_id, "resolved");
    let failure = clinical::replay_finding(&books.db, &READER, &finding_id)
        .expect_err("replay must refuse a resolution after entered in error");
    assert!(
        format!("{failure:?}").contains("EnteredInError"),
        "{failure:?}"
    );
    assert_eq!(
        clinical::stored_finding(&books.db, &READER, &finding_id)
            .unwrap()
            .unwrap()
            .status,
        "entered_in_error"
    );
}

#[test]
fn replay_refuses_a_revision_after_the_procedure_was_entered_in_error() {
    let books = books();
    let procedure_id = complete(&books);
    enter_in_error(&books, "error", ClinicalStream::Procedure(&procedure_id)).unwrap();
    append_raw_event(&books.db, &procedure_id, "revised");
    let failure = clinical::replay_procedure(&books.db, &READER, &procedure_id)
        .expect_err("replay must refuse a revision after entered in error");
    assert!(
        format!("{failure:?}").contains("EnteredInError"),
        "{failure:?}"
    );
    assert_eq!(
        clinical::stored_procedure(&books.db, &READER, &procedure_id)
            .unwrap()
            .unwrap()
            .status,
        "entered_in_error"
    );
}

#[test]
fn replay_refuses_a_second_live_completion_of_one_plan_item() {
    let books = books();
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
    let plan_item_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM treatment_plan_item WHERE version_id = ?1",
            [&version_id],
            |row| row.get(0),
        )
        .unwrap();
    let first = clinical::complete_procedure(
        &books.db,
        &request("complete", "complete"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: CODE,
            service_date: service_date(),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: tooth("14", Some("MOD")),
            plan_item_id: Some(&plan_item_id),
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id;
    let second = copy_completion_as_new_procedure(&books.db, &first);
    let failure = clinical::replay_procedure(&books.db, &READER, &second)
        .expect_err("replay must refuse a second live completion of one plan item");
    assert!(
        format!("{failure:?}").contains("ItemAlreadyCompleted"),
        "{failure:?}"
    );
    assert_procedure_replays(&books.db, &first);
    assert_eq!(count(&books.db, "SELECT COUNT(*) FROM procedure"), 1);
    let linked: String = books
        .db
        .conn()
        .query_row(
            "SELECT procedure_id FROM procedure_plan_item WHERE plan_item_id = ?1",
            [&plan_item_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(linked, first);
    assert!(
        clinical::stored_procedure(&books.db, &READER, &second)
            .unwrap()
            .is_none()
    );
}

#[test]
fn replay_of_an_entered_in_error_completion_matches_the_stored_row_after_the_plan_item_is_completed_again()
 {
    let books = books();
    let plan_item_id = one_plan_item(&books);
    let first = complete_on_plan_item(&books, "complete-a", &plan_item_id);
    enter_in_error(&books, "error", ClinicalStream::Procedure(&first)).unwrap();
    let second = complete_on_plan_item(&books, "complete-b", &plan_item_id);
    let stored = clinical::stored_procedure(&books.db, &READER, &first)
        .unwrap()
        .unwrap();
    assert_eq!(stored.status, "entered_in_error");
    assert_eq!(
        clinical::replay_procedure(&books.db, &READER, &first).unwrap(),
        Some(stored)
    );
    assert_procedure_replays(&books.db, &second);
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

fn complete_on_plan_item(books: &Books, key: &str, plan_item_id: &str) -> String {
    clinical::complete_procedure(
        &books.db,
        &request(key, key),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: CODE,
            service_date: service_date(),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: tooth("14", Some("MOD")),
            plan_item_id: Some(plan_item_id),
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id
}

fn copy_completion_as_new_procedure(db: &Db, procedure_id: &str) -> String {
    copy_completion_with_plan_item(db, procedure_id, None)
}

fn copy_completion_with_plan_item(
    db: &Db,
    procedure_id: &str,
    plan_item_id: Option<&str>,
) -> String {
    let second_procedure_id = "01JA0000000000000000000B02";
    let event_id = "01JA0000000000000000000E02";
    db.conn()
        .execute(
            "INSERT INTO chart_event \
             (id, chart_id, stream_type, stream_id, stream_seq, position, type, schema_version, \
              payload, recorded_at, user_id, command_id, hash_alg, prev_hash, hash) \
             SELECT ?1, chart_id, stream_type, ?2, 1, \
                    (SELECT MAX(position) + 1 FROM chart_event), type, schema_version, \
                    CASE WHEN ?4 IS NULL THEN payload ELSE json_set(payload, '$.plan_item_id', ?4) END, recorded_at, user_id, command_id, hash_alg, NULL, ?1 \
             FROM chart_event WHERE stream_id = ?3 AND stream_seq = 1",
            rusqlite::params![event_id, second_procedure_id, procedure_id, plan_item_id],
        )
        .unwrap();
    second_procedure_id.to_string()
}

fn append_raw_event(db: &Db, stream_id: &str, event_type: &str) {
    let event_id = format!("01JA000000000000000000R{event_type}");
    db.conn()
        .execute(
            "INSERT INTO chart_event \
             (id, chart_id, stream_type, stream_id, stream_seq, position, type, schema_version, \
              payload, recorded_at, user_id, command_id, hash_alg, prev_hash, hash) \
             SELECT ?1, chart_id, stream_type, stream_id, stream_seq + 1, \
                    (SELECT MAX(position) + 1 FROM chart_event), ?2, schema_version, \
                    '{}', recorded_at, user_id, command_id, hash_alg, hash, ?1 \
             FROM chart_event WHERE stream_id = ?3 ORDER BY stream_seq DESC LIMIT 1",
            rusqlite::params![event_id, event_type, stream_id],
        )
        .unwrap();
}

#[test]
fn only_a_recorded_finding_can_be_resolved() {
    let books = books();
    let resolved = record(&books);
    resolve(&books, "resolve", &resolved).unwrap();
    let again = resolve(&books, "resolve-again", &resolved);
    assert!(matches!(refusal(again), ClinicalError::FindingNotRecorded));
    let erroneous = clinical::record_finding(
        &books.db,
        &request("record-2", "hash"),
        &existing_restoration(&books.chart_id),
    )
    .unwrap()
    .finding_id;
    enter_in_error(&books, "error", ClinicalStream::Finding(&erroneous)).unwrap();
    let on_error = resolve(&books, "resolve-error", &erroneous);
    assert!(matches!(
        refusal(on_error),
        ClinicalError::EntryEnteredInError
    ));
}

#[test]
fn entering_a_finding_in_error_marks_the_row_and_keeps_the_recorded_event() {
    let books = books();
    let finding_id = record(&books);
    let recorded = events(&books.db, StreamType::Finding, &finding_id);
    enter_in_error(&books, "error", ClinicalStream::Finding(&finding_id)).unwrap();
    let stream = events(&books.db, StreamType::Finding, &finding_id);
    assert_eq!(stream[0], recorded[0]);
    assert_eq!(stream[1].event_type, "entered_in_error");
    let stored = clinical::stored_finding(&books.db, &READER, &finding_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.status, "entered_in_error");
    assert_eq!(stored.last_event_id, stream[1].id);
    let revised = clinical_corrections::revise_finding(
        &books.db,
        &request("revise", "hash"),
        &finding_revision(&finding_id),
    );
    assert!(matches!(
        refusal(revised),
        ClinicalError::EntryEnteredInError
    ));
}

#[test]
fn replay_follows_a_finding_through_revision_resolution_and_error() {
    let books = books();
    let finding_id = record(&books);
    clinical_corrections::revise_finding(
        &books.db,
        &request("revise", "hash"),
        &finding_revision(&finding_id),
    )
    .unwrap();
    assert_finding_replays(&books.db, &finding_id);
    resolve(&books, "resolve", &finding_id).unwrap();
    assert_finding_replays(&books.db, &finding_id);
    clinical_corrections::revise_finding(
        &books.db,
        &request("revise-resolved", "hash"),
        &RevisedFinding {
            reason: "crown was gold",
            material: Some(Material::Gold),
            ..finding_revision(&finding_id)
        },
    )
    .unwrap();
    let after_revising_resolved = clinical::stored_finding(&books.db, &READER, &finding_id)
        .unwrap()
        .unwrap();
    assert_eq!(after_revising_resolved.status, "resolved");
    assert_eq!(
        after_revising_resolved.resolved_on.as_deref(),
        Some("2026-11-03")
    );
    assert_finding_replays(&books.db, &finding_id);
    enter_in_error(&books, "error", ClinicalStream::Finding(&finding_id)).unwrap();
    assert_finding_replays(&books.db, &finding_id);
}

#[test]
fn the_procedure_row_equals_the_replay_of_its_stream_after_every_command() {
    let books = books_with_other_provider();
    let procedure_id = complete(&books);
    assert_procedure_replays(&books.db, &procedure_id);
    clinical_corrections::revise_procedure(
        &books.db,
        &request("revise", "hash"),
        &revision(&procedure_id),
    )
    .unwrap();
    assert_procedure_replays(&books.db, &procedure_id);
    enter_in_error(&books, "error", ClinicalStream::Procedure(&procedure_id)).unwrap();
    assert_procedure_replays(&books.db, &procedure_id);
}

fn complete_from_plan_item(books: &Books) -> (String, String) {
    let version_id = plans::save_plan_version(
        &books.db,
        &request("plan", "hash"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &books.chart_id,
            },
            label: "Option A",
            items: &[PlannedItem {
                procedure_code_id: CODE,
                phase: 1,
                target: Some(tooth("14", Some("MOD"))),
                material: None,
                alloy: None,
            }],
        },
    )
    .unwrap()
    .version_id;
    let plan_item_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM treatment_plan_item WHERE version_id = ?1",
            [&version_id],
            |row| row.get(0),
        )
        .unwrap();
    let procedure_id = clinical::complete_procedure(
        &books.db,
        &request("complete", "hash"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: CODE,
            service_date: service_date(),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: tooth("14", Some("MOD")),
            plan_item_id: Some(&plan_item_id),
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id;
    (procedure_id, plan_item_id)
}

fn plan_links(db: &Db, procedure_id: &str) -> Vec<(String, String)> {
    let mut statement = db
        .conn()
        .prepare(
            "SELECT plan_item_id, last_event_id FROM procedure_plan_item WHERE procedure_id = ?1",
        )
        .unwrap();
    statement
        .query_map([procedure_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn the_plan_item_link_equals_what_the_completed_event_of_the_stream_implies() {
    let books = books_with_other_provider();
    let (procedure_id, plan_item_id) = complete_from_plan_item(&books);
    let stream = events(&books.db, StreamType::Procedure, &procedure_id);
    let completed = &stream[0];
    assert_eq!(
        payload_text(&books.db, completed, "$.plan_item_id").as_deref(),
        Some(plan_item_id.as_str())
    );
    let implied = vec![(plan_item_id, completed.id.clone())];
    assert_eq!(plan_links(&books.db, &procedure_id), implied);
    clinical_corrections::revise_procedure(
        &books.db,
        &request("revise", "hash"),
        &revision(&procedure_id),
    )
    .unwrap();
    assert_eq!(plan_links(&books.db, &procedure_id), implied);
    enter_in_error(&books, "error", ClinicalStream::Procedure(&procedure_id)).unwrap();
    assert_eq!(
        plan_links(&books.db, &procedure_id),
        Vec::<(String, String)>::new()
    );
}

#[test]
fn a_procedure_completed_without_a_plan_item_has_no_plan_item_link() {
    let books = books();
    let procedure_id = complete(&books);
    assert!(plan_links(&books.db, &procedure_id).is_empty());
}

#[test]
fn finding_rows_equal_the_replay_of_their_streams_after_every_command() {
    let books = books();
    let finding_id = record(&books);
    assert_finding_replays(&books.db, &finding_id);
    clinical_corrections::revise_finding(
        &books.db,
        &request("revise", "hash"),
        &finding_revision(&finding_id),
    )
    .unwrap();
    assert_finding_replays(&books.db, &finding_id);
    resolve(&books, "resolve", &finding_id).unwrap();
    assert_finding_replays(&books.db, &finding_id);
    let erroneous = clinical::record_finding(
        &books.db,
        &request("erroneous", "hash"),
        &existing_restoration(&books.chart_id),
    )
    .unwrap()
    .finding_id;
    assert_finding_replays(&books.db, &erroneous);
    enter_in_error(&books, "error", ClinicalStream::Finding(&erroneous)).unwrap();
    assert_finding_replays(&books.db, &erroneous);
    assert_finding_replays(&books.db, &finding_id);
}

#[test]
fn undoing_a_completion_enters_the_procedure_in_error_and_replay_agrees() {
    let books = books();
    let procedure_id = complete(&books);
    let command_id = creating_command(&books.db, StreamType::Procedure, &procedure_id);
    undo(&books, "undo", &command_id).unwrap();
    assert_eq!(
        status_of(&books.db, "procedure", &procedure_id),
        "entered_in_error"
    );
    assert_procedure_replays(&books.db, &procedure_id);
}

#[test]
fn undo_is_refused_once_a_created_stream_has_a_later_event() {
    let books = books_with_other_provider();
    let procedure_id = complete(&books);
    let command_id = creating_command(&books.db, StreamType::Procedure, &procedure_id);
    clinical_corrections::revise_procedure(
        &books.db,
        &request("revise", "hash"),
        &revision(&procedure_id),
    )
    .unwrap();
    let before = chart_events(&books.db);
    let outcome = undo(&books, "undo", &command_id);
    assert!(matches!(
        refusal(outcome),
        ClinicalError::StreamChangedAfterCommand
    ));
    assert_eq!(chart_events(&books.db), before);
    assert_eq!(
        status_of(&books.db, "procedure", &procedure_id),
        "completed"
    );
}

#[test]
fn undo_is_refused_for_a_command_that_created_no_clinical_stream() {
    let books = books_with_other_provider();
    let procedure_id = complete(&books);
    clinical_corrections::revise_procedure(
        &books.db,
        &request("revise", "hash"),
        &revision(&procedure_id),
    )
    .unwrap();
    let revise_command = events(&books.db, StreamType::Procedure, &procedure_id)[1]
        .command_id
        .clone();
    let before = chart_events(&books.db);
    insert_prakari_any_corrector(&books.db);
    assert!(matches!(
        refusal(undo(&books, "undo-revise", &revise_command)),
        ClinicalError::CommandCreatedNoClinicalStream
    ));
    assert!(matches!(
        refusal(clinical_corrections::undo(
            &books.db,
            &request_by(PRAKARI_ANY_CORRECTOR, "undo-unknown", "hash"),
            "01JA00000000000000000000FF",
            "undo",
        )),
        ClinicalError::CommandCreatedNoClinicalStream
    ));
    assert_eq!(chart_events(&books.db), before);
}

#[test]
fn undo_of_a_charged_procedure_is_refused_while_the_money_stands() {
    let books = books();
    let procedure_id = complete(&books);
    let command_id = creating_command(&books.db, StreamType::Procedure, &procedure_id);
    charges::post_charge(&books.db, &request("charge", "hash"), &procedure_id).unwrap();
    assert!(matches!(
        refusal(undo(&books, "undo", &command_id)),
        ClinicalError::ProcedureHasPostedMoney
    ));
}

#[test]
fn each_correction_writes_a_success_audit_naming_the_patient_and_its_command() {
    let books = books_with_other_provider();
    let procedure_id = complete(&books);
    let finding_id = record(&books);
    clinical_corrections::revise_procedure(
        &books.db,
        &request("revise", "hash"),
        &revision(&procedure_id),
    )
    .unwrap();
    resolve(&books, "resolve", &finding_id).unwrap();
    enter_in_error(&books, "error", ClinicalStream::Finding(&finding_id)).unwrap();
    for (action, table, id) in [
        ("revise_procedure", "procedure", procedure_id.as_str()),
        ("resolve_finding", "finding", finding_id.as_str()),
        ("enter_in_error", "finding", finding_id.as_str()),
    ] {
        let audited: i64 = books
            .db
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM audit_event audit JOIN command ON command.id = audit.command_id \
                 WHERE audit.action = ?1 AND audit.target_table = ?2 AND audit.target_id = ?3 \
                   AND audit.patient_id = ?4 AND audit.outcome = 'success' \
                   AND command.operation = ?1",
                [action, table, id, &books.patient_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(audited, 1, "{action}");
    }
}

const OWN_ONLY_DENTIST: &str = "01JA0000000000000000000184";
const OWN_ONLY_ROLE: &str = "test-role-correct-own-only";

fn stored_procedure(books: &Books, procedure_id: &str) -> clinical::ProcedureProjection {
    clinical::stored_procedure(&books.db, &READER, procedure_id)
        .unwrap()
        .unwrap()
}

fn material_revision(
    procedure_id: &str,
    material: Option<Material>,
    alloy: Option<AlloyGrade>,
) -> RevisedProcedure<'_> {
    RevisedProcedure {
        material,
        alloy,
        reason: "it was a PFM high noble crown",
        ..revision(procedure_id)
    }
}

fn revise(books: &Books, key: &str, revision: &RevisedProcedure) -> Result<(), CommandError> {
    clinical_corrections::revise_procedure(&books.db, &request(key, "hash"), revision).map(|_| ())
}

#[test]
fn revising_a_procedure_changes_its_material_and_alloy_and_replay_agrees() {
    let books = books_with_other_provider();
    let procedure_id = complete(&books);
    revise(
        &books,
        "revise",
        &material_revision(
            &procedure_id,
            Some(Material::PorcelainFusedToMetal),
            Some(AlloyGrade::HighNoble),
        ),
    )
    .unwrap();
    let stored = stored_procedure(&books, &procedure_id);
    assert_eq!(stored.material.as_deref(), Some("porcelain_fused_to_metal"));
    assert_eq!(stored.alloy.as_deref(), Some("high_noble"));
    let stream = events(&books.db, StreamType::Procedure, &procedure_id);
    assert_eq!(
        payload_text(&books.db, &stream[1], "$.alloy").as_deref(),
        Some("high_noble")
    );
    assert_procedure_replays(&books.db, &procedure_id);
}

#[test]
fn revising_a_procedure_to_an_alloy_without_a_metal_material_is_refused_and_appends_nothing() {
    let books = books_with_other_provider();
    let procedure_id = complete(&books);
    let before = chart_events(&books.db);
    for material in [Some(Material::Composite), None] {
        let outcome = revise(
            &books,
            "revise",
            &material_revision(&procedure_id, material, Some(AlloyGrade::Base)),
        );
        assert!(
            matches!(refusal(outcome), ClinicalError::AlloyNotAllowed),
            "{material:?}"
        );
    }
    assert_eq!(chart_events(&books.db), before);
    assert_eq!(stored_procedure(&books, &procedure_id).alloy, None);
}

#[test]
fn revising_a_procedures_material_without_a_reason_is_refused_and_keeps_the_material() {
    let books = books_with_other_provider();
    let procedure_id = complete(&books);
    let outcome = revise(
        &books,
        "revise",
        &RevisedProcedure {
            reason: "",
            ..material_revision(&procedure_id, Some(Material::Gold), None)
        },
    );
    assert!(matches!(refusal(outcome), ClinicalError::ReasonRequired));
    assert_eq!(stored_procedure(&books, &procedure_id).material, None);
}

#[test]
fn revising_someone_elses_procedure_material_with_only_chart_correct_own_is_forbidden() {
    let books = books_with_other_provider();
    insert_user(&books.db, OWN_ONLY_DENTIST, "Dr. Own");
    create_role(
        &books.db,
        OWN_ONLY_ROLE,
        "Correct own only",
        &[Permission::ChartView, Permission::ChartCorrectOwn],
    );
    assign_role(&books.db, OWN_ONLY_DENTIST, OWN_ONLY_ROLE, None);
    let procedure_id = complete(&books);
    let outcome = clinical_corrections::revise_procedure(
        &books.db,
        &CommandRequest {
            user_id: OWN_ONLY_DENTIST,
            idempotency_key: "revise",
            request_hash: "hash",
        },
        &material_revision(&procedure_id, Some(Material::Gold), Some(AlloyGrade::Noble)),
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::ChartCorrectAny
        })
    ));
    let stored = stored_procedure(&books, &procedure_id);
    assert_eq!((stored.material, stored.alloy), (None, None));
}

#[test]
fn revising_a_completed_plan_item_can_change_the_material_it_carried_from_the_plan() {
    let books = books_with_other_provider();
    let version_id = plans::save_plan_version(
        &books.db,
        &request("plan", "hash"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &books.chart_id,
            },
            label: "Option A",
            items: &[PlannedItem {
                procedure_code_id: CODE,
                phase: 1,
                target: Some(tooth("14", Some("MOD"))),
                material: Some(Material::Gold),
                alloy: Some(AlloyGrade::HighNoble),
            }],
        },
    )
    .unwrap()
    .version_id;
    let plan_item_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM treatment_plan_item WHERE version_id = ?1",
            [&version_id],
            |row| row.get(0),
        )
        .unwrap();
    let procedure_id = clinical::complete_procedure(
        &books.db,
        &request("complete", "hash"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: CODE,
            service_date: service_date(),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: tooth("14", Some("MOD")),
            plan_item_id: Some(&plan_item_id),
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id;
    assert_eq!(
        stored_procedure(&books, &procedure_id).material.as_deref(),
        Some("gold")
    );
    revise(
        &books,
        "revise",
        &material_revision(
            &procedure_id,
            Some(Material::PorcelainFusedToMetal),
            Some(AlloyGrade::Base),
        ),
    )
    .unwrap();
    let stored = stored_procedure(&books, &procedure_id);
    assert_eq!(stored.material.as_deref(), Some("porcelain_fused_to_metal"));
    assert_eq!(stored.alloy.as_deref(), Some("base"));
    assert_procedure_replays(&books.db, &procedure_id);
}

fn pfm_crown_revision(finding_id: &str, alloy: Option<AlloyGrade>) -> RevisedFinding<'_> {
    RevisedFinding {
        material: Some(Material::PorcelainFusedToMetal),
        alloy,
        ..finding_revision(finding_id)
    }
}

#[test]
fn revising_a_finding_can_add_an_alloy_and_replay_agrees() {
    let books = books();
    let finding_id = record(&books);
    clinical_corrections::revise_finding(
        &books.db,
        &request("revise", "hash"),
        &pfm_crown_revision(&finding_id, Some(AlloyGrade::Noble)),
    )
    .unwrap();
    let stored = clinical::stored_finding(&books.db, &READER, &finding_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.alloy.as_deref(), Some("noble"));
    assert_finding_replays(&books.db, &finding_id);
}

#[test]
fn revising_a_finding_to_an_alloy_on_a_non_metal_material_is_refused_and_appends_nothing() {
    let books = books();
    let finding_id = record(&books);
    let before = chart_events(&books.db);
    let outcome = clinical_corrections::revise_finding(
        &books.db,
        &request("revise", "hash"),
        &RevisedFinding {
            material: Some(Material::PorcelainCeramic),
            ..pfm_crown_revision(&finding_id, Some(AlloyGrade::HighNoble))
        },
    );
    assert!(matches!(refusal(outcome), ClinicalError::AlloyNotAllowed));
    assert_eq!(chart_events(&books.db), before);
}

#[test]
fn replay_refuses_a_completion_naming_an_item_that_was_never_added() {
    let books = books();
    let procedure_id = complete(&books);
    let bogus_item = "never-added-plan-item";
    let copied = copy_completion_with_plan_item(&books.db, &procedure_id, Some(bogus_item));
    let failure = clinical::replay_procedure(&books.db, &READER, &copied).unwrap_err();
    let CommandError::Database(rusqlite::Error::FromSqlConversionFailure(_, _, cause)) = failure
    else {
        panic!("unexpected error: {failure:?}")
    };
    assert_eq!(cause.to_string(), "UnknownPlanItem");
}

#[test]
fn revising_a_procedure_without_a_tooth_or_region_is_refused_and_only_a_failed_audit_is_written() {
    assert_invalid_revision_target(
        AnatomicalTargetInput {
            numbering_system: None,
            tooth: None,
            surfaces: None,
            region_kind: None,
            region: None,
        },
        |error| assert!(matches!(error, ClinicalError::ExactlyOneToothOrRegion)),
    );
}

#[test]
fn revising_a_procedure_with_both_a_tooth_and_region_is_refused_and_only_a_failed_audit_is_written()
{
    assert_invalid_revision_target(
        AnatomicalTargetInput {
            region_kind: Some("quadrant"),
            region: Some("upper_right"),
            ..tooth("14", None)
        },
        |error| assert!(matches!(error, ClinicalError::ExactlyOneToothOrRegion)),
    );
}

fn assert_invalid_revision_target(
    target: AnatomicalTargetInput<'_>,
    check: impl Fn(ClinicalError),
) {
    for revise_target_only in [false, true] {
        let books = books_with_other_provider();
        let procedure_id = complete(&books);
        let before = stored_procedure(&books, &procedure_id);
        let before_events = chart_events(&books.db);
        let before_commands = count(&books.db, "SELECT COUNT(*) FROM command");
        let before_audits = count(&books.db, "SELECT COUNT(*) FROM audit_event");
        let outcome = if revise_target_only {
            clinical_corrections::revise_procedure_target(
                &books.db,
                &request("revise", "hash"),
                &procedure_id,
                None,
                target,
                "reason",
            )
        } else {
            clinical_corrections::revise_procedure(
                &books.db,
                &request("revise", "hash"),
                &RevisedProcedure {
                    target,
                    ..revision(&procedure_id)
                },
            )
        };
        check(refusal(outcome));
        assert_eq!(chart_events(&books.db), before_events);
        assert_eq!(
            count(&books.db, "SELECT COUNT(*) FROM command"),
            before_commands
        );
        assert_eq!(
            count(&books.db, "SELECT COUNT(*) FROM audit_event"),
            before_audits + 1
        );
        let outcomes = books
            .db
            .conn()
            .prepare("SELECT outcome FROM audit_event WHERE action = 'revise_procedure'")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(outcomes, vec!["failed"]);
        assert_eq!(stored_procedure(&books, &procedure_id), before);
    }
}

#[test]
fn revising_a_procedure_with_surfaces_but_no_tooth_is_refused_and_writes_nothing() {
    assert_invalid_revision_target(
        AnatomicalTargetInput {
            tooth: None,
            surfaces: Some("O"),
            numbering_system: Some("universal"),
            region_kind: Some("arch"),
            region: Some("upper"),
        },
        |error| assert!(matches!(error, ClinicalError::SurfacesWithoutTooth)),
    );
}

#[test]
fn revising_a_procedure_with_a_region_kind_but_no_name_is_refused_and_writes_nothing() {
    assert_invalid_revision_target(
        AnatomicalTargetInput {
            tooth: None,
            surfaces: None,
            numbering_system: Some("universal"),
            region_kind: Some("arch"),
            region: None,
        },
        |error| assert!(matches!(error, ClinicalError::RegionNameRequired)),
    );
}

#[test]
fn revising_a_procedure_with_a_region_name_but_no_kind_is_refused_and_writes_nothing() {
    assert_invalid_revision_target(
        AnatomicalTargetInput {
            tooth: Some("14"),
            surfaces: None,
            numbering_system: Some("universal"),
            region_kind: None,
            region: Some("upper_right"),
        },
        |error| assert!(matches!(error, ClinicalError::RegionNameNotAllowed)),
    );
}

#[test]
fn revising_a_procedure_with_no_numbering_system_is_refused_and_writes_nothing() {
    assert_invalid_revision_target(
        AnatomicalTargetInput {
            tooth: Some("14"),
            surfaces: None,
            numbering_system: None,
            region_kind: None,
            region: None,
        },
        |error| assert!(matches!(error, ClinicalError::NumberingSystemRequired)),
    );
}

#[test]
fn revising_a_procedure_with_an_unknown_region_kind_is_refused_and_writes_nothing() {
    assert_invalid_revision_target(
        AnatomicalTargetInput {
            tooth: None,
            surfaces: None,
            numbering_system: Some("universal"),
            region_kind: Some("room"),
            region: None,
        },
        |error| assert!(matches!(error, ClinicalError::InvalidRegion)),
    );
}
