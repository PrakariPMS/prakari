use crate::common::*;
use prakari::chart_events::{self, ImportedSource, Provenance, StreamType};
use prakari::clinical::ClinicalError;
use prakari::commands::{CommandError, CommandRequest};
use prakari::history::{
    self, AllergyAction, AllergyStatus, ChartHistoryEntry, EntryDetails, HistoryAction, HistoryKind,
};
use prakari::imports::{self, ExternalChart, ImportError, ImportedFact};
use prakari::local_time::LocalRange;
use prakari::schedule::{self, BookingError, NewAppointment};

const SOURCE: &str = "elm-street-dental";
const CHART_NAME: &str = "Ada Lovelace (Elm Street Dental)";
const IMPORT_OPERATION: &str = "import_external_chart";
const COPY_OPERATION: &str = "copy_imported_fact";
const REVIEWER: &str = "01JA0000000000000000000011";
const KINDS: [HistoryKind; 3] = [
    HistoryKind::Allergy,
    HistoryKind::Medication,
    HistoryKind::Problem,
];

fn fact(kind: HistoryKind, external_id: &'static str, name: &'static str) -> ImportedFact<'static> {
    ImportedFact {
        kind,
        external_id,
        details: EntryDetails {
            name,
            detail: Some("from the other practice"),
            source: None,
        },
    }
}

fn three_facts() -> [ImportedFact<'static>; 3] {
    [
        fact(HistoryKind::Allergy, "allergy-11", "Penicillin"),
        fact(HistoryKind::Medication, "medication-12", "Warfarin"),
        fact(HistoryKind::Problem, "problem-13", "Hypertension"),
    ]
}

fn external_chart<'a>(books: &'a Books, facts: &'a [ImportedFact<'a>]) -> ExternalChart<'a> {
    ExternalChart {
        patient_id: &books.patient_id,
        source: SOURCE,
        external_id: "ext-pat-77",
        name: CHART_NAME,
        facts,
    }
}

fn import(books: &Books, key: &str, facts: &[ImportedFact]) -> Result<String, CommandError> {
    imports::import_external_chart(&books.db, &request(key, key), &external_chart(books, facts))
}

fn reviewer_request(key: &str) -> CommandRequest<'_> {
    CommandRequest {
        user_id: REVIEWER,
        idempotency_key: key,
        request_hash: key,
    }
}

fn add_reviewer(books: &Books) {
    insert_user_with_template(&books.db, REVIEWER, "Dr. Reviewer", "dds");
}

fn copy(books: &Books, key: &str, kind: HistoryKind, id: &str) -> Result<String, CommandError> {
    imports::copy_imported_fact(&books.db, &reviewer_request(key), kind, id)
}

fn import_refusal<T: std::fmt::Debug>(outcome: Result<T, CommandError>) -> ImportError {
    match outcome {
        Err(CommandError::Import(refusal)) => refusal,
        other => panic!("expected an import refusal, got {other:?}"),
    }
}

fn imported_entry_id(books: &Books, chart_id: &str, kind: HistoryKind) -> String {
    let table = table(kind);
    books
        .db
        .conn()
        .query_row(
            &format!("SELECT id FROM {table} WHERE chart_id = ?1"),
            [chart_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn last_event_id(books: &Books, kind: HistoryKind, id: &str) -> String {
    history::stored_entry(&books.db, &READER, kind, id)
        .unwrap()
        .unwrap()
        .last_event_id
}

fn table(kind: HistoryKind) -> &'static str {
    match kind {
        HistoryKind::Allergy => "allergy",
        HistoryKind::Medication => "medication",
        HistoryKind::Problem => "problem",
        HistoryKind::RiskFlag => "risk_flag",
        HistoryKind::VitalSign => "vital_sign",
    }
}

fn stream_type(kind: HistoryKind) -> StreamType {
    match kind {
        HistoryKind::Allergy => StreamType::Allergy,
        HistoryKind::Medication => StreamType::Medication,
        HistoryKind::Problem => StreamType::Problem,
        HistoryKind::RiskFlag => StreamType::RiskFlag,
        HistoryKind::VitalSign => StreamType::VitalSign,
    }
}

fn office_history(books: &Books, kind: HistoryKind) -> Vec<ChartHistoryEntry> {
    history::chart_history(&books.db, &READER, kind, &books.chart_id).unwrap()
}

fn source(chart_id: &str, event_id: &str) -> ImportedSource {
    ImportedSource {
        chart_id: chart_id.to_string(),
        chart_name: CHART_NAME.to_string(),
        event_id: event_id.to_string(),
    }
}

fn rows(books: &Books, table: &str) -> i64 {
    count(&books.db, &format!("SELECT COUNT(*) FROM {table}"))
}

fn commands_for(books: &Books, operation: &str) -> i64 {
    books
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM command WHERE operation = ?1",
            [operation],
            |row| row.get(0),
        )
        .unwrap()
}

fn audits(books: &Books, action: &str, outcome: &str) -> i64 {
    books
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event WHERE action = ?1 AND outcome = ?2",
            [action, outcome],
            |row| row.get(0),
        )
        .unwrap()
}

fn no_known_allergies(books: &Books, key: &str) {
    history::record_allergy(
        &books.db,
        &request(key, key),
        &AllergyAction::NoKnownAllergies {
            chart_id: &books.chart_id,
        },
    )
    .unwrap();
}

#[test]
fn import_creates_a_named_imported_chart_for_the_patient_beside_the_office_chart() {
    let books = books();
    let chart_id = import(&books, "import", &three_facts()).unwrap();
    let (patient_id, role, name, document_folder): (String, String, String, String) = books
        .db
        .conn()
        .query_row(
            "SELECT patient_id, role, name, document_folder FROM chart WHERE id = ?1",
            [&chart_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(patient_id, books.patient_id);
    assert_eq!(role, "imported");
    assert_eq!(name, CHART_NAME);
    assert_eq!(document_folder, chart_id);
    assert_ne!(chart_id, books.chart_id);
    assert_eq!(office_chart(&books.db, &books.patient_id), books.chart_id);
    assert_eq!(commands_for(&books, IMPORT_OPERATION), 1);
}

#[test]
fn import_maps_the_source_chart_and_each_source_fact_to_our_ids() {
    let books = books();
    let chart_id = import(&books, "import", &three_facts()).unwrap();
    let target = |entity_type: &str, raw_value: &str| -> String {
        books
            .db
            .conn()
            .query_row(
                "SELECT target_id FROM external_identifier \
                 WHERE source = ?1 AND entity_type = ?2 AND raw_value = ?3",
                [SOURCE, entity_type, raw_value],
                |row| row.get(0),
            )
            .unwrap()
    };
    assert_eq!(target("chart", "ext-pat-77"), chart_id);
    assert_eq!(
        target("allergy", "allergy-11"),
        imported_entry_id(&books, &chart_id, HistoryKind::Allergy)
    );
    assert_eq!(
        target("medication", "medication-12"),
        imported_entry_id(&books, &chart_id, HistoryKind::Medication)
    );
    assert_eq!(
        target("problem", "problem-13"),
        imported_entry_id(&books, &chart_id, HistoryKind::Problem)
    );
}

#[test]
fn imported_facts_are_recorded_events_on_the_imported_chart_whose_replay_matches_the_projection() {
    let books = books();
    let chart_id = import(&books, "import", &three_facts()).unwrap();
    let command_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM command WHERE operation = ?1",
            [IMPORT_OPERATION],
            |row| row.get(0),
        )
        .unwrap();
    for kind in KINDS {
        let id = imported_entry_id(&books, &chart_id, kind);
        let events = chart_events::read_stream(&books.db, stream_type(kind), &id).unwrap();
        assert_eq!(events.len(), 1, "{kind:?}");
        assert_eq!(events[0].chart_id, chart_id, "{kind:?}");
        assert_eq!(events[0].event_type, "recorded", "{kind:?}");
        assert_eq!(events[0].command_id, command_id, "{kind:?}");
        let stored = history::stored_entry(&books.db, &READER, kind, &id).unwrap();
        assert_eq!(
            stored,
            history::replay_entry(&books.db, &READER, kind, &id).unwrap(),
            "{kind:?}"
        );
        assert_eq!(stored.unwrap().status, "active", "{kind:?}");
    }
}

#[test]
fn import_writes_one_success_audit_naming_the_patient_and_the_command() {
    let books = books();
    let chart_id = import(&books, "import", &three_facts()).unwrap();
    let (target_table, target_id, patient_id, command_operation): (String, String, String, String) =
        books
            .db
            .conn()
            .query_row(
                "SELECT audit.target_table, audit.target_id, audit.patient_id, command.operation \
                 FROM audit_event audit JOIN command ON command.id = audit.command_id \
                 WHERE audit.action = ?1 AND audit.outcome = 'success'",
                [IMPORT_OPERATION],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
    assert_eq!(target_table, "chart");
    assert_eq!(target_id, chart_id);
    assert_eq!(patient_id, books.patient_id);
    assert_eq!(command_operation, IMPORT_OPERATION);
}

#[test]
fn before_copy_the_office_chart_history_shows_each_imported_fact_unreviewed_with_its_source() {
    let books = books();
    let facts = three_facts();
    let chart_id = import(&books, "import", &facts).unwrap();
    for imported in facts {
        let id = imported_entry_id(&books, &chart_id, imported.kind);
        let history = office_history(&books, imported.kind);
        assert_eq!(history.len(), 1, "{:?}", imported.kind);
        assert_eq!(history[0].entry.id, id);
        assert_eq!(history[0].entry.name, imported.details.name);
        assert_eq!(
            history[0].provenance,
            Provenance::Unreviewed(source(
                &chart_id,
                &last_event_id(&books, imported.kind, &id)
            ))
        );
    }
}

#[test]
fn imported_facts_written_at_one_instant_are_listed_unreviewed_in_write_order() {
    for kind in KINDS {
        let books = books();
        let facts = [
            fact(kind, "fact-first", "Penicillin"),
            fact(kind, "fact-second", "Latex"),
        ];
        import(&books, "import", &facts).unwrap();
        let names: Vec<String> = office_history(&books, kind)
            .into_iter()
            .map(|listed| listed.entry.name)
            .collect();
        assert_eq!(names, ["Penicillin", "Latex"], "{kind:?}");
    }
}

#[test]
fn the_prescribing_allergy_check_on_the_office_chart_includes_an_unreviewed_imported_allergy() {
    let books = books();
    assert_eq!(
        history::allergy_status(&books.db, &READER, &books.chart_id).unwrap(),
        AllergyStatus::UnknownHistory
    );
    import(&books, "import", &three_facts()).unwrap();
    assert_eq!(
        history::allergy_status(&books.db, &READER, &books.chart_id).unwrap(),
        AllergyStatus::HasAllergies { active: 1 }
    );
}

#[test]
fn an_imported_allergy_overrides_an_earlier_no_known_allergies_in_the_prescribing_check() {
    let books = books();
    no_known_allergies(&books, "nka");
    import(&books, "import", &three_facts()).unwrap();
    assert_eq!(
        history::allergy_status(&books.db, &READER, &books.chart_id).unwrap(),
        AllergyStatus::HasAllergies { active: 1 }
    );
}

#[test]
fn the_office_chart_chronological_list_includes_uncopied_imported_facts_marked_unreviewed() {
    let books = books();
    let chart_id = import(&books, "import", &three_facts()).unwrap();
    let list = chart_events::chronological_events(&books.db, &READER, &books.chart_id).unwrap();
    assert_eq!(list.len(), 3);
    for kind in KINDS {
        let id = imported_entry_id(&books, &chart_id, kind);
        let entry = list
            .iter()
            .find(|entry| entry.stream_id == id)
            .unwrap_or_else(|| panic!("{kind:?} missing from the office list"));
        assert_eq!(entry.stream_type, stream_type(kind).as_str());
        assert_eq!(
            entry.provenance,
            Provenance::Unreviewed(source(&chart_id, &entry.event_id))
        );
    }
}

#[test]
fn office_records_read_as_recorded_on_the_office_chart() {
    let books = books();
    history::record_problem(
        &books.db,
        &request("bruxism", "bruxism"),
        &HistoryAction::Record {
            chart_id: &books.chart_id,
            details: EntryDetails {
                name: "Bruxism",
                detail: None,
                source: None,
            },
        },
    )
    .unwrap();
    import(&books, "import", &three_facts()).unwrap();
    let problems = office_history(&books, HistoryKind::Problem);
    assert_eq!(problems.len(), 2);
    let own = problems
        .iter()
        .find(|entry| entry.entry.name == "Bruxism")
        .unwrap();
    assert_eq!(own.provenance, Provenance::Recorded);
    assert_eq!(own.entry.chart_id, books.chart_id);
}

#[test]
fn copy_appends_copied_from_import_as_the_first_event_of_a_new_office_stream_with_source_and_user()
{
    for kind in KINDS {
        let books = books();
        add_reviewer(&books);
        let chart_id = import(&books, "import", &three_facts()).unwrap();
        let imported_id = imported_entry_id(&books, &chart_id, kind);
        let source_event_id = last_event_id(&books, kind, &imported_id);
        let copy_id = copy(&books, "copy", kind, &imported_id).unwrap();
        assert_ne!(copy_id, imported_id, "{kind:?}");
        let events = chart_events::read_stream(&books.db, stream_type(kind), &copy_id).unwrap();
        assert_eq!(events.len(), 1, "{kind:?}");
        assert_eq!(events[0].chart_id, books.chart_id, "{kind:?}");
        assert_eq!(events[0].stream_seq, 1, "{kind:?}");
        assert_eq!(events[0].event_type, "copied_from_import", "{kind:?}");
        assert_eq!(events[0].user_id, REVIEWER, "{kind:?}");
        let named_source: String = books
            .db
            .conn()
            .query_row(
                "SELECT json_extract(?1, '$.source_event_id')",
                [&events[0].payload],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(named_source, source_event_id, "{kind:?}");
        assert_eq!(commands_for(&books, COPY_OPERATION), 1, "{kind:?}");
        assert_eq!(audits(&books, COPY_OPERATION, "success"), 1, "{kind:?}");
    }
}

#[test]
fn a_copied_fact_is_projected_on_the_office_chart_and_its_replay_matches() {
    for kind in KINDS {
        let books = books();
        add_reviewer(&books);
        let chart_id = import(&books, "import", &three_facts()).unwrap();
        let imported_id = imported_entry_id(&books, &chart_id, kind);
        let copy_id = copy(&books, "copy", kind, &imported_id).unwrap();
        let stored = history::stored_entry(&books.db, &READER, kind, &copy_id)
            .unwrap()
            .unwrap();
        let imported = history::stored_entry(&books.db, &READER, kind, &imported_id)
            .unwrap()
            .unwrap();
        assert_eq!(stored.chart_id, books.chart_id, "{kind:?}");
        assert_eq!(stored.name, imported.name, "{kind:?}");
        assert_eq!(stored.detail, imported.detail, "{kind:?}");
        assert_eq!(stored.status, "active", "{kind:?}");
        assert_eq!(
            Some(stored),
            history::replay_entry(&books.db, &READER, kind, &copy_id).unwrap(),
            "{kind:?}"
        );
    }
}

#[test]
fn after_copy_the_office_chart_history_shows_the_fact_reviewed_once_with_its_source() {
    for kind in KINDS {
        let books = books();
        add_reviewer(&books);
        let chart_id = import(&books, "import", &three_facts()).unwrap();
        let imported_id = imported_entry_id(&books, &chart_id, kind);
        let source_event_id = last_event_id(&books, kind, &imported_id);
        let copy_id = copy(&books, "copy", kind, &imported_id).unwrap();
        let history = office_history(&books, kind);
        assert_eq!(history.len(), 1, "{kind:?}");
        assert_eq!(history[0].entry.id, copy_id, "{kind:?}");
        assert_eq!(
            history[0].provenance,
            Provenance::CopiedFromImport(source(&chart_id, &source_event_id)),
            "{kind:?}"
        );
    }
}

#[test]
fn after_copy_the_chronological_list_shows_the_copy_instead_of_the_unreviewed_fact() {
    let books = books();
    add_reviewer(&books);
    let chart_id = import(&books, "import", &three_facts()).unwrap();
    let imported_id = imported_entry_id(&books, &chart_id, HistoryKind::Allergy);
    let source_event_id = last_event_id(&books, HistoryKind::Allergy, &imported_id);
    let copy_id = copy(&books, "copy", HistoryKind::Allergy, &imported_id).unwrap();
    let list = chart_events::chronological_events(&books.db, &READER, &books.chart_id).unwrap();
    assert_eq!(list.len(), 3);
    assert!(list.iter().all(|entry| entry.stream_id != imported_id));
    let copied = list
        .iter()
        .find(|entry| entry.stream_id == copy_id)
        .unwrap();
    assert_eq!(copied.event_type, "copied_from_import");
    assert_eq!(copied.user_id, REVIEWER);
    assert_eq!(
        copied.provenance,
        Provenance::CopiedFromImport(source(&chart_id, &source_event_id))
    );
    assert_eq!(
        list.iter()
            .filter(|entry| matches!(entry.provenance, Provenance::Unreviewed(_)))
            .count(),
        2
    );
}

#[test]
fn a_copied_allergy_is_counted_once_by_the_prescribing_check() {
    let books = books();
    add_reviewer(&books);
    let chart_id = import(&books, "import", &three_facts()).unwrap();
    let imported_id = imported_entry_id(&books, &chart_id, HistoryKind::Allergy);
    copy(&books, "copy", HistoryKind::Allergy, &imported_id).unwrap();
    assert_eq!(
        history::allergy_status(&books.db, &READER, &books.chart_id).unwrap(),
        AllergyStatus::HasAllergies { active: 1 }
    );
}

#[test]
fn copying_the_same_imported_fact_twice_is_refused_and_leaves_one_copy() {
    let books = books();
    add_reviewer(&books);
    let chart_id = import(&books, "import", &three_facts()).unwrap();
    let imported_id = imported_entry_id(&books, &chart_id, HistoryKind::Problem);
    copy(&books, "copy-1", HistoryKind::Problem, &imported_id).unwrap();
    let events_before = rows(&books, "chart_event");
    let refusal = import_refusal(copy(&books, "copy-2", HistoryKind::Problem, &imported_id));
    assert!(matches!(refusal, ImportError::FactAlreadyCopied));
    assert_eq!(rows(&books, "chart_event"), events_before);
    assert_eq!(commands_for(&books, COPY_OPERATION), 1);
    assert_eq!(audits(&books, COPY_OPERATION, "failed"), 1);
}

#[test]
fn repeating_a_copy_with_the_same_key_and_hash_returns_the_stored_copy() {
    let books = books();
    add_reviewer(&books);
    let chart_id = import(&books, "import", &three_facts()).unwrap();
    let imported_id = imported_entry_id(&books, &chart_id, HistoryKind::Medication);
    let first = copy(&books, "copy", HistoryKind::Medication, &imported_id).unwrap();
    let second = copy(&books, "copy", HistoryKind::Medication, &imported_id).unwrap();
    assert_eq!(first, second);
    assert_eq!(rows(&books, "medication"), 2);
}

#[test]
fn copying_an_office_chart_entry_is_refused() {
    let books = books();
    add_reviewer(&books);
    let own = history::record_medication(
        &books.db,
        &request("aspirin", "aspirin"),
        &HistoryAction::Record {
            chart_id: &books.chart_id,
            details: EntryDetails {
                name: "Aspirin",
                detail: None,
                source: None,
            },
        },
    )
    .unwrap();
    let refusal = import_refusal(copy(&books, "copy", HistoryKind::Medication, &own));
    assert!(matches!(refusal, ImportError::FactNotImported));
    assert_eq!(rows(&books, "medication"), 1);
    assert_eq!(commands_for(&books, COPY_OPERATION), 0);
}

#[test]
fn copying_an_unknown_fact_is_refused() {
    let books = books();
    add_reviewer(&books);
    let refusal = import_refusal(copy(&books, "copy", HistoryKind::Allergy, "missing"));
    assert!(matches!(refusal, ImportError::UnknownImportedFact));
    assert_eq!(commands_for(&books, COPY_OPERATION), 0);
}

#[test]
fn copying_with_the_wrong_kind_is_refused() {
    let books = books();
    add_reviewer(&books);
    let chart_id = import(&books, "import", &three_facts()).unwrap();
    let allergy_id = imported_entry_id(&books, &chart_id, HistoryKind::Allergy);
    let refusal = import_refusal(copy(&books, "copy", HistoryKind::Problem, &allergy_id));
    assert!(matches!(refusal, ImportError::UnknownImportedFact));
}

#[test]
fn no_known_allergies_on_the_office_chart_stays_separate_from_an_imported_chart_without_allergy_events()
 {
    let books = books();
    no_known_allergies(&books, "nka");
    let office_status = history::allergy_status(&books.db, &READER, &books.chart_id).unwrap();
    let chart_id = import(
        &books,
        "import",
        &[fact(HistoryKind::Medication, "medication-12", "Warfarin")],
    )
    .unwrap();
    assert!(matches!(
        office_status,
        AllergyStatus::NoKnownAllergies { .. }
    ));
    assert_eq!(
        history::allergy_status(&books.db, &READER, &books.chart_id).unwrap(),
        office_status
    );
    assert_eq!(
        history::allergy_status(&books.db, &READER, &chart_id).unwrap(),
        AllergyStatus::UnknownHistory
    );
    let reviews_on_imported_chart: i64 = books
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM chart_event WHERE chart_id = ?1 AND stream_type = 'history_review'",
            [&chart_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(reviews_on_imported_chart, 0);
}

#[test]
fn an_imported_chart_without_allergy_events_does_not_make_the_office_chart_reviewed_negative() {
    let books = books();
    import(
        &books,
        "import",
        &[fact(HistoryKind::Problem, "problem-13", "Hypertension")],
    )
    .unwrap();
    assert_eq!(
        history::allergy_status(&books.db, &READER, &books.chart_id).unwrap(),
        AllergyStatus::UnknownHistory
    );
}

#[test]
fn no_known_allergies_is_refused_while_an_unreviewed_imported_allergy_shows_on_the_office_chart() {
    let books = books();
    import(&books, "import", &three_facts()).unwrap();
    let outcome = history::record_allergy(
        &books.db,
        &request("nka", "nka"),
        &AllergyAction::NoKnownAllergies {
            chart_id: &books.chart_id,
        },
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Clinical(
            ClinicalError::ActiveAllergiesOnChart
        ))
    ));
    assert_eq!(
        history::allergy_status(&books.db, &READER, &books.chart_id).unwrap(),
        AllergyStatus::HasAllergies { active: 1 }
    );
}

#[test]
fn an_imported_chart_entered_in_error_shows_no_unreviewed_facts() {
    let books = books();
    let chart_id = import(&books, "import", &three_facts()).unwrap();
    execute(
        &books.db,
        "UPDATE chart SET record_state = 'entered_in_error' WHERE id = ?1",
        [&chart_id],
    );
    for kind in KINDS {
        assert!(office_history(&books, kind).is_empty(), "{kind:?}");
    }
    assert!(
        chart_events::chronological_events(&books.db, &READER, &books.chart_id)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        history::allergy_status(&books.db, &READER, &books.chart_id).unwrap(),
        AllergyStatus::UnknownHistory
    );
}

#[test]
fn copying_a_fact_from_an_imported_chart_entered_in_error_is_refused_and_writes_nothing() {
    let books = books();
    add_reviewer(&books);
    let chart_id = import(&books, "import", &three_facts()).unwrap();
    let imported_id = imported_entry_id(&books, &chart_id, HistoryKind::Allergy);
    execute(
        &books.db,
        "UPDATE chart SET record_state = 'entered_in_error' WHERE id = ?1",
        [&chart_id],
    );
    let events_before = rows(&books, "chart_event");
    let allergies_before = rows(&books, "allergy");
    let refusal = import_refusal(copy(&books, "copy", HistoryKind::Allergy, &imported_id));
    assert!(matches!(refusal, ImportError::ImportedChartEnteredInError));
    assert_eq!(rows(&books, "chart_event"), events_before);
    assert_eq!(rows(&books, "allergy"), allergies_before);
    assert_eq!(commands_for(&books, COPY_OPERATION), 0);
    assert_eq!(audits(&books, COPY_OPERATION, "failed"), 1);
    assert_eq!(audits(&books, COPY_OPERATION, "success"), 0);
}

#[test]
fn a_fact_on_an_active_imported_chart_still_copies_while_another_chart_is_entered_in_error() {
    let books = books();
    add_reviewer(&books);
    let mistaken = import(&books, "import", &three_facts()).unwrap();
    execute(
        &books.db,
        "UPDATE chart SET record_state = 'entered_in_error' WHERE id = ?1",
        [&mistaken],
    );
    let facts = [fact(HistoryKind::Allergy, "allergy-21", "Latex")];
    let active = imports::import_external_chart(
        &books.db,
        &request("import-2", "import-2"),
        &ExternalChart {
            patient_id: &books.patient_id,
            source: SOURCE,
            external_id: "ext-pat-78",
            name: CHART_NAME,
            facts: &facts,
        },
    )
    .unwrap();
    let imported_id = imported_entry_id(&books, &active, HistoryKind::Allergy);
    copy(&books, "copy", HistoryKind::Allergy, &imported_id).unwrap();
    assert_eq!(commands_for(&books, COPY_OPERATION), 1);
}

#[test]
fn another_patients_imported_chart_does_not_show_on_this_office_chart() {
    let books = books();
    let (other_patient, _) = new_patient(&books.db, "grace", "Grace", "Hopper");
    imports::import_external_chart(
        &books.db,
        &request("import", "import"),
        &ExternalChart {
            patient_id: &other_patient,
            source: SOURCE,
            external_id: "ext-pat-78",
            name: CHART_NAME,
            facts: &three_facts(),
        },
    )
    .unwrap();
    for kind in KINDS {
        assert!(office_history(&books, kind).is_empty(), "{kind:?}");
    }
    assert_eq!(
        history::allergy_status(&books.db, &READER, &books.chart_id).unwrap(),
        AllergyStatus::UnknownHistory
    );
}

#[test]
fn a_failed_import_rolls_back_the_chart_and_its_facts_and_leaves_no_command_row() {
    let books = books();
    let facts = [
        fact(HistoryKind::Allergy, "allergy-11", "Penicillin"),
        fact(HistoryKind::Allergy, "allergy-11", "Latex"),
    ];
    let refusal = import_refusal(import(&books, "import", &facts));
    assert!(matches!(
        refusal,
        ImportError::AlreadyImported {
            entity_type: "allergy",
            ..
        }
    ));
    assert_eq!(rows(&books, "chart"), 1);
    assert_eq!(rows(&books, "allergy"), 0);
    assert_eq!(rows(&books, "chart_event"), 0);
    assert_eq!(rows(&books, "external_identifier"), 0);
    assert_eq!(commands_for(&books, IMPORT_OPERATION), 0);
    assert_eq!(audits(&books, IMPORT_OPERATION, "failed"), 1);
    assert_eq!(audits(&books, IMPORT_OPERATION, "success"), 0);
}

#[test]
fn repeating_an_import_with_the_same_key_and_hash_returns_the_stored_chart_and_writes_nothing() {
    let books = books();
    let first = import(&books, "import", &three_facts()).unwrap();
    let events = rows(&books, "chart_event");
    let second = import(&books, "import", &three_facts()).unwrap();
    assert_eq!(first, second);
    assert_eq!(rows(&books, "chart"), 2);
    assert_eq!(rows(&books, "chart_event"), events);
    assert_eq!(rows(&books, "external_identifier"), 4);
    assert_eq!(commands_for(&books, IMPORT_OPERATION), 1);
}

#[test]
fn reusing_an_import_key_with_a_different_hash_is_refused_and_writes_nothing() {
    let books = books();
    import(&books, "import", &three_facts()).unwrap();
    let outcome = imports::import_external_chart(
        &books.db,
        &request("import", "different"),
        &external_chart(&books, &three_facts()),
    );
    assert!(matches!(
        outcome,
        Err(CommandError::IdempotencyKeyReused { .. })
    ));
    assert_eq!(rows(&books, "chart"), 2);
    assert_eq!(commands_for(&books, IMPORT_OPERATION), 1);
}

#[test]
fn reimporting_the_same_source_chart_under_a_new_key_is_refused() {
    let books = books();
    import(&books, "import-1", &three_facts()).unwrap();
    let refusal = import_refusal(import(&books, "import-2", &[]));
    assert!(matches!(
        refusal,
        ImportError::AlreadyImported {
            entity_type: "chart",
            ..
        }
    ));
    assert_eq!(rows(&books, "chart"), 2);
    assert_eq!(commands_for(&books, IMPORT_OPERATION), 1);
}

#[test]
fn an_import_for_an_unknown_patient_is_refused() {
    let books = books();
    let refusal = import_refusal(imports::import_external_chart(
        &books.db,
        &request("import", "import"),
        &ExternalChart {
            patient_id: "missing",
            source: SOURCE,
            external_id: "ext-pat-77",
            name: CHART_NAME,
            facts: &[],
        },
    ));
    assert!(matches!(refusal, ImportError::UnknownPatient));
    assert_eq!(rows(&books, "chart"), 1);
}

#[test]
fn an_import_without_a_chart_name_is_refused() {
    let books = books();
    let refusal = import_refusal(imports::import_external_chart(
        &books.db,
        &request("import", "import"),
        &ExternalChart {
            name: "  ",
            ..external_chart(&books, &[])
        },
    ));
    assert!(matches!(refusal, ImportError::ChartNameRequired));
    assert_eq!(rows(&books, "chart"), 1);
}

#[test]
fn an_imported_chart_cannot_be_recorded_on_by_an_ordinary_history_command() {
    let books = books();
    let chart_id = import(&books, "import", &[]).unwrap();
    let outcome = history::record_problem(
        &books.db,
        &request("record", "record"),
        &HistoryAction::Record {
            chart_id: &chart_id,
            details: EntryDetails {
                name: "Bruxism",
                detail: None,
                source: None,
            },
        },
    );
    assert!(matches!(outcome, Err(CommandError::Clinical(_))));
    assert_eq!(rows(&books, "problem"), 0);
}

fn visit() -> LocalRange<'static> {
    LocalRange {
        starts_local: Some("2026-11-10T09:00:00"),
        ends_local: Some("2026-11-10T10:00:00"),
        start_utc_offset: None,
        end_utc_offset: None,
    }
}

fn patient_only_booking(patient_id: &str) -> NewAppointment<'_> {
    NewAppointment {
        patient_id,
        office_id: PRAKARI_OFFICE,
        visit: visit(),
        operatory: None,
        dentist: None,
        hygienist: None,
        appointment_type_id: None,
    }
}

#[test]
fn book_appointment_naming_an_imported_chart_is_refused_and_books_nothing() {
    let books = books();
    let chart_id = import(&books, "import", &three_facts()).unwrap();
    let outcome = schedule::book_appointment(
        &books.db,
        &request("book", "book"),
        &patient_only_booking(&chart_id),
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Booking(BookingError::UnknownPatient))
    ));
    assert_eq!(rows(&books, "appointment"), 0);
    assert_eq!(commands_for(&books, "book_appointment"), 0);
}

#[test]
fn booking_a_patient_with_an_imported_chart_puts_the_appointment_on_the_office_chart() {
    let books = books();
    let chart_id = import(&books, "import", &three_facts()).unwrap();
    let booked = schedule::book_appointment(
        &books.db,
        &request("book", "book"),
        &patient_only_booking(&books.patient_id),
    )
    .unwrap();
    let appointment_chart: String = books
        .db
        .conn()
        .query_row(
            "SELECT chart_id FROM appointment WHERE id = ?1",
            [&booked.appointment_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(appointment_chart, books.chart_id);
    assert_ne!(appointment_chart, chart_id);
}

#[test]
fn historical_claims_and_opening_balances_migrate_without_fabricating_procedures() {
    let books = books();
    let cutoff = chrono::NaiveDate::from_ymd_opt(2025, 12, 31).unwrap();
    imports::import_opening_balance(
        &books.db,
        &request("open-bal", "open-bal"),
        &imports::OpeningBalance {
            chart_id: &books.chart_id,
            source: "legacy_pms",
            external_id: "pat-bal-1",
            cutoff_on: cutoff,
            balance_cents: 27_550,
        },
    )
    .unwrap();
    assert_eq!(rows(&books, "procedure"), 0);
    let ar_cents: i64 = books
        .db
        .conn()
        .query_row(
            "SELECT COALESCE(SUM(journal_line.debit_cents - journal_line.credit_cents), 0) \
             FROM journal_line \
             JOIN account ON account.id = journal_line.account_id \
             WHERE journal_line.chart_id = ?1 AND account.role = 'accounts_receivable'",
            [&books.chart_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(ar_cents, 27_550);

    let service_date = chrono::NaiveDate::from_ymd_opt(2014, 6, 15).unwrap();
    let claim_id = imports::import_historical_claim(
        &books.db,
        &request("hist-claim", "hist-claim"),
        &imports::HistoricalClaim {
            chart_id: &books.chart_id,
            source_system: "legacy_pms",
            source_claim_id: "LEG-CLM-500",
            carrier_name: "MetLife Dental",
            service_date,
            submitted_on: service_date.succ_opt(),
            status: "received",
            billed_cents: 24_000,
            paid_cents: 19_200,
            patient_cents: 4_800,
            note: Some("Historical EOB reference"),
        },
    )
    .unwrap();
    assert_eq!(rows(&books, "claim"), 0);
    assert_eq!(rows(&books, "imported_claim"), 1);

    let claims_view =
        prakari::claims::patient_claims(&books.db, &READER, &books.patient_id).unwrap();
    assert!(claims_view.claims.is_empty());
    assert_eq!(claims_view.historical_claims.len(), 1);
    let historical = &claims_view.historical_claims[0];
    assert_eq!(historical.id, claim_id);
    assert_eq!(historical.carrier_name, "MetLife Dental");
    assert_eq!(historical.service_date, service_date);
    assert_eq!(historical.billed_cents, 24_000);
    assert_eq!(historical.paid_cents, 19_200);
    assert_eq!(historical.patient_cents, 4_800);
    assert!(
        books
            .db
            .conn()
            .execute(
                "UPDATE imported_claim SET status = 'resubmitted' WHERE id = ?1",
                [&claim_id],
            )
            .is_err()
    );
    assert!(
        books
            .db
            .conn()
            .execute("DELETE FROM imported_claim WHERE id = ?1", [&claim_id])
            .is_err()
    );
}
