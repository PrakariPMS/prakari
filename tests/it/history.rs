use crate::common::*;
use prakari::chart_events::{self, StreamType};
use prakari::clinical::{self, AnatomicalTargetInput, ClinicalError, RecordedFinding};
use prakari::commands::CommandError;
use prakari::db::{Clock, Db};
use prakari::history::{
    self, AllergyAction, AllergyStatus, EntryAction, EntryDetails, EntryProjection, HistoryAction,
    HistoryCtx, HistoryEvent, HistoryKind, HistoryRefusal, HistoryState, LastReview, ReviewDetails,
    SupersededVersion,
};
use prakari::local_time::LocalRange;
use prakari::schedule::{self, NewAppointment};

const KINDS: [HistoryKind; 3] = [
    HistoryKind::Allergy,
    HistoryKind::Medication,
    HistoryKind::Problem,
];
const ALL_KINDS: [HistoryKind; 5] = [
    HistoryKind::Allergy,
    HistoryKind::Medication,
    HistoryKind::Problem,
    HistoryKind::RiskFlag,
    HistoryKind::VitalSign,
];
const NEW_KINDS: [HistoryKind; 2] = [HistoryKind::RiskFlag, HistoryKind::VitalSign];
const FIXED_INSTANT: &str = "2026-11-04T02:00:00.000Z";
const SECOND_USER: &str = "01JA0000000000000000000011";

fn stream_type(kind: HistoryKind) -> StreamType {
    match kind {
        HistoryKind::Allergy => StreamType::Allergy,
        HistoryKind::Medication => StreamType::Medication,
        HistoryKind::Problem => StreamType::Problem,
        HistoryKind::RiskFlag => StreamType::RiskFlag,
        HistoryKind::VitalSign => StreamType::VitalSign,
    }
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

fn details(name: &str) -> EntryDetails<'_> {
    EntryDetails {
        name,
        detail: Some("original detail"),
        source: None,
    }
}

fn apply(
    db: &Db,
    kind: HistoryKind,
    key: &str,
    action: &HistoryAction,
) -> Result<String, CommandError> {
    let request = request(key, key);
    match kind {
        HistoryKind::Allergy => {
            history::record_allergy(db, &request, &AllergyAction::Entry(*action))
        }
        HistoryKind::Medication => history::record_medication(db, &request, action),
        HistoryKind::Problem => history::record_problem(db, &request, action),
        HistoryKind::RiskFlag => history::record_risk_flag(db, &request, action),
        HistoryKind::VitalSign => history::record_vital_sign(db, &request, action),
    }
}

fn record(books: &Books, kind: HistoryKind, key: &str, name: &str) -> String {
    apply(
        &books.db,
        kind,
        key,
        &HistoryAction::Record {
            chart_id: &books.chart_id,
            details: details(name),
        },
    )
    .unwrap()
}

fn revise(books: &Books, kind: HistoryKind, key: &str, id: &str, name: &str, reason: &str) {
    apply(
        &books.db,
        kind,
        key,
        &HistoryAction::Revise {
            id,
            details: EntryDetails {
                name,
                detail: Some("revised detail"),
                source: None,
            },
            reason,
        },
    )
    .unwrap();
}

fn mark_in_error(
    books: &Books,
    kind: HistoryKind,
    key: &str,
    id: &str,
    reason: &str,
) -> Result<String, CommandError> {
    apply(
        &books.db,
        kind,
        key,
        &HistoryAction::EnteredInError { id, reason },
    )
}

fn no_known_allergies(books: &Books, key: &str, chart_id: &str) -> Result<String, CommandError> {
    history::record_allergy(
        &books.db,
        &request(key, key),
        &AllergyAction::NoKnownAllergies { chart_id },
    )
}

fn stored(books: &Books, kind: HistoryKind, id: &str) -> EntryProjection {
    history::stored_entry(&books.db, &READER, kind, id)
        .unwrap()
        .unwrap()
}

fn replayed(books: &Books, kind: HistoryKind, id: &str) -> EntryProjection {
    history::replay_entry(&books.db, &READER, kind, id)
        .unwrap()
        .unwrap()
}

fn rows(db: &Db, table: &str) -> i64 {
    count(db, &format!("SELECT COUNT(*) FROM {table}"))
}

fn add_second_user(books: &Books) {
    insert_user_with_template(&books.db, SECOND_USER, "Hygienist", "hyg");
}

fn second_user_request<'a>(key: &'a str) -> prakari::commands::CommandRequest<'a> {
    prakari::commands::CommandRequest {
        user_id: SECOND_USER,
        idempotency_key: key,
        request_hash: key,
    }
}

fn other_chart(books: &Books) -> String {
    let (patient_id, _) = new_patient(&books.db, "grace", "Grace", "Hopper");
    office_chart(&books.db, &patient_id)
}

fn is_refusal(
    outcome: &Result<String, CommandError>,
    expected: fn(&ClinicalError) -> bool,
) -> bool {
    matches!(outcome, Err(CommandError::Clinical(failure)) if expected(failure))
}

#[test]
fn recording_an_entry_appends_a_recorded_event_and_writes_the_projection() {
    for kind in KINDS {
        let books = books();
        let id = record(&books, kind, "record", "Penicillin");
        let events = chart_events::read_stream(&books.db, stream_type(kind), &id).unwrap();
        assert_eq!(events.len(), 1, "{kind:?}");
        assert_eq!(events[0].event_type, "recorded", "{kind:?}");
        assert_eq!(events[0].chart_id, books.chart_id, "{kind:?}");
        assert_eq!(events[0].user_id, PRAKARI_ACTOR, "{kind:?}");
        assert_eq!(events[0].recorded_at, FIXED_INSTANT, "{kind:?}");
        assert_eq!(
            stored(&books, kind, &id),
            EntryProjection {
                id: id.clone(),
                chart_id: books.chart_id.clone(),
                name: "Penicillin".to_string(),
                detail: Some("original detail".to_string()),
                source: None,
                status: "active".to_string(),
                last_event_id: events[0].id.clone(),
            },
            "{kind:?}"
        );
    }
}

#[test]
fn replay_matches_the_projection_after_record_revise_and_entered_in_error() {
    for kind in KINDS {
        let books = books();
        let id = record(&books, kind, "record", "Penicillin");
        assert_eq!(
            replayed(&books, kind, &id),
            stored(&books, kind, &id),
            "{kind:?}"
        );
        revise(&books, kind, "revise", &id, "Amoxicillin", "wrong drug");
        assert_eq!(
            replayed(&books, kind, &id),
            stored(&books, kind, &id),
            "{kind:?}"
        );
        assert_eq!(stored(&books, kind, &id).name, "Amoxicillin", "{kind:?}");
        mark_in_error(&books, kind, "error", &id, "wrong patient").unwrap();
        assert_eq!(
            replayed(&books, kind, &id),
            stored(&books, kind, &id),
            "{kind:?}"
        );
        assert_eq!(
            stored(&books, kind, &id).status,
            "entered_in_error",
            "{kind:?}"
        );
    }
}

fn assert_stored_matches_replay(books: &Books, kind: HistoryKind, id: &str, after: &str) {
    assert_eq!(
        stored(books, kind, id),
        replayed(books, kind, id),
        "stored {kind:?} differs from its replay after {after}"
    );
}

#[test]
fn each_history_row_equals_the_replay_of_its_stream_after_every_command() {
    for kind in KINDS {
        let books = books();
        let id = record(&books, kind, "record", "Penicillin");
        assert_stored_matches_replay(&books, kind, &id, "recording");
        revise(&books, kind, "revise", &id, "Amoxicillin", "wrong drug");
        assert_stored_matches_replay(&books, kind, &id, "revising");
        apply(
            &books.db,
            kind,
            "clear-detail",
            &HistoryAction::Revise {
                id: &id,
                details: EntryDetails {
                    name: "Amoxicillin",
                    detail: None,
                    source: None,
                },
                reason: "detail was a guess",
            },
        )
        .unwrap();
        assert_stored_matches_replay(&books, kind, &id, "clearing the detail");
        assert_eq!(stored(&books, kind, &id).detail, None, "{kind:?}");
        mark_in_error(&books, kind, "error", &id, "wrong patient").unwrap();
        assert_stored_matches_replay(&books, kind, &id, "entering in error");
        let untouched = record(&books, kind, "second", "Latex");
        assert_stored_matches_replay(&books, kind, &untouched, "recording a second entry");
        assert_stored_matches_replay(&books, kind, &id, "recording a second entry");
    }
}

#[test]
fn replaying_an_unknown_entry_finds_nothing() {
    let books = books();
    for kind in KINDS {
        assert_eq!(
            history::replay_entry(&books.db, &READER, kind, "missing").unwrap(),
            None
        );
        assert_eq!(
            history::stored_entry(&books.db, &READER, kind, "missing").unwrap(),
            None
        );
    }
}

#[test]
fn revising_keeps_the_original_event_and_records_the_reason_in_a_revised_event() {
    for kind in KINDS {
        let books = books();
        let id = record(&books, kind, "record", "Penicillin");
        revise(&books, kind, "revise", &id, "Amoxicillin", "wrong drug");
        let events = chart_events::read_stream(&books.db, stream_type(kind), &id).unwrap();
        assert_eq!(
            events
                .iter()
                .map(|event| event.event_type.as_str())
                .collect::<Vec<_>>(),
            ["recorded", "revised"],
            "{kind:?}"
        );
        assert!(events[0].payload.contains("Penicillin"), "{kind:?}");
        assert!(events[1].payload.contains("Amoxicillin"), "{kind:?}");
        assert!(events[1].payload.contains("wrong drug"), "{kind:?}");
        assert_eq!(
            events[1].prev_hash.as_deref(),
            Some(events[0].hash.as_str()),
            "{kind:?}"
        );
        assert_eq!(
            stored(&books, kind, &id).last_event_id,
            events[1].id,
            "{kind:?}"
        );
    }
}

#[test]
fn entered_in_error_keeps_the_earlier_event_and_records_actor_instant_and_reason() {
    for kind in KINDS {
        let books = books();
        add_second_user(&books);
        let id = record(&books, kind, "record", "Penicillin");
        apply_as_second_user(&books, kind, &id, "charted on the wrong patient");
        let events = chart_events::read_stream(&books.db, stream_type(kind), &id).unwrap();
        assert_eq!(events.len(), 2, "{kind:?}");
        assert_eq!(events[0].event_type, "recorded", "{kind:?}");
        assert_eq!(events[0].user_id, PRAKARI_ACTOR, "{kind:?}");
        assert!(events[0].payload.contains("Penicillin"), "{kind:?}");
        assert_eq!(events[1].event_type, "entered_in_error", "{kind:?}");
        assert_eq!(events[1].user_id, SECOND_USER, "{kind:?}");
        assert_eq!(events[1].recorded_at, FIXED_INSTANT, "{kind:?}");
        let reason: String = books
            .db
            .conn()
            .query_row(
                "SELECT json_extract(?1, '$.reason')",
                [&events[1].payload],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(reason, "charted on the wrong patient", "{kind:?}");
        assert_eq!(rows(&books.db, table(kind)), 1, "{kind:?}");
        let projection = stored(&books, kind, &id);
        assert_eq!(projection.status, "entered_in_error", "{kind:?}");
        assert_eq!(projection.name, "Penicillin", "{kind:?}");
        assert_eq!(projection.last_event_id, events[1].id, "{kind:?}");
    }
}

fn apply_as_second_user(books: &Books, kind: HistoryKind, id: &str, reason: &str) {
    let request = second_user_request("second-user-error");
    let action = HistoryAction::EnteredInError { id, reason };
    match kind {
        HistoryKind::Allergy => {
            history::record_allergy(&books.db, &request, &AllergyAction::Entry(action)).unwrap()
        }
        HistoryKind::Medication => {
            history::record_medication(&books.db, &request, &action).unwrap()
        }
        HistoryKind::Problem => history::record_problem(&books.db, &request, &action).unwrap(),
        HistoryKind::RiskFlag => history::record_risk_flag(&books.db, &request, &action).unwrap(),
        HistoryKind::VitalSign => history::record_vital_sign(&books.db, &request, &action).unwrap(),
    };
}

#[test]
fn a_correction_without_a_reason_is_refused_and_writes_only_a_failure_audit() {
    for kind in KINDS {
        let books = books();
        let id = record(&books, kind, "record", "Penicillin");
        let events_before = rows(&books.db, "chart_event");
        for reason in ["", "   "] {
            let outcome = mark_in_error(&books, kind, "no-reason", &id, reason);
            assert!(
                is_refusal(&outcome, |failure| matches!(
                    failure,
                    ClinicalError::ReasonRequired
                )),
                "{kind:?}"
            );
        }
        assert_eq!(rows(&books.db, "chart_event"), events_before, "{kind:?}");
        assert_eq!(stored(&books, kind, &id).status, "active", "{kind:?}");
        assert_eq!(
            count(
                &books.db,
                &format!(
                    "SELECT COUNT(*) FROM audit_event WHERE outcome = 'failed' AND action = 'record_{}'",
                    table(kind)
                )
            ),
            2,
            "{kind:?}"
        );
    }
}

#[test]
fn a_revised_entry_is_listed_once_in_the_chart_history() {
    for kind in KINDS {
        let books = books();
        let id = record(&books, kind, "record", "Penicillin");
        apply(
            &books.db,
            kind,
            "revise",
            &HistoryAction::Revise {
                id: &id,
                details: details("Amoxicillin"),
                reason: "wrong drug",
            },
        )
        .unwrap();
        let listed = history::chart_history(&books.db, &READER, kind, &books.chart_id).unwrap();
        assert_eq!(
            listed
                .iter()
                .map(|listed| listed.entry.id.as_str())
                .collect::<Vec<_>>(),
            [id.as_str()],
            "{kind:?}"
        );
    }
}

#[test]
fn entries_recorded_at_one_instant_are_listed_in_write_order() {
    for kind in KINDS {
        let books = books();
        let first = record(&books, kind, "first", "Penicillin");
        let second = record(&books, kind, "second", "Latex");
        let listed = history::chart_history(&books.db, &READER, kind, &books.chart_id).unwrap();
        assert_eq!(
            listed
                .iter()
                .map(|listed| listed.entry.id.as_str())
                .collect::<Vec<_>>(),
            [first.as_str(), second.as_str()],
            "{kind:?}"
        );
    }
}

#[test]
fn an_entry_entered_in_error_cannot_be_revised_or_corrected_again() {
    for kind in KINDS {
        let books = books();
        let id = record(&books, kind, "record", "Penicillin");
        mark_in_error(&books, kind, "error", &id, "mistake").unwrap();
        let events_before = rows(&books.db, "chart_event");
        let again = mark_in_error(&books, kind, "error-again", &id, "mistake again");
        let revision = apply(
            &books.db,
            kind,
            "revise-after-error",
            &HistoryAction::Revise {
                id: &id,
                details: details("Amoxicillin"),
                reason: "too late",
            },
        );
        for outcome in [again, revision] {
            assert!(
                is_refusal(&outcome, |failure| matches!(
                    failure,
                    ClinicalError::EntryEnteredInError
                )),
                "{kind:?}"
            );
        }
        assert_eq!(rows(&books.db, "chart_event"), events_before, "{kind:?}");
    }
}

#[test]
fn correcting_an_unknown_entry_is_refused() {
    for kind in KINDS {
        let books = books();
        let outcome = mark_in_error(&books, kind, "unknown", "missing", "mistake");
        assert!(
            is_refusal(&outcome, |failure| matches!(
                failure,
                ClinicalError::UnknownHistoryEntry
            )),
            "{kind:?}"
        );
        assert_eq!(rows(&books.db, "chart_event"), 0, "{kind:?}");
    }
}

#[test]
fn recording_on_an_imported_chart_is_refused_and_writes_only_a_failure_audit() {
    for kind in KINDS {
        let books = books();
        let imported = imported_chart(&books);
        let events_before = rows(&books.db, "chart_event");
        let outcome = apply(
            &books.db,
            kind,
            "imported",
            &HistoryAction::Record {
                chart_id: &imported,
                details: details("Penicillin"),
            },
        );
        assert!(
            is_refusal(&outcome, |failure| matches!(
                failure,
                ClinicalError::ImportedChartIsReadOnly
            )),
            "{kind:?}"
        );
        assert_eq!(rows(&books.db, "chart_event"), events_before, "{kind:?}");
        assert_eq!(rows(&books.db, table(kind)), 0, "{kind:?}");
    }
}

#[test]
fn no_known_allergies_on_an_imported_chart_is_refused() {
    let books = books();
    let imported = imported_chart(&books);
    let outcome = no_known_allergies(&books, "imported-nka", &imported);
    assert!(is_refusal(&outcome, |failure| matches!(
        failure,
        ClinicalError::ImportedChartIsReadOnly
    )));
}

#[test]
fn recording_on_an_unknown_chart_is_refused() {
    let books = books();
    let outcome = apply(
        &books.db,
        HistoryKind::Problem,
        "unknown-chart",
        &HistoryAction::Record {
            chart_id: "missing",
            details: details("Bruxism"),
        },
    );
    assert!(is_refusal(&outcome, |failure| matches!(
        failure,
        ClinicalError::UnknownChart
    )));
}

#[test]
fn a_blank_name_aborts_the_whole_command() {
    let books = books();
    let commands_before = rows(&books.db, "command");
    let outcome = apply(
        &books.db,
        HistoryKind::Allergy,
        "blank",
        &HistoryAction::Record {
            chart_id: &books.chart_id,
            details: details(""),
        },
    );
    assert!(outcome.is_err());
    assert_eq!(rows(&books.db, "chart_event"), 0);
    assert_eq!(rows(&books.db, "command"), commands_before);
}

#[test]
fn recording_writes_one_success_audit_event_naming_the_patient_and_entry() {
    for kind in KINDS {
        let books = books();
        let id = record(&books, kind, "record", "Penicillin");
        let operation = format!("record_{}", table(kind));
        let audit: (String, String, String, String) = books
            .db
            .conn()
            .query_row(
                "SELECT target_table, target_id, patient_id, command_id FROM audit_event \
                 WHERE outcome = 'success' AND action = ?1",
                [&operation],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        let command_id: String = books
            .db
            .conn()
            .query_row(
                "SELECT id FROM command WHERE operation = ?1",
                [&operation],
                |row| row.get(0),
            )
            .unwrap();
        let event_command: String = chart_events::read_stream(&books.db, stream_type(kind), &id)
            .unwrap()
            .remove(0)
            .command_id;
        assert_eq!(
            audit,
            (
                table(kind).to_string(),
                id,
                books.patient_id.clone(),
                command_id.clone()
            ),
            "{kind:?}"
        );
        assert_eq!(event_command, command_id, "{kind:?}");
    }
}

#[test]
fn repeating_a_record_with_the_same_key_returns_the_stored_entry_and_adds_nothing() {
    for kind in KINDS {
        let books = books();
        let first = record(&books, kind, "same-key", "Penicillin");
        let second = record(&books, kind, "same-key", "Penicillin");
        assert_eq!(first, second, "{kind:?}");
        assert_eq!(rows(&books.db, "chart_event"), 1, "{kind:?}");
        assert_eq!(rows(&books.db, table(kind)), 1, "{kind:?}");
    }
}

#[test]
fn a_chart_with_no_known_allergies_reads_differently_from_a_chart_with_no_allergy_events() {
    let books = books();
    let unasked_chart = other_chart(&books);
    no_known_allergies(&books, "nka", &books.chart_id).unwrap();
    let reviewed = history::allergy_status(&books.db, &READER, &books.chart_id).unwrap();
    let unasked = history::allergy_status(&books.db, &READER, &unasked_chart).unwrap();
    assert_ne!(reviewed, unasked);
    assert_eq!(unasked, AllergyStatus::UnknownHistory);
    assert!(matches!(reviewed, AllergyStatus::NoKnownAllergies { .. }));
}

#[test]
fn no_known_allergies_is_an_event_with_an_author_and_an_instant() {
    let books = books();
    add_second_user(&books);
    let event_id = history::record_allergy(
        &books.db,
        &second_user_request("nka"),
        &AllergyAction::NoKnownAllergies {
            chart_id: &books.chart_id,
        },
    )
    .unwrap();
    assert_eq!(
        history::allergy_status(&books.db, &READER, &books.chart_id).unwrap(),
        AllergyStatus::NoKnownAllergies {
            user_id: SECOND_USER.to_string(),
            recorded_at: FIXED_INSTANT.to_string(),
        }
    );
    let events =
        chart_events::read_stream(&books.db, StreamType::HistoryReview, &books.chart_id).unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].id, event_id);
    assert_eq!(events[0].event_type, "reviewed");
    assert_eq!(events[0].user_id, SECOND_USER);
    assert_eq!(events[0].recorded_at, FIXED_INSTANT);
    assert_eq!(rows(&books.db, "allergy"), 0);
}

#[test]
fn a_chart_with_no_allergy_events_reads_as_unknown_history() {
    let books = books();
    assert_eq!(
        history::allergy_status(&books.db, &READER, &books.chart_id).unwrap(),
        AllergyStatus::UnknownHistory
    );
}

#[test]
fn an_active_allergy_reads_as_has_allergies() {
    let books = books();
    record(&books, HistoryKind::Allergy, "allergy", "Penicillin");
    assert_eq!(
        history::allergy_status(&books.db, &READER, &books.chart_id).unwrap(),
        AllergyStatus::HasAllergies { active: 1 }
    );
}

#[test]
fn an_allergy_recorded_after_no_known_allergies_replaces_that_status() {
    let books = books();
    no_known_allergies(&books, "nka", &books.chart_id).unwrap();
    let id = record(&books, HistoryKind::Allergy, "allergy", "Penicillin");
    assert_eq!(
        history::allergy_status(&books.db, &READER, &books.chart_id).unwrap(),
        AllergyStatus::HasAllergies { active: 1 }
    );
    mark_in_error(&books, HistoryKind::Allergy, "error", &id, "mistake").unwrap();
    assert!(matches!(
        history::allergy_status(&books.db, &READER, &books.chart_id).unwrap(),
        AllergyStatus::NoKnownAllergies { .. }
    ));
}

#[test]
fn an_allergy_entered_in_error_without_a_review_leaves_unknown_history() {
    let books = books();
    let id = record(&books, HistoryKind::Allergy, "allergy", "Penicillin");
    mark_in_error(&books, HistoryKind::Allergy, "error", &id, "mistake").unwrap();
    assert_eq!(
        history::allergy_status(&books.db, &READER, &books.chart_id).unwrap(),
        AllergyStatus::UnknownHistory
    );
}

#[test]
fn no_known_allergies_is_refused_while_an_allergy_is_active() {
    let books = books();
    record(&books, HistoryKind::Allergy, "allergy", "Penicillin");
    let outcome = no_known_allergies(&books, "nka", &books.chart_id);
    assert!(is_refusal(&outcome, |failure| matches!(
        failure,
        ClinicalError::ActiveAllergiesOnChart
    )));
    assert_eq!(rows(&books.db, "chart_event"), 1);
}

#[test]
fn no_known_allergies_on_one_chart_does_not_change_another_charts_status() {
    let books = books();
    let other = other_chart(&books);
    no_known_allergies(&books, "nka", &other).unwrap();
    assert_eq!(
        history::allergy_status(&books.db, &READER, &books.chart_id).unwrap(),
        AllergyStatus::UnknownHistory
    );
}

#[test]
fn medications_and_problems_do_not_change_the_allergy_status() {
    let books = books();
    record(&books, HistoryKind::Medication, "medication", "Lisinopril");
    record(&books, HistoryKind::Problem, "problem", "Hypertension");
    assert_eq!(
        history::allergy_status(&books.db, &READER, &books.chart_id).unwrap(),
        AllergyStatus::UnknownHistory
    );
}

#[test]
fn a_finding_row_and_its_event_share_one_clock_reading() {
    let db = Db::create_prakari_in_memory(Clock::System).unwrap();
    prakari_fixture(&db);
    insert_prakari_actor(&db);
    let (patient_id, _) = new_patient(&db, "ada", "Ada", "Lovelace");
    let chart_id = office_chart(&db, &patient_id);
    let finding_ids: Vec<String> = (0..150)
        .map(|index| {
            clinical::record_finding(
                &db,
                &request(&format!("finding-{index}"), "hash"),
                &RecordedFinding {
                    chart_id: &chart_id,
                    finding_type: "existing_restoration",
                    observed_on: service_date(),
                    target: Some(AnatomicalTargetInput {
                        numbering_system: Some("universal"),
                        tooth: Some("14"),
                        surfaces: Some("MOD"),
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
            .unwrap()
            .finding_id
        })
        .collect();
    let disagreements = finding_ids
        .iter()
        .filter(|finding_id| {
            let row_instant: String = db
                .conn()
                .query_row(
                    "SELECT recorded_at FROM finding WHERE id = ?1",
                    [finding_id],
                    |row| row.get(0),
                )
                .unwrap();
            let events = chart_events::read_stream(&db, StreamType::Finding, finding_id).unwrap();
            events[0].recorded_at != row_instant
        })
        .count();
    assert_eq!(disagreements, 0);
}

fn review(
    books: &Books,
    key: &str,
    chart_id: &str,
    lists: &[HistoryKind],
) -> Result<String, CommandError> {
    review_details(books, key, chart_id, lists, false, None)
}

fn review_details(
    books: &Books,
    key: &str,
    chart_id: &str,
    lists: &[HistoryKind],
    patient_confirmed: bool,
    appointment_id: Option<&str>,
) -> Result<String, CommandError> {
    history::review_history(
        &books.db,
        &request(key, key),
        chart_id,
        &ReviewDetails {
            lists,
            patient_confirmed,
            appointment_id,
        },
    )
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

fn medical_history(books: &Books) -> history::MedicalHistory {
    history::medical_history(&books.db, &READER, &books.chart_id).unwrap()
}

#[test]
fn a_review_appends_a_reviewed_event_naming_the_lists_and_no_negatives() {
    let books = books();
    let event_id = review(
        &books,
        "review",
        &books.chart_id,
        &[HistoryKind::Allergy, HistoryKind::Medication],
    )
    .unwrap();
    let events =
        chart_events::read_stream(&books.db, StreamType::HistoryReview, &books.chart_id).unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].id, event_id);
    assert_eq!(events[0].event_type, "reviewed");
    assert_eq!(events[0].user_id, PRAKARI_ACTOR);
    assert_eq!(events[0].recorded_at, FIXED_INSTANT);
    assert_eq!(
        events[0].payload,
        r#"{"reviewed":["allergy","medication"],"reviewed_negative":[],"patient_confirmed":false,"appointment_id":null}"#
    );
}

#[test]
fn a_review_is_readable_as_the_last_review_with_author_instant_and_lists() {
    let books = books();
    assert_eq!(medical_history(&books).last_review, None);
    review(&books, "review", &books.chart_id, &[HistoryKind::Problem]).unwrap();
    assert_eq!(
        medical_history(&books).last_review,
        Some(LastReview {
            user_name: "Front Desk".to_string(),
            recorded_at: FIXED_INSTANT.to_string(),
            lists: vec!["problem".to_string()],
            patient_confirmed: false,
            at_visit: false,
        })
    );
}

#[test]
fn the_last_review_is_the_latest_review_on_the_chart() {
    let books = books();
    review(&books, "first", &books.chart_id, &[HistoryKind::Problem]).unwrap();
    review(&books, "second", &books.chart_id, &[HistoryKind::Allergy]).unwrap();
    assert_eq!(
        medical_history(&books).last_review.unwrap().lists,
        ["allergy"]
    );
}

#[test]
fn a_review_with_no_negatives_does_not_mean_no_known_allergies() {
    let books = books();
    review(&books, "review", &books.chart_id, &[HistoryKind::Allergy]).unwrap();
    assert_eq!(
        history::allergy_status(&books.db, &READER, &books.chart_id).unwrap(),
        AllergyStatus::UnknownHistory
    );
}

#[test]
fn a_review_writes_one_success_audit_event_naming_the_patient_and_the_review_event() {
    let books = books();
    let event_id = review(&books, "review", &books.chart_id, &[HistoryKind::Allergy]).unwrap();
    let audit: (String, String, String) = books
        .db
        .conn()
        .query_row(
            "SELECT target_table, target_id, patient_id FROM audit_event \
             WHERE outcome = 'success' AND action = 'review_history'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        audit,
        (
            "chart_event".to_string(),
            event_id,
            books.patient_id.clone()
        )
    );
}

#[test]
fn a_review_naming_no_lists_is_refused_and_writes_nothing() {
    let books = books();
    let outcome = review(&books, "empty", &books.chart_id, &[]);
    assert!(is_refusal(&outcome, |failure| matches!(
        failure,
        ClinicalError::NothingToReview
    )));
    assert_eq!(rows(&books.db, "chart_event"), 0);
}

#[test]
fn a_review_on_an_imported_chart_is_refused() {
    let books = books();
    let imported = imported_chart(&books);
    let outcome = review(&books, "imported", &imported, &[HistoryKind::Allergy]);
    assert!(is_refusal(&outcome, |failure| matches!(
        failure,
        ClinicalError::ImportedChartIsReadOnly
    )));
}

#[test]
fn a_review_without_chart_record_is_denied_naming_the_permission() {
    let books = books();
    insert_user_with_template(&books.db, SECOND_USER, "Billing", "fd");
    let outcome = history::review_history(
        &books.db,
        &second_user_request("review"),
        &books.chart_id,
        &ReviewDetails {
            lists: &[HistoryKind::Allergy],
            patient_confirmed: false,
            appointment_id: None,
        },
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: prakari::permissions::Permission::ChartRecord
        })
    ));
    assert_eq!(rows(&books.db, "chart_event"), 0);
    let denied: Vec<(String, String, String)> = books
        .db
        .conn()
        .prepare(
            "SELECT action, permission, patient_id FROM audit_event \
             WHERE outcome = 'denied' AND user_id = ?1",
        )
        .unwrap()
        .query_map([SECOND_USER], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        denied,
        [(
            "review_history".to_string(),
            "chart.record".to_string(),
            books.patient_id.clone()
        )]
    );
}

#[test]
fn a_review_records_that_the_patient_confirmed_and_the_visit_it_was_made_at() {
    let books = books();
    let visit = book_visit(&books, "visit", &books.patient_id, "2026-11-20");
    let event_id = review_details(
        &books,
        "review",
        &books.chart_id,
        &[HistoryKind::Allergy, HistoryKind::Medication],
        true,
        Some(&visit),
    )
    .unwrap();
    let events =
        chart_events::read_stream(&books.db, StreamType::HistoryReview, &books.chart_id).unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].id, event_id);
    assert_eq!(
        events[0].payload,
        format!(
            r#"{{"reviewed":["allergy","medication"],"reviewed_negative":[],"patient_confirmed":true,"appointment_id":"{visit}"}}"#
        )
    );
    assert_eq!(
        medical_history(&books).last_review,
        Some(LastReview {
            user_name: "Front Desk".to_string(),
            recorded_at: FIXED_INSTANT.to_string(),
            lists: vec!["allergy".to_string(), "medication".to_string()],
            patient_confirmed: true,
            at_visit: true,
        })
    );
}

#[test]
fn a_review_without_the_patient_and_without_a_visit_reads_as_neither() {
    let books = books();
    review_details(
        &books,
        "review",
        &books.chart_id,
        &[HistoryKind::Medication],
        false,
        None,
    )
    .unwrap();
    let events =
        chart_events::read_stream(&books.db, StreamType::HistoryReview, &books.chart_id).unwrap();
    assert_eq!(
        events[0].payload,
        r#"{"reviewed":["medication"],"reviewed_negative":[],"patient_confirmed":false,"appointment_id":null}"#
    );
    assert_eq!(
        medical_history(&books).last_review,
        Some(LastReview {
            user_name: "Front Desk".to_string(),
            recorded_at: FIXED_INSTANT.to_string(),
            lists: vec!["medication".to_string()],
            patient_confirmed: false,
            at_visit: false,
        })
    );
}

#[test]
fn the_latest_review_decides_the_confirmation_not_an_earlier_one() {
    let books = books();
    let visit = book_visit(&books, "visit", &books.patient_id, "2026-11-20");
    review_details(
        &books,
        "first",
        &books.chart_id,
        &[HistoryKind::Allergy],
        true,
        Some(&visit),
    )
    .unwrap();
    review_details(
        &books,
        "second",
        &books.chart_id,
        &[HistoryKind::Medication],
        false,
        None,
    )
    .unwrap();
    assert_eq!(
        medical_history(&books).last_review,
        Some(LastReview {
            user_name: "Front Desk".to_string(),
            recorded_at: FIXED_INSTANT.to_string(),
            lists: vec!["medication".to_string()],
            patient_confirmed: false,
            at_visit: false,
        })
    );
}

fn latest_audit(db: &Db) -> (String, String) {
    db.conn()
        .query_row(
            "SELECT action, outcome FROM audit_event ORDER BY position DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
}

#[test]
fn a_review_naming_a_visit_on_another_chart_is_refused_and_writes_no_event() {
    let books = books();
    let (other_patient, _) = new_patient(&books.db, "grace", "Grace", "Hopper");
    let elsewhere = book_visit(&books, "elsewhere", &other_patient, "2026-11-20");
    let events_before = rows(&books.db, "chart_event");
    let audits_before = rows(&books.db, "audit_event");
    let outcome = review_details(
        &books,
        "foreign",
        &books.chart_id,
        &[HistoryKind::Medication],
        true,
        Some(&elsewhere),
    );
    assert!(is_refusal(&outcome, |failure| matches!(
        failure,
        ClinicalError::UnknownAppointment
    )));
    assert_eq!(rows(&books.db, "chart_event"), events_before);
    assert_eq!(rows(&books.db, "audit_event"), audits_before + 1);
    assert_eq!(
        latest_audit(&books.db),
        ("review_history".to_string(), "failed".to_string())
    );
    assert!(
        chart_events::read_stream(&books.db, StreamType::HistoryReview, &books.chart_id)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_review_naming_an_unknown_visit_is_refused() {
    let books = books();
    let events_before = rows(&books.db, "chart_event");
    let audits_before = rows(&books.db, "audit_event");
    let outcome = review_details(
        &books,
        "missing",
        &books.chart_id,
        &[HistoryKind::Medication],
        true,
        Some("01JA0000000000000000000999"),
    );
    assert!(is_refusal(&outcome, |failure| matches!(
        failure,
        ClinicalError::UnknownAppointment
    )));
    assert_eq!(rows(&books.db, "chart_event"), events_before);
    assert_eq!(rows(&books.db, "audit_event"), audits_before + 1);
    assert_eq!(
        latest_audit(&books.db),
        ("review_history".to_string(), "failed".to_string())
    );
    assert!(
        chart_events::read_stream(&books.db, StreamType::HistoryReview, &books.chart_id)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_review_event_without_the_new_keys_reads_as_not_confirmed_and_not_at_a_visit() {
    let books = books();
    let payload = r#"{"reviewed":["medication"],"reviewed_negative":[]}"#;
    execute(
        &books.db,
        "INSERT INTO command (id, user_id, operation, idempotency_key, request_hash, result, received_at) \
         VALUES ('01JA0000000000000000000REV', ?1, 'review_history', 'old-review', 'old-review', '', ?2)",
        [PRAKARI_ACTOR, FIXED_INSTANT],
    );
    execute(
        &books.db,
        "INSERT INTO chart_event \
         (id, chart_id, stream_type, stream_id, stream_seq, position, type, schema_version, \
          payload, recorded_at, user_id, command_id, hash_alg, prev_hash, hash) \
         VALUES ('01JA0000000000000000000OLD', ?1, 'history_review', ?1, 1, \
                 (SELECT COALESCE(MAX(position), 0) + 1 FROM chart_event), 'reviewed', 1, \
                 ?2, ?3, ?4, '01JA0000000000000000000REV', 'sha256', NULL, 'not-a-real-hash')",
        rusqlite::params![books.chart_id, payload, FIXED_INSTANT, PRAKARI_ACTOR],
    );
    let stored: String = books
        .db
        .conn()
        .query_row(
            "SELECT payload FROM chart_event WHERE id = '01JA0000000000000000000OLD'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored, payload);
    assert_eq!(
        medical_history(&books).last_review,
        Some(LastReview {
            user_name: "Front Desk".to_string(),
            recorded_at: FIXED_INSTANT.to_string(),
            lists: vec!["medication".to_string()],
            patient_confirmed: false,
            at_visit: false,
        })
    );
}

#[test]
fn a_revised_entry_keeps_its_previous_version_with_the_instant_and_reason() {
    for kind in [HistoryKind::Allergy, HistoryKind::Medication] {
        let books = books();
        let id = record(&books, kind, "record", "Penicillin");
        revise(&books, kind, "revise", &id, "Amoxicillin", "wrong drug");
        let view = medical_history(&books);
        let records = match kind {
            HistoryKind::Allergy => view.allergies,
            _ => view.medications,
        };
        assert_eq!(records.len(), 1, "{kind:?}");
        assert_eq!(records[0].listed.entry.name, "Amoxicillin", "{kind:?}");
        assert_eq!(
            records[0].superseded,
            [SupersededVersion {
                name: "Penicillin".to_string(),
                detail: Some("original detail".to_string()),
                source: None,
                superseded_at: FIXED_INSTANT.to_string(),
                reason: "wrong drug".to_string(),
            }],
            "{kind:?}"
        );
    }
}

#[test]
fn an_entry_revised_twice_lists_both_earlier_versions_oldest_first() {
    let books = books();
    let id = record(&books, HistoryKind::Allergy, "record", "Penicillin");
    revise(
        &books,
        HistoryKind::Allergy,
        "one",
        &id,
        "Amoxicillin",
        "first fix",
    );
    revise(
        &books,
        HistoryKind::Allergy,
        "two",
        &id,
        "Ampicillin",
        "second fix",
    );
    let superseded = medical_history(&books).allergies.remove(0).superseded;
    assert_eq!(
        superseded
            .iter()
            .map(|version| (version.name.as_str(), version.reason.as_str()))
            .collect::<Vec<_>>(),
        [("Penicillin", "first fix"), ("Amoxicillin", "second fix")]
    );
}

#[test]
fn an_unrevised_entry_has_no_superseded_versions() {
    let books = books();
    record(&books, HistoryKind::Allergy, "record", "Penicillin");
    assert_eq!(medical_history(&books).allergies[0].superseded, []);
}

#[test]
fn an_active_entry_offers_revise_enter_in_error_and_inactivate() {
    let books = books();
    record(&books, HistoryKind::Medication, "record", "Aspirin");
    assert_eq!(
        medical_history(&books).medications[0].allowed_actions,
        [
            EntryAction::Revise,
            EntryAction::EnterInError,
            EntryAction::Inactivate
        ]
    );
}

#[test]
fn an_entry_entered_in_error_stays_listed_and_offers_no_actions() {
    let books = books();
    let id = record(&books, HistoryKind::Allergy, "record", "Penicillin");
    mark_in_error(&books, HistoryKind::Allergy, "error", &id, "wrong chart").unwrap();
    let records = medical_history(&books).allergies;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].listed.entry.status, "entered_in_error");
    assert_eq!(records[0].allowed_actions, []);
}

#[test]
fn an_unreviewed_imported_entry_offers_no_actions() {
    let books = books();
    prakari::imports::import_external_chart(
        &books.db,
        &request("import", "import"),
        &prakari::imports::ExternalChart {
            patient_id: &books.patient_id,
            source: "fixture",
            external_id: "other-practice",
            name: "Other practice",
            facts: &[prakari::imports::ImportedFact {
                kind: HistoryKind::Allergy,
                external_id: "allergy-1",
                details: details("Penicillin"),
            }],
        },
    )
    .unwrap();
    let records = medical_history(&books).allergies;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].allowed_actions, []);
}

#[test]
fn the_medical_history_carries_the_allergy_status_and_both_lists() {
    let books = books();
    assert_eq!(
        medical_history(&books).allergy_status,
        AllergyStatus::UnknownHistory
    );
    record(&books, HistoryKind::Allergy, "allergy", "Penicillin");
    record(&books, HistoryKind::Medication, "medication", "Aspirin");
    record(&books, HistoryKind::Problem, "problem", "Asthma");
    let view = medical_history(&books);
    assert_eq!(
        view.allergy_status,
        AllergyStatus::HasAllergies { active: 1 }
    );
    assert_eq!(view.allergies.len(), 1);
    assert_eq!(view.medications.len(), 1);
    assert_eq!(view.medications[0].listed.entry.name, "Aspirin");
}

#[test]
fn a_listed_entry_equals_the_replay_of_its_stream() {
    let books = books();
    let id = record(&books, HistoryKind::Allergy, "record", "Penicillin");
    revise(
        &books,
        HistoryKind::Allergy,
        "revise",
        &id,
        "Amoxicillin",
        "wrong drug",
    );
    assert_eq!(
        medical_history(&books).allergies[0].listed.entry,
        replayed(&books, HistoryKind::Allergy, &id)
    );
}

#[test]
fn the_medical_history_of_an_unknown_chart_is_refused() {
    let books = books();
    let outcome = history::medical_history(&books.db, &READER, "missing");
    assert!(matches!(
        outcome,
        Err(CommandError::Clinical(ClinicalError::UnknownChart))
    ));
}

const MOUNTAIN_EVENING_UTC_NEXT_DAY: &str = "2026-11-04T06:30:00.000Z";
const LOCAL_LATE_EVENING_UTC_NEXT_DAY: &str = "2026-11-04T05:00:00.000Z";
const MOUNTAIN_NOON: &str = "2026-11-03T19:00:00.000Z";
const MOUNTAIN_EVENING: &str = "2026-11-04T02:00:00.000Z";
const NEXT_UTC_MORNING: &str = "2026-11-04T08:00:00.000Z";
const SECOND_FIXED_INSTANT: &str = "2026-11-04T03:00:00.000Z";

fn sample(kind: HistoryKind) -> (&'static str, Option<&'static str>) {
    match kind {
        HistoryKind::Allergy => ("Penicillin", Some("hives")),
        HistoryKind::Medication => ("Aspirin", Some("81 mg")),
        HistoryKind::Problem => ("Asthma", Some("controlled")),
        HistoryKind::RiskFlag => ("anticoagulant", Some("warfarin")),
        HistoryKind::VitalSign => ("120/80", Some("72")),
    }
}

fn record_sample(books: &Books, kind: HistoryKind, key: &str) -> String {
    let (name, detail) = sample(kind);
    record_with(books, kind, key, name, detail).unwrap()
}

fn record_with(
    books: &Books,
    kind: HistoryKind,
    key: &str,
    name: &str,
    detail: Option<&str>,
) -> Result<String, CommandError> {
    record_on(
        books,
        &books.chart_id,
        kind,
        key,
        EntryDetails {
            name,
            detail,
            source: None,
        },
    )
}

fn record_on(
    books: &Books,
    chart_id: &str,
    kind: HistoryKind,
    key: &str,
    details: EntryDetails,
) -> Result<String, CommandError> {
    apply(
        &books.db,
        kind,
        key,
        &HistoryAction::Record { chart_id, details },
    )
}

fn record_flag(books: &Books, key: &str, flag: &str, detail: Option<&str>) -> String {
    record_with(books, HistoryKind::RiskFlag, key, flag, detail).unwrap()
}

fn record_premed(books: &Books, key: &str) -> String {
    record_flag(books, key, "premedication", Some("amoxicillin 2 g"))
}

fn record_vitals(
    books: &Books,
    key: &str,
    pressure: &str,
    pulse: Option<&str>,
) -> Result<String, CommandError> {
    record_with(books, HistoryKind::VitalSign, key, pressure, pulse)
}

fn inactivate(
    books: &Books,
    kind: HistoryKind,
    key: &str,
    id: &str,
    reason: &str,
) -> Result<String, CommandError> {
    apply(
        &books.db,
        kind,
        key,
        &HistoryAction::Inactivated { id, reason },
    )
}

fn revise_with(
    books: &Books,
    kind: HistoryKind,
    key: &str,
    id: &str,
    details: EntryDetails,
) -> Result<String, CommandError> {
    apply(
        &books.db,
        kind,
        key,
        &HistoryAction::Revise {
            id,
            details,
            reason: "clarified",
        },
    )
}

fn revise_flag(
    books: &Books,
    key: &str,
    id: &str,
    flag: &str,
    detail: Option<&str>,
) -> Result<String, CommandError> {
    revise_with(
        books,
        HistoryKind::RiskFlag,
        key,
        id,
        EntryDetails {
            name: flag,
            detail,
            source: None,
        },
    )
}

fn premed_taken(books: &Books, key: &str) -> Result<String, CommandError> {
    history::premed_taken(&books.db, &request(key, key), &books.chart_id)
}

fn set_clock_to(books: &mut Books, instant: &str) {
    let at = chrono::DateTime::parse_from_rfc3339(instant).unwrap();
    books.db.set_clock(Clock::Fixed(at));
}

fn refused_with(
    outcome: Result<String, CommandError>,
    expected: fn(&ClinicalError) -> bool,
) -> bool {
    is_refusal(&outcome, expected)
}

fn audits(books: &Books, outcome: &str) -> Vec<(String, String, String, String)> {
    books
        .db
        .conn()
        .prepare(
            "SELECT action, target_table, target_id, patient_id FROM audit_event \
             WHERE outcome = ?1 ORDER BY id",
        )
        .unwrap()
        .query_map([outcome], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn recording_a_risk_flag_stores_the_flag_and_its_detail() {
    let books = books();
    let id = record_premed(&books, "premed");
    let events = chart_events::read_stream(&books.db, StreamType::RiskFlag, &id).unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event_type, "recorded");
    assert_eq!(
        stored(&books, HistoryKind::RiskFlag, &id),
        EntryProjection {
            id: id.clone(),
            chart_id: books.chart_id.clone(),
            name: "premedication".to_string(),
            detail: Some("amoxicillin 2 g".to_string()),
            source: None,
            status: "active".to_string(),
            last_event_id: events[0].id.clone(),
        }
    );
    let (flag, detail): (String, Option<String>) = books
        .db
        .conn()
        .query_row("SELECT flag, detail FROM risk_flag", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();
    assert_eq!(
        (flag.as_str(), detail.as_deref()),
        ("premedication", Some("amoxicillin 2 g"))
    );
}

#[test]
fn recording_vitals_stores_the_pressure_and_the_pulse() {
    let books = books();
    let id = record_vitals(&books, "vitals", "128/82", Some("64")).unwrap();
    let events = chart_events::read_stream(&books.db, StreamType::VitalSign, &id).unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event_type, "recorded");
    let (pressure, pulse): (String, Option<String>) = books
        .db
        .conn()
        .query_row("SELECT blood_pressure, pulse FROM vital_sign", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();
    assert_eq!(
        (pressure.as_str(), pulse.as_deref()),
        ("128/82", Some("64"))
    );
    let without_pulse = record_vitals(&books, "no-pulse", "118/76", None).unwrap();
    assert_eq!(
        stored(&books, HistoryKind::VitalSign, &without_pulse).detail,
        None
    );
}

#[test]
fn the_new_kinds_can_be_revised_and_entered_in_error_and_replay_matches() {
    for kind in NEW_KINDS {
        let books = books();
        let id = record_sample(&books, kind, "record");
        let (revised_name, revised_detail) = match kind {
            HistoryKind::RiskFlag => ("anticoagulant", Some("apixaban")),
            _ => ("140/90", Some("80")),
        };
        revise_with(
            &books,
            kind,
            "revise",
            &id,
            EntryDetails {
                name: revised_name,
                detail: revised_detail,
                source: None,
            },
        )
        .unwrap();
        let revised = stored(&books, kind, &id);
        assert_eq!(revised.name, revised_name, "{kind:?}");
        assert_eq!(revised.detail.as_deref(), revised_detail, "{kind:?}");
        assert_stored_matches_replay(&books, kind, &id, "revising");
        mark_in_error(&books, kind, "error", &id, "wrong patient").unwrap();
        assert_eq!(
            stored(&books, kind, &id).status,
            "entered_in_error",
            "{kind:?}"
        );
        assert_stored_matches_replay(&books, kind, &id, "entering in error");
    }
}

#[test]
fn inactivating_an_entry_of_any_kind_appends_inactivated_and_keeps_it_listed() {
    for kind in ALL_KINDS {
        let books = books();
        let id = record_sample(&books, kind, "record");
        let returned = inactivate(&books, kind, "end", &id, "no longer applies").unwrap();
        assert_eq!(returned, id, "{kind:?}");
        let events = chart_events::read_stream(&books.db, stream_type(kind), &id).unwrap();
        assert_eq!(events.len(), 2, "{kind:?}");
        assert_eq!(events[1].event_type, "inactivated", "{kind:?}");
        assert_eq!(
            events[1].payload, r#"{"reason":"no longer applies"}"#,
            "{kind:?}"
        );
        let entry = stored(&books, kind, &id);
        assert_eq!(entry.status, "inactive", "{kind:?}");
        assert_eq!(entry.last_event_id, events[1].id, "{kind:?}");
        assert_stored_matches_replay(&books, kind, &id, "inactivating");
        let (name, detail) = sample(kind);
        assert_eq!(entry.name, name, "{kind:?}");
        assert_eq!(entry.detail.as_deref(), detail, "{kind:?}");
    }
}

#[test]
fn an_inactive_entry_stays_listed_and_offers_only_enter_in_error() {
    for kind in ALL_KINDS {
        let books = books();
        let id = record_sample(&books, kind, "record");
        inactivate(&books, kind, "end", &id, "ended").unwrap();
        let records = history::chart_history(&books.db, &READER, kind, &books.chart_id).unwrap();
        assert_eq!(records.len(), 1, "{kind:?}");
        assert_eq!(records[0].entry.status, "inactive", "{kind:?}");
        let view = medical_history(&books);
        let listed = match kind {
            HistoryKind::Allergy => Some(view.allergies),
            HistoryKind::Medication => Some(view.medications),
            HistoryKind::RiskFlag => Some(view.risk_flags),
            HistoryKind::VitalSign => Some(view.vitals),
            HistoryKind::Problem => None,
        };
        if let Some(records) = listed {
            assert_eq!(records.len(), 1, "{kind:?}");
            assert_eq!(
                records[0].allowed_actions,
                [EntryAction::EnterInError],
                "{kind:?}"
            );
        }
    }
}

#[test]
fn an_inactive_entry_cannot_be_inactivated_again_or_revised() {
    for kind in ALL_KINDS {
        let books = books();
        let id = record_sample(&books, kind, "record");
        inactivate(&books, kind, "end", &id, "ended").unwrap();
        let events_before = rows(&books.db, "chart_event");
        assert!(
            refused_with(inactivate(&books, kind, "again", &id, "ended"), |failure| {
                matches!(failure, ClinicalError::EntryInactive)
            }),
            "{kind:?}"
        );
        let (name, detail) = sample(kind);
        let revision = revise_with(
            &books,
            kind,
            "revise",
            &id,
            EntryDetails {
                name,
                detail,
                source: None,
            },
        );
        assert!(
            refused_with(revision, |failure| matches!(
                failure,
                ClinicalError::EntryInactive
            )),
            "{kind:?}"
        );
        assert_eq!(rows(&books.db, "chart_event"), events_before, "{kind:?}");
    }
}

#[test]
fn an_inactive_entry_can_still_be_entered_in_error() {
    for kind in ALL_KINDS {
        let books = books();
        let id = record_sample(&books, kind, "record");
        inactivate(&books, kind, "end", &id, "ended").unwrap();
        mark_in_error(&books, kind, "error", &id, "wrong patient").unwrap();
        assert_eq!(
            stored(&books, kind, &id).status,
            "entered_in_error",
            "{kind:?}"
        );
        assert_stored_matches_replay(&books, kind, &id, "entering an inactive entry in error");
    }
}

#[test]
fn an_entry_entered_in_error_cannot_be_inactivated() {
    for kind in ALL_KINDS {
        let books = books();
        let id = record_sample(&books, kind, "record");
        mark_in_error(&books, kind, "error", &id, "wrong patient").unwrap();
        assert!(
            refused_with(inactivate(&books, kind, "end", &id, "ended"), |failure| {
                matches!(failure, ClinicalError::EntryEnteredInError)
            }),
            "{kind:?}"
        );
    }
}

#[test]
fn inactivating_without_a_reason_or_for_an_unknown_entry_is_refused() {
    for kind in ALL_KINDS {
        let books = books();
        let id = record_sample(&books, kind, "record");
        for reason in ["", "  "] {
            assert!(
                refused_with(inactivate(&books, kind, "blank", &id, reason), |failure| {
                    matches!(failure, ClinicalError::ReasonRequired)
                }),
                "{kind:?}"
            );
        }
        assert!(
            refused_with(
                inactivate(&books, kind, "missing", "missing", "ended"),
                |failure| matches!(failure, ClinicalError::UnknownHistoryEntry)
            ),
            "{kind:?}"
        );
        assert_eq!(stored(&books, kind, &id).status, "active", "{kind:?}");
    }
}

#[test]
fn inactivating_writes_one_success_audit_naming_the_patient_and_entry() {
    let books = books();
    let id = record_flag(&books, "asa", "asa", Some("II"));
    inactivate(&books, HistoryKind::RiskFlag, "end", &id, "ended").unwrap();
    let expected = (
        "record_risk_flag".to_string(),
        "risk_flag".to_string(),
        id.clone(),
        books.patient_id.clone(),
    );
    let flag_audits: Vec<_> = audits(&books, "success")
        .into_iter()
        .filter(|audit| audit.1 == "risk_flag")
        .collect();
    assert_eq!(flag_audits, [expected.clone(), expected]);
}

#[test]
fn inactivating_on_an_imported_chart_is_refused() {
    let books = books();
    let imported = imported_chart(&books);
    let id = record_sample(&books, HistoryKind::Problem, "record");
    execute(
        &books.db,
        "UPDATE problem SET chart_id = ?1 WHERE id = ?2",
        [&imported, &id],
    );
    assert!(refused_with(
        inactivate(&books, HistoryKind::Problem, "end", &id, "ended"),
        |failure| matches!(failure, ClinicalError::ImportedChartIsReadOnly)
    ));
}

#[test]
fn inactivating_a_flag_or_taking_a_premed_without_chart_record_is_denied() {
    let books = books();
    insert_user_with_template(&books.db, SECOND_USER, "Billing", "fd");
    let id = record_flag(&books, "asa", "asa", Some("II"));
    let outcome = history::record_risk_flag(
        &books.db,
        &second_user_request("end"),
        &HistoryAction::Inactivated {
            id: &id,
            reason: "ended",
        },
    );
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: prakari::permissions::Permission::ChartRecord
        })
    ));
    let outcome = history::premed_taken(&books.db, &second_user_request("taken"), &books.chart_id);
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: prakari::permissions::Permission::ChartRecord
        })
    ));
    assert_eq!(stored(&books, HistoryKind::RiskFlag, &id).status, "active");
    let mut denied: Vec<String> = audits(&books, "denied")
        .into_iter()
        .map(|audit| audit.0)
        .collect();
    denied.sort();
    assert_eq!(denied, ["premed_taken", "record_risk_flag"]);
}

#[test]
fn blood_pressure_accepts_both_ends_of_each_range() {
    let books = books();
    for (index, pressure) in ["50/20", "300/200", "51/50", "300/20"]
        .into_iter()
        .enumerate()
    {
        let id = record_vitals(&books, &format!("edge-{index}"), pressure, None).unwrap();
        assert_eq!(stored(&books, HistoryKind::VitalSign, &id).name, pressure);
    }
}

#[test]
fn blood_pressure_outside_a_range_or_not_systolic_over_diastolic_is_refused() {
    let books = books();
    let events_before = rows(&books.db, "chart_event");
    for (index, pressure) in [
        "49/80",
        "301/80",
        "120/19",
        "120/201",
        "120",
        "120/",
        "/80",
        "abc/80",
        "120/80/60",
        "12.5/80",
        "-120/80",
        " 120/80",
        "",
    ]
    .into_iter()
    .enumerate()
    {
        assert!(
            refused_with(
                record_vitals(&books, &format!("bad-{index}"), pressure, None),
                |failure| matches!(failure, ClinicalError::InvalidBloodPressure)
            ),
            "{pressure}"
        );
    }
    assert_eq!(rows(&books.db, "chart_event"), events_before);
    assert_eq!(rows(&books.db, "vital_sign"), 0);
}

#[test]
fn a_diastolic_equal_to_or_above_the_systolic_is_refused() {
    let books = books();
    for (index, pressure) in ["80/80", "80/120", "50/200", "120/120"]
        .into_iter()
        .enumerate()
    {
        assert!(
            refused_with(
                record_vitals(&books, &format!("flip-{index}"), pressure, None),
                |failure| matches!(failure, ClinicalError::DiastolicNotBelowSystolic)
            ),
            "{pressure}"
        );
    }
    let id = record_vitals(&books, "ok", "120/80", None).unwrap();
    let revision = revise_with(
        &books,
        HistoryKind::VitalSign,
        "revise-flip",
        &id,
        EntryDetails {
            name: "80/120",
            detail: None,
            source: None,
        },
    );
    assert!(refused_with(revision, |failure| matches!(
        failure,
        ClinicalError::DiastolicNotBelowSystolic
    )));
    assert_eq!(rows(&books.db, "vital_sign"), 1);
}

#[test]
fn a_pulse_accepts_both_ends_of_its_range_and_may_be_absent() {
    let books = books();
    for (index, pulse) in [Some("20"), Some("250"), None].into_iter().enumerate() {
        let id = record_vitals(&books, &format!("pulse-{index}"), "120/80", pulse).unwrap();
        assert_eq!(
            stored(&books, HistoryKind::VitalSign, &id)
                .detail
                .as_deref(),
            pulse
        );
    }
}

#[test]
fn a_pulse_outside_its_range_or_not_a_whole_number_is_refused() {
    let books = books();
    for (index, pulse) in ["19", "251", "abc", "72.5", "-72", "", " "]
        .into_iter()
        .enumerate()
    {
        assert!(
            refused_with(
                record_vitals(&books, &format!("pulse-{index}"), "120/80", Some(pulse)),
                |failure| matches!(failure, ClinicalError::InvalidPulse)
            ),
            "{pulse:?}"
        );
    }
    assert_eq!(rows(&books.db, "vital_sign"), 0);
}

#[test]
fn revising_vitals_applies_the_same_ranges() {
    let books = books();
    let id = record_vitals(&books, "vitals", "120/80", Some("72")).unwrap();
    let high_pressure = revise_with(
        &books,
        HistoryKind::VitalSign,
        "bp",
        &id,
        EntryDetails {
            name: "301/80",
            detail: Some("72"),
            source: None,
        },
    );
    assert!(refused_with(high_pressure, |failure| matches!(
        failure,
        ClinicalError::InvalidBloodPressure
    )));
    let high_pulse = revise_with(
        &books,
        HistoryKind::VitalSign,
        "pulse",
        &id,
        EntryDetails {
            name: "120/80",
            detail: Some("251"),
            source: None,
        },
    );
    assert!(refused_with(high_pulse, |failure| matches!(
        failure,
        ClinicalError::InvalidPulse
    )));
    assert_eq!(stored(&books, HistoryKind::VitalSign, &id).name, "120/80");
}

#[test]
fn an_asa_class_is_one_of_the_six_roman_numerals() {
    for numeral in ["I", "II", "III", "IV", "V", "VI"] {
        let books = books();
        let id = record_flag(&books, "asa", "asa", Some(numeral));
        assert_eq!(
            stored(&books, HistoryKind::RiskFlag, &id).detail.as_deref(),
            Some(numeral)
        );
    }
    let books = books();
    for (index, detail) in [
        Some("VII"),
        Some("0"),
        Some("3"),
        Some("iii"),
        Some(""),
        Some(" II"),
        None,
    ]
    .into_iter()
    .enumerate()
    {
        assert!(
            refused_with(
                record_with(
                    &books,
                    HistoryKind::RiskFlag,
                    &format!("bad-{index}"),
                    "asa",
                    detail
                ),
                |failure| matches!(failure, ClinicalError::InvalidAsaClass)
            ),
            "{detail:?}"
        );
    }
    assert_eq!(rows(&books.db, "risk_flag"), 0);
}

#[test]
fn revising_an_asa_flag_applies_the_class_rule() {
    let books = books();
    let id = record_flag(&books, "asa", "asa", Some("II"));
    assert!(refused_with(
        revise_flag(&books, "bad", &id, "asa", Some("VII")),
        |failure| matches!(failure, ClinicalError::InvalidAsaClass)
    ));
    revise_flag(&books, "good", &id, "asa", Some("III")).unwrap();
    assert_eq!(
        stored(&books, HistoryKind::RiskFlag, &id).detail.as_deref(),
        Some("III")
    );
}

#[test]
fn a_premedication_flag_needs_its_regimen() {
    let books = books();
    for (index, detail) in [None, Some(""), Some("   ")].into_iter().enumerate() {
        assert!(
            refused_with(
                record_with(
                    &books,
                    HistoryKind::RiskFlag,
                    &format!("bad-{index}"),
                    "premedication",
                    detail
                ),
                |failure| matches!(failure, ClinicalError::PremedRegimenRequired)
            ),
            "{detail:?}"
        );
    }
    assert_eq!(rows(&books.db, "risk_flag"), 0);
    let id = record_premed(&books, "good");
    assert!(refused_with(
        revise_flag(&books, "clear", &id, "premedication", None),
        |failure| matches!(failure, ClinicalError::PremedRegimenRequired)
    ));
}

#[test]
fn a_tobacco_flag_takes_only_its_four_use_levels() {
    for (index, level) in ["never", "former", "<10/day", "10+/day"]
        .into_iter()
        .enumerate()
    {
        let books = books();
        let id = record_flag(&books, &format!("tobacco-{index}"), "tobacco", Some(level));
        assert_eq!(
            stored(&books, HistoryKind::RiskFlag, &id).detail.as_deref(),
            Some(level)
        );
    }
    let books = books();
    for (index, detail) in [
        Some("Never"),
        Some("10/day"),
        Some("<10"),
        Some("daily"),
        Some(" former"),
        Some(""),
        None,
    ]
    .into_iter()
    .enumerate()
    {
        assert!(
            refused_with(
                record_with(
                    &books,
                    HistoryKind::RiskFlag,
                    &format!("bad-{index}"),
                    "tobacco",
                    detail
                ),
                |failure| matches!(failure, ClinicalError::InvalidTobaccoDetail)
            ),
            "{detail:?}"
        );
    }
    assert_eq!(rows(&books.db, "risk_flag"), 0);
}

#[test]
fn a_diabetes_flag_takes_none_unknown_or_an_hba1c_from_3_to_20() {
    for (index, detail) in ["none", "hba1c unknown", "3.0", "7.2", "20.0", "9"]
        .into_iter()
        .enumerate()
    {
        let books = books();
        let id = record_flag(
            &books,
            &format!("diabetes-{index}"),
            "diabetes",
            Some(detail),
        );
        assert_eq!(
            stored(&books, HistoryKind::RiskFlag, &id).detail.as_deref(),
            Some(detail)
        );
    }
    let books = books();
    for (index, detail) in [
        Some("2.9"),
        Some("20.1"),
        Some("7.25"),
        Some("0"),
        Some("-7.2"),
        Some("+7.2"),
        Some("abc"),
        Some("None"),
        Some(" 7.2"),
        Some("7.2%"),
        Some("7."),
        Some(".5"),
        Some(""),
        None,
    ]
    .into_iter()
    .enumerate()
    {
        assert!(
            refused_with(
                record_with(
                    &books,
                    HistoryKind::RiskFlag,
                    &format!("bad-{index}"),
                    "diabetes",
                    detail
                ),
                |failure| matches!(failure, ClinicalError::InvalidHba1c)
            ),
            "{detail:?}"
        );
    }
    assert_eq!(rows(&books.db, "risk_flag"), 0);
}

#[test]
fn revising_tobacco_and_diabetes_flags_applies_their_detail_rules() {
    let books = books();
    let tobacco = record_flag(&books, "t", "tobacco", Some("former"));
    let diabetes = record_flag(&books, "d", "diabetes", Some("7.2"));
    assert!(refused_with(
        revise_flag(&books, "bad-t", &tobacco, "tobacco", Some("heavy")),
        |failure| matches!(failure, ClinicalError::InvalidTobaccoDetail)
    ));
    assert!(refused_with(
        revise_flag(&books, "bad-d", &diabetes, "diabetes", Some("21")),
        |failure| matches!(failure, ClinicalError::InvalidHba1c)
    ));
    revise_flag(&books, "good-t", &tobacco, "tobacco", Some("10+/day")).unwrap();
    revise_flag(&books, "good-d", &diabetes, "diabetes", Some("8.4")).unwrap();
    assert_eq!(
        stored(&books, HistoryKind::RiskFlag, &tobacco)
            .detail
            .as_deref(),
        Some("10+/day")
    );
    assert_eq!(
        stored(&books, HistoryKind::RiskFlag, &diabetes)
            .detail
            .as_deref(),
        Some("8.4")
    );
}

#[test]
fn tobacco_and_diabetes_each_allow_one_active_flag() {
    let books = books();
    record_flag(&books, "t1", "tobacco", Some("never"));
    record_flag(&books, "d1", "diabetes", Some("none"));
    assert!(refused_with(
        record_with(
            &books,
            HistoryKind::RiskFlag,
            "t2",
            "tobacco",
            Some("former")
        ),
        |failure| matches!(failure, ClinicalError::RiskFlagAlreadyActive)
    ));
    assert!(refused_with(
        record_with(&books, HistoryKind::RiskFlag, "d2", "diabetes", Some("7.2")),
        |failure| matches!(failure, ClinicalError::RiskFlagAlreadyActive)
    ));
}

#[test]
fn the_other_flags_take_an_optional_detail() {
    let books = books();
    for (index, flag) in [
        "pregnancy",
        "anticoagulant",
        "bisphosphonate",
        "immunosuppression",
        "prosthetic_joint",
    ]
    .into_iter()
    .enumerate()
    {
        let id = record_flag(&books, &format!("flag-{index}"), flag, None);
        assert_eq!(
            stored(&books, HistoryKind::RiskFlag, &id).detail,
            None,
            "{flag}"
        );
    }
}

#[test]
fn a_flag_outside_the_seven_is_refused() {
    let books = books();
    for (index, flag) in ["smoker", "", "ASA", "premedication "]
        .into_iter()
        .enumerate()
    {
        assert!(
            refused_with(
                record_with(
                    &books,
                    HistoryKind::RiskFlag,
                    &format!("bad-{index}"),
                    flag,
                    Some("x")
                ),
                |failure| matches!(failure, ClinicalError::UnknownRiskFlag)
            ),
            "{flag:?}"
        );
    }
    assert_eq!(rows(&books.db, "risk_flag"), 0);
}

#[test]
fn a_chart_holds_one_active_row_per_flag() {
    let books = books();
    let first = record_flag(&books, "first", "asa", Some("II"));
    let events_before = rows(&books.db, "chart_event");
    assert!(refused_with(
        record_with(&books, HistoryKind::RiskFlag, "second", "asa", Some("III")),
        |failure| matches!(failure, ClinicalError::RiskFlagAlreadyActive)
    ));
    assert_eq!(rows(&books.db, "chart_event"), events_before);
    assert_eq!(
        stored(&books, HistoryKind::RiskFlag, &first)
            .detail
            .as_deref(),
        Some("II")
    );
}

#[test]
fn another_flag_on_the_same_chart_is_not_blocked_by_an_active_flag() {
    let books = books();
    record_flag(&books, "asa", "asa", Some("II"));
    record_premed(&books, "premed");
    record_flag(&books, "pregnancy", "pregnancy", Some("due Mar 2027"));
    assert_eq!(medical_history(&books).risk_flags.len(), 3);
}

#[test]
fn the_same_flag_on_another_chart_is_not_blocked() {
    let books = books();
    record_flag(&books, "asa", "asa", Some("II"));
    let other = other_chart(&books);
    record_on(
        &books,
        &other,
        HistoryKind::RiskFlag,
        "other",
        EntryDetails {
            name: "asa",
            detail: Some("III"),
            source: None,
        },
    )
    .unwrap();
}

#[test]
fn a_flag_can_be_recorded_again_after_the_earlier_one_is_inactivated_or_entered_in_error() {
    let books = books();
    let first = record_flag(&books, "first", "asa", Some("II"));
    inactivate(&books, HistoryKind::RiskFlag, "end", &first, "reassessed").unwrap();
    let second = record_flag(&books, "second", "asa", Some("III"));
    mark_in_error(
        &books,
        HistoryKind::RiskFlag,
        "error",
        &second,
        "wrong chart",
    )
    .unwrap();
    let third = record_flag(&books, "third", "asa", Some("I"));
    let statuses: Vec<String> = medical_history(&books)
        .risk_flags
        .iter()
        .map(|record| record.listed.entry.status.clone())
        .collect();
    assert_eq!(statuses, ["inactive", "entered_in_error", "active"]);
    assert_eq!(
        stored(&books, HistoryKind::RiskFlag, &third)
            .detail
            .as_deref(),
        Some("I")
    );
}

#[test]
fn revising_a_flag_keeps_its_own_row_out_of_the_one_active_check() {
    let books = books();
    let id = record_flag(&books, "asa", "asa", Some("II"));
    revise_flag(&books, "revise", &id, "asa", Some("III")).unwrap();
    assert_eq!(
        stored(&books, HistoryKind::RiskFlag, &id).detail.as_deref(),
        Some("III")
    );
}

#[test]
fn revising_a_flag_into_another_active_flag_is_refused() {
    let books = books();
    record_flag(&books, "asa", "asa", Some("II"));
    let id = record_flag(&books, "pregnancy", "pregnancy", None);
    assert!(refused_with(
        revise_flag(&books, "revise", &id, "asa", Some("III")),
        |failure| matches!(failure, ClinicalError::RiskFlagAlreadyActive)
    ));
    assert_eq!(stored(&books, HistoryKind::RiskFlag, &id).name, "pregnancy");
}

#[test]
fn the_database_also_refuses_a_second_active_row_for_one_flag() {
    let books = books();
    let id = record_flag(&books, "asa", "asa", Some("II"));
    let outcome = books.db.conn().execute(
        "INSERT INTO risk_flag (id, chart_id, flag, detail, status, last_event_id) \
         SELECT 'duplicate', chart_id, flag, detail, status, last_event_id \
         FROM risk_flag WHERE id = ?1",
        [&id],
    );
    assert!(outcome.is_err());
}

#[test]
fn premed_taken_appends_a_taken_event_to_the_active_premed_flag() {
    let books = books();
    let flag = record_premed(&books, "premed");
    record_flag(&books, "asa", "asa", Some("II"));
    let returned = premed_taken(&books, "taken").unwrap();
    assert_eq!(returned, flag);
    let events = chart_events::read_stream(&books.db, StreamType::RiskFlag, &flag).unwrap();
    assert_eq!(
        events
            .iter()
            .map(|event| event.event_type.as_str())
            .collect::<Vec<_>>(),
        ["recorded", "taken"]
    );
    assert_eq!(events[1].payload, "{}");
    assert_eq!(events[1].user_id, PRAKARI_ACTOR);
    assert_eq!(events[1].chart_id, books.chart_id);
    let taken: Vec<_> = audits(&books, "success")
        .into_iter()
        .filter(|audit| audit.0 == "premed_taken")
        .collect();
    assert_eq!(
        taken,
        [(
            "premed_taken".to_string(),
            "risk_flag".to_string(),
            flag,
            books.patient_id.clone()
        )]
    );
}

#[test]
fn premed_taken_is_refused_when_the_chart_has_no_active_premed_flag() {
    let books = books();
    assert!(refused_with(premed_taken(&books, "none"), |failure| {
        matches!(failure, ClinicalError::NoActivePremedFlag)
    }));
    record_flag(&books, "asa", "asa", Some("II"));
    assert!(refused_with(
        premed_taken(&books, "other-flag"),
        |failure| { matches!(failure, ClinicalError::NoActivePremedFlag) }
    ));
    let other = other_chart(&books);
    record_on(
        &books,
        &other,
        HistoryKind::RiskFlag,
        "other-chart",
        EntryDetails {
            name: "premedication",
            detail: Some("amoxicillin 2 g"),
            source: None,
        },
    )
    .unwrap();
    assert!(refused_with(
        premed_taken(&books, "other-chart-premed"),
        |failure| matches!(failure, ClinicalError::NoActivePremedFlag)
    ));
    let ended = record_premed(&books, "premed");
    inactivate(
        &books,
        HistoryKind::RiskFlag,
        "end",
        &ended,
        "course finished",
    )
    .unwrap();
    assert!(refused_with(premed_taken(&books, "inactive"), |failure| {
        matches!(failure, ClinicalError::NoActivePremedFlag)
    }));
    let mistaken = record_premed(&books, "again");
    mark_in_error(
        &books,
        HistoryKind::RiskFlag,
        "error",
        &mistaken,
        "wrong chart",
    )
    .unwrap();
    assert!(refused_with(premed_taken(&books, "in-error"), |failure| {
        matches!(failure, ClinicalError::NoActivePremedFlag)
    }));
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM chart_event WHERE type = 'taken'"
        ),
        0
    );
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM audit_event WHERE outcome = 'failed' AND action = 'premed_taken'"
        ),
        5
    );
}

#[test]
fn premed_taken_on_an_unknown_or_imported_chart_is_refused() {
    let books = books();
    let outcome = history::premed_taken(&books.db, &request("missing", "missing"), "missing");
    assert!(refused_with(outcome, |failure| matches!(
        failure,
        ClinicalError::UnknownChart
    )));
    let imported = imported_chart(&books);
    let outcome = history::premed_taken(&books.db, &request("imported", "imported"), &imported);
    assert!(refused_with(outcome, |failure| matches!(
        failure,
        ClinicalError::ImportedChartIsReadOnly
    )));
}

#[test]
fn replay_matches_the_projection_after_taken_and_inactivated_events() {
    let books = books();
    let flag = record_premed(&books, "premed");
    let recorded_event = stored(&books, HistoryKind::RiskFlag, &flag).last_event_id;
    premed_taken(&books, "taken").unwrap();
    assert_stored_matches_replay(&books, HistoryKind::RiskFlag, &flag, "taking the premed");
    assert_eq!(
        stored(&books, HistoryKind::RiskFlag, &flag).last_event_id,
        recorded_event
    );
    inactivate(
        &books,
        HistoryKind::RiskFlag,
        "end",
        &flag,
        "course finished",
    )
    .unwrap();
    assert_stored_matches_replay(&books, HistoryKind::RiskFlag, &flag, "inactivating");
    mark_in_error(&books, HistoryKind::RiskFlag, "error", &flag, "wrong chart").unwrap();
    assert_stored_matches_replay(&books, HistoryKind::RiskFlag, &flag, "entering in error");
    assert_eq!(
        stored(&books, HistoryKind::RiskFlag, &flag).status,
        "entered_in_error"
    );
}

#[test]
fn nobody_has_taken_a_premed_until_a_taken_event_exists() {
    let books = books();
    assert_eq!(medical_history(&books).premed_taken_today, None);
    record_premed(&books, "premed");
    assert_eq!(medical_history(&books).premed_taken_today, None);
}

#[test]
fn premed_taken_today_names_who_took_it_and_when() {
    let books = books();
    record_premed(&books, "premed");
    premed_taken(&books, "taken").unwrap();
    assert_eq!(
        medical_history(&books).premed_taken_today,
        Some(history::PremedTaken {
            user_name: "Front Desk".to_string(),
            recorded_at: FIXED_INSTANT.to_string(),
        })
    );
}

#[test]
fn premed_taken_today_is_the_latest_taken_event_of_the_day() {
    let mut books = books();
    record_premed(&books, "premed");
    premed_taken(&books, "first").unwrap();
    add_second_user(&books);
    set_clock_to(&mut books, SECOND_FIXED_INSTANT);
    history::premed_taken(&books.db, &second_user_request("second"), &books.chart_id).unwrap();
    assert_eq!(
        medical_history(&books).premed_taken_today,
        Some(history::PremedTaken {
            user_name: "Hygienist".to_string(),
            recorded_at: SECOND_FIXED_INSTANT.to_string(),
        })
    );
}

#[test]
fn premed_taken_today_follows_the_offices_local_day_when_the_utc_date_has_moved_on() {
    let mut books = books();
    record_premed(&books, "premed");
    set_clock_to(&mut books, MOUNTAIN_NOON);
    premed_taken(&books, "taken").unwrap();
    set_clock_to(&mut books, MOUNTAIN_EVENING);
    assert_eq!(
        medical_history(&books)
            .premed_taken_today
            .unwrap()
            .recorded_at,
        MOUNTAIN_NOON
    );
    premed_taken(&books, "evening").unwrap();
    set_clock_to(&mut books, LOCAL_LATE_EVENING_UTC_NEXT_DAY);
    assert_eq!(
        medical_history(&books)
            .premed_taken_today
            .unwrap()
            .recorded_at,
        MOUNTAIN_EVENING
    );
}

#[test]
fn a_premed_taken_late_in_the_local_evening_is_not_today_after_local_midnight() {
    let mut books = books();
    record_premed(&books, "premed");
    set_clock_to(&mut books, MOUNTAIN_EVENING_UTC_NEXT_DAY);
    premed_taken(&books, "taken").unwrap();
    assert!(medical_history(&books).premed_taken_today.is_some());
    set_clock_to(&mut books, NEXT_UTC_MORNING);
    assert_eq!(medical_history(&books).premed_taken_today, None);
}

#[test]
fn a_revision_today_does_not_make_an_earlier_taken_event_count_as_today() {
    let mut books = books();
    let flag = record_premed(&books, "premed");
    premed_taken(&books, "taken").unwrap();
    set_clock_to(&mut books, "2026-11-05T18:00:00.000Z");
    revise_flag(
        &books,
        "revise",
        &flag,
        "premedication",
        Some("amoxicillin 3 g"),
    )
    .unwrap();
    assert_eq!(medical_history(&books).premed_taken_today, None);
}

#[test]
fn premed_taken_today_ignores_an_inactive_flag_and_its_old_stream() {
    let books = books();
    let flag = record_premed(&books, "premed");
    premed_taken(&books, "taken").unwrap();
    inactivate(
        &books,
        HistoryKind::RiskFlag,
        "end",
        &flag,
        "course finished",
    )
    .unwrap();
    assert_eq!(medical_history(&books).premed_taken_today, None);
    record_premed(&books, "again");
    assert_eq!(medical_history(&books).premed_taken_today, None);
}

#[test]
fn a_taken_event_on_another_chart_is_not_this_charts_premed_taken_today() {
    let books = books();
    let other = other_chart(&books);
    record_on(
        &books,
        &other,
        HistoryKind::RiskFlag,
        "other-premed",
        EntryDetails {
            name: "premedication",
            detail: Some("amoxicillin 2 g"),
            source: None,
        },
    )
    .unwrap();
    history::premed_taken(&books.db, &request("other-taken", "other-taken"), &other).unwrap();
    record_premed(&books, "premed");
    assert_eq!(medical_history(&books).premed_taken_today, None);
    let other_view = history::medical_history(&books.db, &READER, &other).unwrap();
    assert!(other_view.premed_taken_today.is_some());
}

#[test]
fn a_chart_with_only_another_flag_reads_no_premed_taken_today() {
    let books = books();
    record_flag(&books, "asa", "asa", Some("II"));
    assert_eq!(medical_history(&books).premed_taken_today, None);
}

#[test]
fn a_history_entry_carries_when_it_was_recorded_the_office_day_and_who_recorded_it() {
    let books = books();
    let id = record_sample(&books, HistoryKind::Allergy, "allergy");
    let view = medical_history(&books);
    let listed = &view.allergies[0].listed;
    assert_eq!(listed.entry.id, id);
    assert_eq!(listed.recorded_at, FIXED_INSTANT);
    assert_eq!(listed.recorded_on, date("2026-11-03"));
    assert_eq!(listed.recorded_by, "Front Desk");
}

#[test]
fn recorded_fields_name_the_creating_event_even_after_another_user_revises() {
    let mut books = books();
    add_second_user(&books);
    let id = record_vitals(&books, "vitals", "120/80", Some("72")).unwrap();
    set_clock_to(&mut books, "2026-11-06T18:00:00.000Z");
    history::record_vital_sign(
        &books.db,
        &second_user_request("revise"),
        &HistoryAction::Revise {
            id: &id,
            details: EntryDetails {
                name: "130/85",
                detail: Some("70"),
                source: None,
            },
            reason: "remeasured",
        },
    )
    .unwrap();
    let view = medical_history(&books);
    let listed = &view.vitals[0].listed;
    assert_eq!(listed.entry.name, "130/85");
    assert_eq!(listed.recorded_at, FIXED_INSTANT);
    assert_eq!(listed.recorded_on, date("2026-11-03"));
    assert_eq!(listed.recorded_by, "Front Desk");
}

#[test]
fn the_recorded_day_is_the_patients_office_day_across_the_utc_date_line() {
    let mut books = books();
    set_clock_to(&mut books, MOUNTAIN_EVENING_UTC_NEXT_DAY);
    record_vitals(&books, "late", "120/80", None).unwrap();
    let view = medical_history(&books);
    let listed = &view.vitals[0].listed;
    assert_eq!(listed.recorded_at, MOUNTAIN_EVENING_UTC_NEXT_DAY);
    assert_eq!(listed.recorded_on, date("2026-11-03"));
}

#[test]
fn the_medical_history_lists_risk_flags_and_vitals_in_recording_order_with_actions() {
    let books = books();
    record_flag(&books, "asa", "asa", Some("II"));
    let ended = record_flag(&books, "pregnancy", "pregnancy", None);
    inactivate(&books, HistoryKind::RiskFlag, "end", &ended, "delivered").unwrap();
    record_vitals(&books, "first", "118/76", Some("60")).unwrap();
    record_vitals(&books, "second", "182/112", None).unwrap();
    let view = medical_history(&books);
    assert_eq!(
        view.risk_flags
            .iter()
            .map(|record| (
                record.listed.entry.name.as_str(),
                record.listed.entry.status.as_str()
            ))
            .collect::<Vec<_>>(),
        [("asa", "active"), ("pregnancy", "inactive")]
    );
    assert_eq!(
        view.risk_flags[0].allowed_actions,
        [
            EntryAction::Revise,
            EntryAction::EnterInError,
            EntryAction::Inactivate
        ]
    );
    assert_eq!(
        view.vitals
            .iter()
            .map(|record| record.listed.entry.name.as_str())
            .collect::<Vec<_>>(),
        ["118/76", "182/112"]
    );
    assert_eq!(view.allergies.len(), 0);
}

#[test]
fn risk_flags_and_vitals_of_another_chart_are_not_listed() {
    let books = books();
    let other = other_chart(&books);
    record_on(
        &books,
        &other,
        HistoryKind::VitalSign,
        "other",
        EntryDetails {
            name: "120/80",
            detail: None,
            source: None,
        },
    )
    .unwrap();
    record_on(
        &books,
        &other,
        HistoryKind::RiskFlag,
        "other-flag",
        EntryDetails {
            name: "pregnancy",
            detail: None,
            source: None,
        },
    )
    .unwrap();
    let view = medical_history(&books);
    assert_eq!(view.vitals.len(), 0);
    assert_eq!(view.risk_flags.len(), 0);
}

#[test]
fn a_review_may_name_the_risk_flag_list() {
    let books = books();
    let event_id = review(&books, "review", &books.chart_id, &[HistoryKind::RiskFlag]).unwrap();
    let events =
        chart_events::read_stream(&books.db, StreamType::HistoryReview, &books.chart_id).unwrap();
    assert_eq!(events[0].id, event_id);
    assert_eq!(
        events[0].payload,
        r#"{"reviewed":["risk_flag"],"reviewed_negative":[],"patient_confirmed":false,"appointment_id":null}"#
    );
    assert_eq!(
        medical_history(&books).last_review.unwrap().lists,
        ["risk_flag"]
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntryCommand {
    Revise,
    EnterInError,
    Inactivate,
}

const ENTRY_COMMANDS: [EntryCommand; 3] = [
    EntryCommand::Revise,
    EntryCommand::EnterInError,
    EntryCommand::Inactivate,
];
const ENTRY_STATES: [&str; 3] = ["active", "inactive", "entered_in_error"];

type Outcome = Result<&'static str, &'static str>;
type OutcomeTable = [(&'static str, EntryCommand, Outcome); 9];

const OFFICE_CHART_TABLE: OutcomeTable = [
    ("active", EntryCommand::Revise, Ok("active")),
    ("active", EntryCommand::EnterInError, Ok("entered_in_error")),
    ("active", EntryCommand::Inactivate, Ok("inactive")),
    ("inactive", EntryCommand::Revise, Err("EntryInactive")),
    (
        "inactive",
        EntryCommand::EnterInError,
        Ok("entered_in_error"),
    ),
    ("inactive", EntryCommand::Inactivate, Err("EntryInactive")),
    (
        "entered_in_error",
        EntryCommand::Revise,
        Err("EntryEnteredInError"),
    ),
    (
        "entered_in_error",
        EntryCommand::EnterInError,
        Err("EntryEnteredInError"),
    ),
    (
        "entered_in_error",
        EntryCommand::Inactivate,
        Err("EntryEnteredInError"),
    ),
];

const IMPORTED_CHART_TABLE: OutcomeTable = [
    (
        "active",
        EntryCommand::Revise,
        Err("ImportedChartIsReadOnly"),
    ),
    (
        "active",
        EntryCommand::EnterInError,
        Err("ImportedChartIsReadOnly"),
    ),
    (
        "active",
        EntryCommand::Inactivate,
        Err("ImportedChartIsReadOnly"),
    ),
    ("inactive", EntryCommand::Revise, Err("EntryInactive")),
    (
        "inactive",
        EntryCommand::EnterInError,
        Err("ImportedChartIsReadOnly"),
    ),
    ("inactive", EntryCommand::Inactivate, Err("EntryInactive")),
    (
        "entered_in_error",
        EntryCommand::Revise,
        Err("EntryEnteredInError"),
    ),
    (
        "entered_in_error",
        EntryCommand::EnterInError,
        Err("EntryEnteredInError"),
    ),
    (
        "entered_in_error",
        EntryCommand::Inactivate,
        Err("EntryEnteredInError"),
    ),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Origin {
    Recorded,
    CopiedFromImport,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Home {
    OfficeChart,
    ImportedChart,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reason {
    Given,
    Blank,
}

fn table_outcome(table: &OutcomeTable, state: &str, command: EntryCommand) -> Outcome {
    let rows: Vec<_> = table
        .iter()
        .filter(|row| row.0 == state && row.1 == command)
        .collect();
    assert_eq!(rows.len(), 1, "{state} {command:?}");
    rows[0].2
}

fn expected_outcome(state: &str, command: EntryCommand, home: Home, reason: Reason) -> Outcome {
    match (reason, home) {
        (Reason::Blank, _) => Err("ReasonRequired"),
        (Reason::Given, Home::OfficeChart) => table_outcome(&OFFICE_CHART_TABLE, state, command),
        (Reason::Given, Home::ImportedChart) => {
            table_outcome(&IMPORTED_CHART_TABLE, state, command)
        }
    }
}

fn copied_entry(books: &Books, kind: HistoryKind) -> String {
    let (name, detail) = sample(kind);
    let imported = prakari::imports::import_external_chart(
        &books.db,
        &request("import", "import"),
        &prakari::imports::ExternalChart {
            patient_id: &books.patient_id,
            source: "fixture",
            external_id: "other-practice",
            name: "Other practice",
            facts: &[prakari::imports::ImportedFact {
                kind,
                external_id: "fact-1",
                details: EntryDetails {
                    name,
                    detail,
                    source: None,
                },
            }],
        },
    )
    .unwrap();
    let fact_id: String = books
        .db
        .conn()
        .query_row(
            &format!("SELECT id FROM {} WHERE chart_id = ?1", table(kind)),
            [&imported],
            |row| row.get(0),
        )
        .unwrap();
    prakari::imports::copy_imported_fact(&books.db, &request("copy", "copy"), kind, &fact_id)
        .unwrap()
}

fn entry_in_state(books: &Books, kind: HistoryKind, origin: Origin, state: &str) -> String {
    let id = match origin {
        Origin::Recorded => record_sample(books, kind, "record"),
        Origin::CopiedFromImport => copied_entry(books, kind),
    };
    match state {
        "inactive" => {
            inactivate(books, kind, "to-inactive", &id, "ended").unwrap();
        }
        "entered_in_error" => {
            mark_in_error(books, kind, "to-error", &id, "wrong patient").unwrap();
        }
        _ => {}
    }
    id
}

fn run_entry_command(
    books: &Books,
    kind: HistoryKind,
    id: &str,
    command: EntryCommand,
    reason: &str,
) -> Result<String, CommandError> {
    let (name, detail) = sample(kind);
    let action = match command {
        EntryCommand::Revise => HistoryAction::Revise {
            id,
            details: EntryDetails {
                name,
                detail,
                source: None,
            },
            reason,
        },
        EntryCommand::EnterInError => HistoryAction::EnteredInError { id, reason },
        EntryCommand::Inactivate => HistoryAction::Inactivated { id, reason },
    };
    apply(&books.db, kind, "under-test", &action)
}

fn event_name(command: EntryCommand) -> &'static str {
    match command {
        EntryCommand::Revise => "revised",
        EntryCommand::EnterInError => "entered_in_error",
        EntryCommand::Inactivate => "inactivated",
    }
}

fn event_types_of(books: &Books, kind: HistoryKind, id: &str) -> Vec<String> {
    chart_events::read_stream(&books.db, stream_type(kind), id)
        .unwrap()
        .into_iter()
        .map(|event| event.event_type)
        .collect()
}

fn observed_outcome(
    outcome: &Result<String, CommandError>,
    status_after: &str,
) -> Result<String, String> {
    match outcome {
        Ok(_) => Ok(status_after.to_string()),
        Err(CommandError::Clinical(failure)) => Err(format!("{failure:?}")),
        Err(other) => panic!("unexpected refusal {other:?}"),
    }
}

fn listed_outcome(expected: Outcome) -> Result<String, String> {
    expected.map(String::from).map_err(String::from)
}

fn drive_cell(kind: HistoryKind, origin: Origin, home: Home, reason: Reason) {
    for state in ENTRY_STATES {
        for command in ENTRY_COMMANDS {
            let label = format!("{kind:?} {origin:?} {home:?} {reason:?} {state} {command:?}");
            let books = books();
            let id = entry_in_state(&books, kind, origin, state);
            if home == Home::ImportedChart {
                let imported = imported_chart(&books);
                execute(
                    &books.db,
                    &format!("UPDATE {} SET chart_id = ?1 WHERE id = ?2", table(kind)),
                    [&imported, &id],
                );
            }
            let events_before = event_types_of(&books, kind, &id);
            let reason_text = match reason {
                Reason::Given => "because",
                Reason::Blank => "  ",
            };
            let outcome = run_entry_command(&books, kind, &id, command, reason_text);
            let status_after = stored(&books, kind, &id).status;
            let expected = expected_outcome(state, command, home, reason);
            assert_eq!(
                observed_outcome(&outcome, &status_after),
                listed_outcome(expected),
                "{label}"
            );
            let events_after = event_types_of(&books, kind, &id);
            if expected.is_ok() {
                assert_eq!(events_after.len(), events_before.len() + 1, "{label}");
                assert_eq!(events_after.last().unwrap(), event_name(command), "{label}");
                assert_stored_matches_replay(&books, kind, &id, &label);
            } else {
                assert_eq!(status_after, state, "{label}");
                assert_eq!(events_after, events_before, "{label}");
            }
        }
    }
}

#[test]
fn every_state_and_command_gives_the_listed_outcome_for_every_kind() {
    for kind in ALL_KINDS {
        for home in [Home::OfficeChart, Home::ImportedChart] {
            for reason in [Reason::Given, Reason::Blank] {
                drive_cell(kind, Origin::Recorded, home, reason);
            }
        }
        drive_cell(
            kind,
            Origin::CopiedFromImport,
            Home::OfficeChart,
            Reason::Given,
        );
    }
}

#[test]
fn a_command_on_an_unknown_entry_is_refused_unless_the_reason_is_blank() {
    for kind in ALL_KINDS {
        let books = books();
        for command in ENTRY_COMMANDS {
            let given = run_entry_command(&books, kind, "missing", command, "because");
            assert!(
                refused_with(given, |failure| matches!(
                    failure,
                    ClinicalError::UnknownHistoryEntry
                )),
                "{kind:?} {command:?}"
            );
            let blank = run_entry_command(&books, kind, "missing", command, " ");
            assert!(
                refused_with(blank, |failure| matches!(
                    failure,
                    ClinicalError::ReasonRequired
                )),
                "{kind:?} {command:?}"
            );
        }
    }
}

#[test]
fn taking_a_premed_succeeds_only_on_an_active_premedication_flag() {
    for (state, expected) in [
        ("active", Ok("active")),
        ("inactive", Err("NoActivePremedFlag")),
        ("entered_in_error", Err("NoActivePremedFlag")),
    ] {
        let books = books();
        let id = record_premed(&books, "premed");
        match state {
            "inactive" => {
                inactivate(&books, HistoryKind::RiskFlag, "end", &id, "ended").unwrap();
            }
            "entered_in_error" => {
                mark_in_error(&books, HistoryKind::RiskFlag, "error", &id, "wrong").unwrap();
            }
            _ => {}
        }
        let before = event_types_of(&books, HistoryKind::RiskFlag, &id);
        let outcome = premed_taken(&books, "taken");
        let status_after = stored(&books, HistoryKind::RiskFlag, &id).status;
        assert_eq!(
            observed_outcome(&outcome, &status_after),
            listed_outcome(expected),
            "{state}"
        );
        assert_eq!(status_after, state);
        let after = event_types_of(&books, HistoryKind::RiskFlag, &id);
        if expected.is_ok() {
            assert_eq!(after, [before.as_slice(), &["taken".to_string()]].concat());
        } else {
            assert_eq!(after, before, "{state}");
        }
    }
    let books = books();
    record_flag(&books, "asa", "asa", Some("II"));
    assert!(refused_with(
        premed_taken(&books, "taken"),
        |failure| matches!(failure, ClinicalError::NoActivePremedFlag)
    ));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KindScope {
    EveryKind,
    RiskFlagOnly,
    EveryOtherKind,
}

impl KindScope {
    fn covers(self, kind: HistoryKind) -> bool {
        match self {
            KindScope::EveryKind => true,
            KindScope::RiskFlagOnly => kind == HistoryKind::RiskFlag,
            KindScope::EveryOtherKind => kind != HistoryKind::RiskFlag,
        }
    }
}

type TransitionRow = (
    Option<HistoryState>,
    HistoryEvent,
    KindScope,
    Result<HistoryState, HistoryRefusal>,
);

const TRANSITION_TABLE: [TransitionRow; 25] = [
    (
        None,
        HistoryEvent::Recorded,
        KindScope::EveryKind,
        Ok(HistoryState::Active),
    ),
    (
        None,
        HistoryEvent::CopiedFromImport,
        KindScope::EveryKind,
        Ok(HistoryState::Active),
    ),
    (
        None,
        HistoryEvent::Revised,
        KindScope::EveryKind,
        Err(HistoryRefusal::NoEntry),
    ),
    (
        None,
        HistoryEvent::EnteredInError,
        KindScope::EveryKind,
        Err(HistoryRefusal::NoEntry),
    ),
    (
        None,
        HistoryEvent::Inactivated,
        KindScope::EveryKind,
        Err(HistoryRefusal::NoEntry),
    ),
    (
        None,
        HistoryEvent::Taken,
        KindScope::EveryKind,
        Err(HistoryRefusal::NoEntry),
    ),
    (
        Some(HistoryState::Active),
        HistoryEvent::Recorded,
        KindScope::EveryKind,
        Err(HistoryRefusal::AlreadyRecorded),
    ),
    (
        Some(HistoryState::Active),
        HistoryEvent::CopiedFromImport,
        KindScope::EveryKind,
        Err(HistoryRefusal::AlreadyRecorded),
    ),
    (
        Some(HistoryState::Active),
        HistoryEvent::Revised,
        KindScope::EveryKind,
        Ok(HistoryState::Active),
    ),
    (
        Some(HistoryState::Active),
        HistoryEvent::EnteredInError,
        KindScope::EveryKind,
        Ok(HistoryState::EnteredInError),
    ),
    (
        Some(HistoryState::Active),
        HistoryEvent::Inactivated,
        KindScope::EveryKind,
        Ok(HistoryState::Inactive),
    ),
    (
        Some(HistoryState::Active),
        HistoryEvent::Taken,
        KindScope::RiskFlagOnly,
        Ok(HistoryState::Active),
    ),
    (
        Some(HistoryState::Active),
        HistoryEvent::Taken,
        KindScope::EveryOtherKind,
        Err(HistoryRefusal::NotRiskFlag),
    ),
    (
        Some(HistoryState::Inactive),
        HistoryEvent::Recorded,
        KindScope::EveryKind,
        Err(HistoryRefusal::AlreadyRecorded),
    ),
    (
        Some(HistoryState::Inactive),
        HistoryEvent::CopiedFromImport,
        KindScope::EveryKind,
        Err(HistoryRefusal::AlreadyRecorded),
    ),
    (
        Some(HistoryState::Inactive),
        HistoryEvent::Revised,
        KindScope::EveryKind,
        Err(HistoryRefusal::Inactive),
    ),
    (
        Some(HistoryState::Inactive),
        HistoryEvent::EnteredInError,
        KindScope::EveryKind,
        Ok(HistoryState::EnteredInError),
    ),
    (
        Some(HistoryState::Inactive),
        HistoryEvent::Inactivated,
        KindScope::EveryKind,
        Err(HistoryRefusal::Inactive),
    ),
    (
        Some(HistoryState::Inactive),
        HistoryEvent::Taken,
        KindScope::EveryKind,
        Err(HistoryRefusal::Inactive),
    ),
    (
        Some(HistoryState::EnteredInError),
        HistoryEvent::Recorded,
        KindScope::EveryKind,
        Err(HistoryRefusal::AlreadyRecorded),
    ),
    (
        Some(HistoryState::EnteredInError),
        HistoryEvent::CopiedFromImport,
        KindScope::EveryKind,
        Err(HistoryRefusal::AlreadyRecorded),
    ),
    (
        Some(HistoryState::EnteredInError),
        HistoryEvent::Revised,
        KindScope::EveryKind,
        Err(HistoryRefusal::EnteredInError),
    ),
    (
        Some(HistoryState::EnteredInError),
        HistoryEvent::EnteredInError,
        KindScope::EveryKind,
        Err(HistoryRefusal::EnteredInError),
    ),
    (
        Some(HistoryState::EnteredInError),
        HistoryEvent::Inactivated,
        KindScope::EveryKind,
        Err(HistoryRefusal::EnteredInError),
    ),
    (
        Some(HistoryState::EnteredInError),
        HistoryEvent::Taken,
        KindScope::EveryKind,
        Err(HistoryRefusal::EnteredInError),
    ),
];

#[test]
fn every_history_state_event_and_kind_follows_the_transition_table() {
    let states = std::iter::once(None).chain(HistoryState::ALL.map(Some));
    let mut hits = [0usize; 25];
    let mut cells = 0;
    for state in states {
        for event in HistoryEvent::ALL {
            for kind in ALL_KINDS {
                let matched: Vec<usize> = TRANSITION_TABLE
                    .iter()
                    .enumerate()
                    .filter(|(_, row)| row.0 == state && row.1 == event && row.2.covers(kind))
                    .map(|(index, _)| index)
                    .collect();
                assert_eq!(matched.len(), 1, "{state:?} {event:?} {kind:?}");
                hits[matched[0]] += 1;
                cells += 1;
                assert_eq!(
                    history::transition(state, event, HistoryCtx { kind }),
                    TRANSITION_TABLE[matched[0]].3,
                    "{state:?} {event:?} {kind:?}"
                );
            }
        }
    }
    assert_eq!(cells, 4 * 6 * 5);
    assert!(hits.iter().all(|hit| *hit > 0));
}

#[test]
fn history_state_and_event_names_are_the_stored_words() {
    assert_eq!(
        HistoryState::ALL.map(HistoryState::as_str),
        ["active", "inactive", "entered_in_error"]
    );
    assert_eq!(
        HistoryEvent::ALL.map(HistoryEvent::as_str),
        [
            "recorded",
            "copied_from_import",
            "revised",
            "entered_in_error",
            "inactivated",
            "taken"
        ]
    );
    for state in HistoryState::ALL {
        assert_eq!(HistoryState::parse(state.as_str()), Some(state));
    }
    for event in HistoryEvent::ALL {
        assert_eq!(HistoryEvent::parse(event.as_str()), Some(event));
    }
    assert_eq!(HistoryState::parse("resolved"), None);
    assert_eq!(HistoryEvent::parse("reviewed"), None);
}

#[test]
fn only_an_active_history_state_is_active() {
    assert_eq!(
        HistoryState::ALL.map(HistoryState::is_active),
        [true, false, false]
    );
}

fn offered_command(action: EntryAction) -> EntryCommand {
    match action {
        EntryAction::Revise => EntryCommand::Revise,
        EntryAction::EnterInError => EntryCommand::EnterInError,
        EntryAction::Inactivate => EntryCommand::Inactivate,
    }
}

fn offered_in_payload(books: &Books, kind: HistoryKind, state: HistoryState) -> Vec<EntryAction> {
    let view = medical_history(books);
    let records = match kind {
        HistoryKind::Allergy => view.allergies,
        HistoryKind::Medication => view.medications,
        HistoryKind::RiskFlag => view.risk_flags,
        HistoryKind::VitalSign => view.vitals,
        HistoryKind::Problem => {
            return history::allowed_actions(state, HistoryCtx { kind });
        }
    };
    assert_eq!(records.len(), 1, "{kind:?} {state:?}");
    records[0].allowed_actions.clone()
}

#[test]
fn the_card_offers_exactly_the_history_actions_a_command_accepts_in_every_state_and_kind() {
    for kind in ALL_KINDS {
        for state in HistoryState::ALL {
            let offered = {
                let books = books();
                entry_in_state(&books, kind, Origin::Recorded, state.as_str());
                offered_in_payload(&books, kind, state)
            };
            for command in ENTRY_COMMANDS {
                let books = books();
                let id = entry_in_state(&books, kind, Origin::Recorded, state.as_str());
                let accepted = run_entry_command(&books, kind, &id, command, "because").is_ok();
                let is_offered = offered
                    .iter()
                    .any(|action| offered_command(*action) == command);
                assert_eq!(accepted, is_offered, "{kind:?} {state:?} {command:?}");
            }
        }
    }
}

#[test]
fn an_unreviewed_imported_entry_of_any_kind_offers_no_action_and_refuses_every_command() {
    for kind in ALL_KINDS {
        let books = books();
        let (name, detail) = sample(kind);
        let imported = prakari::imports::import_external_chart(
            &books.db,
            &request("import", "import"),
            &prakari::imports::ExternalChart {
                patient_id: &books.patient_id,
                source: "fixture",
                external_id: "other-practice",
                name: "Other practice",
                facts: &[prakari::imports::ImportedFact {
                    kind,
                    external_id: "fact-1",
                    details: EntryDetails {
                        name,
                        detail,
                        source: None,
                    },
                }],
            },
        )
        .unwrap();
        let id: String = books
            .db
            .conn()
            .query_row(
                &format!("SELECT id FROM {} WHERE chart_id = ?1", table(kind)),
                [&imported],
                |row| row.get(0),
            )
            .unwrap();
        if kind != HistoryKind::Problem {
            assert_eq!(
                offered_in_payload(&books, kind, HistoryState::Active),
                [],
                "{kind:?}"
            );
        }
        for command in ENTRY_COMMANDS {
            assert!(
                refused_with(
                    run_entry_command(&books, kind, &id, command, "because"),
                    |failure| matches!(failure, ClinicalError::ImportedChartIsReadOnly)
                ),
                "{kind:?} {command:?}"
            );
        }
    }
}

fn invalid_revisions(books: &Books, vital: &str, flag_id: &str) -> Vec<Result<String, String>> {
    let vital_revision = revise_with(
        books,
        HistoryKind::VitalSign,
        "bad-vital",
        vital,
        EntryDetails {
            name: "80/120",
            detail: Some("72"),
            source: None,
        },
    );
    let unknown_flag = revise_flag(books, "bad-flag", flag_id, "not-a-flag", None);
    let duplicate_flag = revise_flag(books, "dup-flag", flag_id, "pregnancy", None);
    [vital_revision, unknown_flag, duplicate_flag]
        .iter()
        .map(|outcome| observed_outcome(outcome, ""))
        .collect()
}

fn books_with_invalid_revision_targets(state: &str) -> (Books, String, String, String) {
    let books = books();
    let vital = entry_in_state(&books, HistoryKind::VitalSign, Origin::Recorded, state);
    let flag = entry_in_state(&books, HistoryKind::RiskFlag, Origin::Recorded, state);
    let other = record_flag(&books, "other-flag", "pregnancy", None);
    (books, vital, flag, other)
}

#[test]
fn revising_with_invalid_details_reports_the_state_refusal_before_any_field_rule() {
    for (state, refusal) in [
        ("inactive", "EntryInactive"),
        ("entered_in_error", "EntryEnteredInError"),
    ] {
        let (books, vital, flag, _) = books_with_invalid_revision_targets(state);
        assert_eq!(
            invalid_revisions(&books, &vital, &flag),
            vec![Err(refusal.to_string()); 3],
            "{state}"
        );
    }
}

#[test]
fn revising_with_invalid_details_on_an_imported_chart_reports_the_chart_before_any_field_rule() {
    let (books, vital, flag, other) = books_with_invalid_revision_targets("active");
    let imported = imported_chart(&books);
    for (kind, id) in [
        (HistoryKind::VitalSign, &vital),
        (HistoryKind::RiskFlag, &flag),
        (HistoryKind::RiskFlag, &other),
    ] {
        execute(
            &books.db,
            &format!("UPDATE {} SET chart_id = ?1 WHERE id = ?2", table(kind)),
            [&imported, id],
        );
    }
    assert_eq!(
        invalid_revisions(&books, &vital, &flag),
        vec![Err("ImportedChartIsReadOnly".to_string()); 3]
    );
}

#[test]
fn an_inactivated_allergy_leaves_the_allergy_status_and_the_header_alerts() {
    let books = books();
    let ended = record(&books, HistoryKind::Allergy, "ended", "Penicillin");
    record(&books, HistoryKind::Allergy, "kept", "Latex");
    inactivate(&books, HistoryKind::Allergy, "end", &ended, "outgrown").unwrap();
    assert_eq!(
        medical_history(&books).allergy_status,
        AllergyStatus::HasAllergies { active: 1 }
    );
    let header = history::chart_header(&books.db, &READER, &books.chart_id).unwrap();
    assert_eq!(header.medical_alerts, ["Latex"]);
}

fn stray_event_after(books: &Books, kind: HistoryKind, id: &str, event_type: &str) {
    let seq = event_types_of(books, kind, id).len() as i64 + 1;
    execute(
        &books.db,
        "INSERT INTO chart_event \
         (id, chart_id, stream_type, stream_id, stream_seq, position, type, schema_version, \
          payload, recorded_at, user_id, command_id, hash_alg, prev_hash, hash) \
         SELECT '01JA0000000000000000000REF', chart_id, stream_type, stream_id, ?2, \
                (SELECT MAX(position) + 1 FROM chart_event), ?3, schema_version, \
                '{\"reason\":\"stray\"}', recorded_at, user_id, command_id, hash_alg, hash, \
                'not-a-real-hash' \
         FROM chart_event WHERE stream_id = ?1 AND stream_seq = 1",
        rusqlite::params![id, seq, event_type],
    );
}

#[test]
fn replaying_an_event_the_table_refuses_fails_and_names_the_refusal() {
    for (state, stray, refusal) in [
        ("entered_in_error", "inactivated", "EnteredInError"),
        ("entered_in_error", "revised", "EnteredInError"),
        ("inactive", "revised", "Inactive"),
        ("inactive", "inactivated", "Inactive"),
        ("active", "recorded", "AlreadyRecorded"),
        ("active", "copied_from_import", "AlreadyRecorded"),
        ("active", "reviewed", "UnknownHistoryEvent"),
    ] {
        for kind in ALL_KINDS {
            let books = books();
            let id = entry_in_state(&books, kind, Origin::Recorded, state);
            stray_event_after(&books, kind, &id, stray);
            let failure = history::replay_entry(&books.db, &READER, kind, &id)
                .expect_err("replay must refuse");
            assert!(
                format!("{failure:?}").contains(refusal),
                "{kind:?} {state} {stray}: {failure:?}"
            );
        }
    }
}

#[test]
fn replaying_a_taken_event_on_an_entry_that_is_not_a_risk_flag_fails() {
    for kind in ALL_KINDS
        .into_iter()
        .filter(|kind| *kind != HistoryKind::RiskFlag)
    {
        let books = books();
        let id = record_sample(&books, kind, "record");
        stray_event_after(&books, kind, &id, "taken");
        let failure =
            history::replay_entry(&books.db, &READER, kind, &id).expect_err("replay must refuse");
        assert!(
            format!("{failure:?}").contains("NotRiskFlag"),
            "{kind:?}: {failure:?}"
        );
    }
}

#[test]
fn appending_an_event_the_table_refuses_changes_no_row_and_stores_no_event() {
    for (state, stray) in [("entered_in_error", "inactivated"), ("inactive", "revised")] {
        for kind in ALL_KINDS {
            let books = books();
            let id = entry_in_state(&books, kind, Origin::Recorded, state);
            let row_before = stored(&books, kind, &id);
            let events_before = event_types_of(&books, kind, &id);
            let chart_id = books.chart_id.clone();
            let outcome = prakari::commands::run(
                &books.db,
                "stray_history_event",
                &request("stray", "stray"),
                prakari::permissions::Access {
                    permission: prakari::permissions::Permission::ChartRecord,
                    office_id: None,
                },
                |db, command| {
                    chart_events::append_event(
                        db,
                        command,
                        db.now_utc(),
                        &chart_events::NewEvent {
                            chart_id: &chart_id,
                            stream_type: stream_type(kind),
                            stream_id: &id,
                            event_type: stray,
                            schema_version: 1,
                            payload: r#"{"reason":"stray"}"#,
                        },
                    )
                },
            );
            assert!(outcome.is_err(), "{kind:?} {state} {stray}");
            assert_eq!(stored(&books, kind, &id), row_before, "{kind:?} {state}");
            assert_eq!(event_types_of(&books, kind, &id), events_before);
        }
    }
}

#[test]
fn recording_a_medication_with_a_source_stores_it_trimmed_and_replays_it() {
    let books = books();
    let id = apply(
        &books.db,
        HistoryKind::Medication,
        "med-with-source",
        &HistoryAction::Record {
            chart_id: &books.chart_id,
            details: EntryDetails {
                name: "Metformin",
                detail: Some("500 mg twice daily"),
                source: Some("  Patient  "),
            },
        },
    )
    .unwrap();
    let events = chart_events::read_stream(&books.db, StreamType::Medication, &id).unwrap();
    assert_eq!(events.len(), 1);
    let payload_source: Option<String> = books
        .db
        .conn()
        .query_row(
            "SELECT json_extract(?1, '$.source')",
            [&events[0].payload],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(payload_source.as_deref(), Some("Patient"));
    let expected = EntryProjection {
        id: id.clone(),
        chart_id: books.chart_id.clone(),
        name: "Metformin".to_string(),
        detail: Some("500 mg twice daily".to_string()),
        source: Some("Patient".to_string()),
        status: "active".to_string(),
        last_event_id: events[0].id.clone(),
    };
    assert_eq!(stored(&books, HistoryKind::Medication, &id), expected);
    assert_eq!(replayed(&books, HistoryKind::Medication, &id), expected);
    let view = medical_history(&books);
    assert_eq!(view.medications.len(), 1);
    assert_eq!(
        view.medications[0].listed.entry.source.as_deref(),
        Some("Patient")
    );
    assert_eq!(
        view.medications[0].listed.recorded_on,
        chrono::NaiveDate::from_ymd_opt(2026, 11, 3).unwrap()
    );
}

#[test]
fn recording_a_medication_without_a_source_or_with_a_blank_source_stores_none() {
    let books = books();
    let omitted = apply(
        &books.db,
        HistoryKind::Medication,
        "med-omitted",
        &HistoryAction::Record {
            chart_id: &books.chart_id,
            details: EntryDetails {
                name: "Lisinopril",
                detail: Some("10 mg daily"),
                source: None,
            },
        },
    )
    .unwrap();
    let blank = apply(
        &books.db,
        HistoryKind::Medication,
        "med-blank",
        &HistoryAction::Record {
            chart_id: &books.chart_id,
            details: EntryDetails {
                name: "Atorvastatin",
                detail: Some("20 mg nightly"),
                source: Some("   "),
            },
        },
    )
    .unwrap();
    for id in [&omitted, &blank] {
        let events = chart_events::read_stream(&books.db, StreamType::Medication, id).unwrap();
        let source_type: Option<String> = books
            .db
            .conn()
            .query_row(
                "SELECT json_type(?1, '$.source')",
                [&events[0].payload],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(source_type, None);
        assert_eq!(stored(&books, HistoryKind::Medication, id).source, None);
        assert_eq!(
            replayed(&books, HistoryKind::Medication, id),
            stored(&books, HistoryKind::Medication, id)
        );
    }
}

#[test]
fn revising_a_medication_updates_and_clears_its_source_and_keeps_the_earlier_source_in_superseded()
{
    let books = books();
    let id = apply(
        &books.db,
        HistoryKind::Medication,
        "med-record",
        &HistoryAction::Record {
            chart_id: &books.chart_id,
            details: EntryDetails {
                name: "Warfarin",
                detail: Some("5 mg daily"),
                source: Some("Patient"),
            },
        },
    )
    .unwrap();
    apply(
        &books.db,
        HistoryKind::Medication,
        "med-revise-pharmacy",
        &HistoryAction::Revise {
            id: &id,
            details: EntryDetails {
                name: "Warfarin",
                detail: Some("2.5 mg daily"),
                source: Some("  Pharmacy  "),
            },
            reason: "Confirmed with pharmacy",
        },
    )
    .unwrap();
    assert_eq!(
        stored(&books, HistoryKind::Medication, &id)
            .source
            .as_deref(),
        Some("Pharmacy")
    );
    assert_stored_matches_replay(&books, HistoryKind::Medication, &id, "revising source");
    let after_first = medical_history(&books);
    assert_eq!(
        after_first.medications[0].superseded,
        [SupersededVersion {
            name: "Warfarin".to_string(),
            detail: Some("5 mg daily".to_string()),
            source: Some("Patient".to_string()),
            superseded_at: FIXED_INSTANT.to_string(),
            reason: "Confirmed with pharmacy".to_string(),
        }]
    );

    apply(
        &books.db,
        HistoryKind::Medication,
        "med-clear-source",
        &HistoryAction::Revise {
            id: &id,
            details: EntryDetails {
                name: "Warfarin",
                detail: Some("2.5 mg daily"),
                source: Some("   "),
            },
            reason: "Source unverified",
        },
    )
    .unwrap();
    assert_eq!(stored(&books, HistoryKind::Medication, &id).source, None);
    assert_stored_matches_replay(&books, HistoryKind::Medication, &id, "clearing source");
    let after_second = medical_history(&books);
    assert_eq!(
        after_second.medications[0].superseded,
        [
            SupersededVersion {
                name: "Warfarin".to_string(),
                detail: Some("5 mg daily".to_string()),
                source: Some("Patient".to_string()),
                superseded_at: FIXED_INSTANT.to_string(),
                reason: "Confirmed with pharmacy".to_string(),
            },
            SupersededVersion {
                name: "Warfarin".to_string(),
                detail: Some("2.5 mg daily".to_string()),
                source: Some("Pharmacy".to_string()),
                superseded_at: FIXED_INSTANT.to_string(),
                reason: "Source unverified".to_string(),
            },
        ]
    );
}

#[test]
fn a_medication_recorded_event_without_a_source_key_replays_as_none() {
    let books = books();
    let stream_id = "legacy-med-stream";
    let chart_id = books.chart_id.clone();
    prakari::commands::run(
        &books.db,
        "legacy_medication_event",
        &request("legacy-med", "legacy-med"),
        prakari::permissions::Access {
            permission: prakari::permissions::Permission::ChartRecord,
            office_id: None,
        },
        |db, command| {
            chart_events::append_event(
                db,
                command,
                db.now_utc(),
                &chart_events::NewEvent {
                    chart_id: &chart_id,
                    stream_type: StreamType::Medication,
                    stream_id,
                    event_type: "recorded",
                    schema_version: 1,
                    payload: r#"{"name":"Aspirin","dosage":"81 mg daily"}"#,
                },
            )
        },
    )
    .unwrap();
    let projected = stored(&books, HistoryKind::Medication, stream_id);
    assert_eq!(projected.name, "Aspirin");
    assert_eq!(projected.detail.as_deref(), Some("81 mg daily"));
    assert_eq!(projected.source, None);
    assert_eq!(
        replayed(&books, HistoryKind::Medication, stream_id),
        projected
    );
    let view = medical_history(&books);
    assert_eq!(view.medications[0].listed.entry.source, None);
}

#[test]
fn the_medication_table_refuses_an_empty_source() {
    let books = books();
    let id = record(&books, HistoryKind::Medication, "seed-med", "Aspirin");
    let last_event_id = stored(&books, HistoryKind::Medication, &id).last_event_id;
    let inserted = books
        .db
        .conn()
        .execute(
            "INSERT INTO medication (id, chart_id, name, dosage, source, status, last_event_id) \
             VALUES ('kept-source', ?1, 'Aspirin', '81 mg', 'Neighborhood pharmacy', 'active', ?2)",
            rusqlite::params![books.chart_id, last_event_id],
        )
        .unwrap();
    assert_eq!(inserted, 1);
    let kept: String = books
        .db
        .conn()
        .query_row(
            "SELECT source FROM medication WHERE id = 'kept-source'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(kept, "Neighborhood pharmacy");
    let failure = books
        .db
        .conn()
        .execute(
            "INSERT INTO medication (id, chart_id, name, dosage, source, status, last_event_id) \
             VALUES ('empty-source', ?1, 'Aspirin', '81 mg', '', 'active', ?2)",
            rusqlite::params![books.chart_id, last_event_id],
        )
        .expect_err("empty source must be refused by CHECK");
    assert!(
        failure.to_string().contains("CHECK constraint failed"),
        "{failure}"
    );
    let absent: i64 = books
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM medication WHERE id = 'empty-source'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(absent, 0);
}
