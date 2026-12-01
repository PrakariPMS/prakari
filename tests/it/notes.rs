use crate::common::*;
use chrono::Duration;
use prakari::chart_events::{self, StoredEvent, StreamType};
use prakari::clinical::{
    self, AnatomicalTargetInput, ClinicalError, CompletedProcedure, RecordedFinding,
};
use prakari::clinical_corrections::{self, ClinicalStream};
use prakari::commands::{CommandError, CommandRequest, Reader};
use prakari::db::{Clock, Db};
use prakari::history::{self, AllergyAction, EntryDetails, HistoryAction};
use prakari::local_time::LocalRange;
use prakari::notes::{
    self, ChartNote, NewRevision, NoteAction, NoteProjection, NoteRevision, NoteSignature,
    NoteSigned, RevisionDetails,
};
use prakari::permissions::Permission;
use prakari::plans::{self, AppointmentItem, Attachment, PlanTarget, PlanVersion, PlannedItem};
use prakari::schedule::{self, NewAppointment, ResourceSegment};

const FIXED_INSTANT: &str = "2026-11-04T02:00:00.000Z";
const SECOND_USER: &str = "01JA0000000000000000000011";

fn advance(books: &mut Books, seconds: i64) {
    let next = books.db.now_utc().and_utc().fixed_offset() + Duration::seconds(seconds);
    books.db.set_clock(Clock::Fixed(next));
}

fn add_second_user(books: &Books) {
    insert_user_with_template(&books.db, SECOND_USER, "Dentist", "dds");
}

fn second_user_request<'a>(key: &'a str) -> CommandRequest<'a> {
    CommandRequest {
        user_id: SECOND_USER,
        idempotency_key: key,
        request_hash: key,
    }
}

fn start_note(books: &Books, key: &str, body: &str) -> String {
    notes::add_note_revision(
        &books.db,
        &request(key, key),
        &NewRevision::First {
            chart_id: &books.chart_id,
            body,
        },
        &RevisionDetails::default(),
    )
    .unwrap()
}

fn revise_note(books: &Books, key: &str, note_id: &str, body: &str) {
    notes::add_note_revision(
        &books.db,
        &request(key, key),
        &NewRevision::Next { note_id, body },
        &RevisionDetails::default(),
    )
    .unwrap();
}

fn correct_note(books: &Books, key: &str, note_id: &str, body: &str) {
    notes::add_note_revision(
        &books.db,
        &request(key, key),
        &NewRevision::Next { note_id, body },
        &RevisionDetails {
            reason: Some("correction"),
            ..RevisionDetails::default()
        },
    )
    .unwrap();
}

fn sign(books: &Books, key: &str, note_id: &str, revision_hash: &str) -> String {
    try_sign(books, key, note_id, revision_hash).unwrap()
}

fn try_sign(
    books: &Books,
    key: &str,
    note_id: &str,
    revision_hash: &str,
) -> Result<String, CommandError> {
    notes::sign_note(
        &books.db,
        &request(key, key),
        &NoteSignature {
            note_id,
            revision_hash,
        },
    )
}

fn stream(books: &Books, note_id: &str) -> Vec<StoredEvent> {
    chart_events::read_stream(&books.db, StreamType::Note, note_id).unwrap()
}

fn stored(books: &Books, note_id: &str) -> NoteProjection {
    notes::stored_note(&books.db, &READER, note_id)
        .unwrap()
        .unwrap()
}

fn replayed(books: &Books, note_id: &str) -> NoteProjection {
    notes::replay_note(&books.db, &READER, note_id)
        .unwrap()
        .unwrap()
}

fn rows(db: &Db, table: &str) -> i64 {
    count(db, &format!("SELECT COUNT(*) FROM {table}"))
}

fn is_refusal(
    outcome: &Result<String, CommandError>,
    expected: fn(&ClinicalError) -> bool,
) -> bool {
    matches!(outcome, Err(CommandError::Clinical(failure)) if expected(failure))
}

fn record_problem(books: &Books, key: &str, name: &str) -> String {
    history::record_problem(
        &books.db,
        &request(key, key),
        &HistoryAction::Record {
            chart_id: &books.chart_id,
            details: EntryDetails {
                name,
                detail: None,
                source: None,
            },
        },
    )
    .unwrap()
}

fn record_allergy(books: &Books, key: &str, name: &str) -> String {
    history::record_allergy(
        &books.db,
        &request(key, key),
        &AllergyAction::Entry(HistoryAction::Record {
            chart_id: &books.chart_id,
            details: EntryDetails {
                name,
                detail: None,
                source: None,
            },
        }),
    )
    .unwrap()
}

fn record_medication(books: &Books, key: &str, name: &str) -> String {
    history::record_medication(
        &books.db,
        &request(key, key),
        &HistoryAction::Record {
            chart_id: &books.chart_id,
            details: EntryDetails {
                name,
                detail: None,
                source: None,
            },
        },
    )
    .unwrap()
}

fn listed(books: &Books, chart_id: &str) -> Vec<(String, String)> {
    chart_events::chronological_events(&books.db, &READER, chart_id)
        .unwrap()
        .into_iter()
        .map(|entry| (entry.stream_type, entry.event_type))
        .collect()
}

fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
    expected
        .iter()
        .map(|(stream_type, event_type)| (stream_type.to_string(), event_type.to_string()))
        .collect()
}

#[test]
fn the_first_revision_creates_the_note_stream_and_projection() {
    let books = books();
    let note_id = start_note(&books, "note", "Patient reports sensitivity.");
    let events = stream(&books, &note_id);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event_type, "revision_added");
    assert_eq!(events[0].chart_id, books.chart_id);
    assert_eq!(events[0].user_id, PRAKARI_ACTOR);
    assert_eq!(events[0].recorded_at, FIXED_INSTANT);
    assert!(events[0].payload.contains("Patient reports sensitivity."));
    assert_eq!(
        stored(&books, &note_id),
        NoteProjection {
            id: note_id.clone(),
            chart_id: books.chart_id.clone(),
            body: "Patient reports sensitivity.".to_string(),
            revision_event_id: events[0].id.clone(),
            signed_event_id: None,
            signed_revision_event_id: None,
            last_event_id: events[0].id.clone(),
        }
    );
}

#[test]
fn a_later_revision_replaces_the_current_text_and_keeps_the_earlier_revision_in_the_stream() {
    let books = books();
    let note_id = start_note(&books, "note", "first draft");
    revise_note(&books, "again", &note_id, "second draft");
    let events = stream(&books, &note_id);
    assert_eq!(events.len(), 2);
    assert!(events[0].payload.contains("first draft"));
    assert!(events[1].payload.contains("second draft"));
    assert_eq!(
        events[1].prev_hash.as_deref(),
        Some(events[0].hash.as_str())
    );
    assert_eq!(
        notes::current_text(&books.db, &READER, &note_id)
            .unwrap()
            .as_deref(),
        Some("second draft")
    );
    assert_eq!(stored(&books, &note_id).revision_event_id, events[1].id);
}

#[test]
fn a_signed_event_stores_the_signer_the_instant_and_the_hash_of_one_revision() {
    let mut books = books();
    add_second_user(&books);
    let note_id = start_note(&books, "note", "exam findings");
    let revision = stream(&books, &note_id).remove(0);
    advance(&mut books, 60);
    let signed_id = notes::sign_note(
        &books.db,
        &second_user_request("sign"),
        &NoteSignature {
            note_id: &note_id,
            revision_hash: &revision.hash,
        },
    )
    .unwrap();
    let events = stream(&books, &note_id);
    assert_eq!(events.len(), 2);
    let signed = &events[1];
    assert_eq!(signed.id, signed_id);
    assert_eq!(signed.event_type, "signed");
    assert_eq!(signed.user_id, SECOND_USER);
    assert_eq!(signed.recorded_at, "2026-11-04T02:01:00.000Z");
    let payload: (String, String, String) = books
        .db
        .conn()
        .query_row(
            "SELECT json_extract(?1, '$.revision_event_id'), \
                    json_extract(?1, '$.revision_hash'), json_extract(?1, '$.hash_alg')",
            [&signed.payload],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        payload,
        (revision.id.clone(), revision.hash, revision.hash_alg)
    );
    assert_eq!(
        stored(&books, &note_id).signed_event_id.as_deref(),
        Some(signed_id.as_str())
    );
}

#[test]
fn signing_an_earlier_revision_binds_that_revision_even_when_a_later_one_exists() {
    let books = books();
    let note_id = start_note(&books, "note", "first draft");
    revise_note(&books, "again", &note_id, "second draft");
    let first = stream(&books, &note_id).remove(0);
    sign(&books, "sign", &note_id, &first.hash);
    assert_eq!(
        notes::signed_text(&books.db, &READER, &note_id)
            .unwrap()
            .as_deref(),
        Some("first draft")
    );
    assert_eq!(
        notes::current_text(&books.db, &READER, &note_id)
            .unwrap()
            .as_deref(),
        Some("second draft")
    );
    assert_eq!(
        stored(&books, &note_id).signed_revision_event_id.as_deref(),
        Some(first.id.as_str())
    );
}

#[test]
fn signing_refuses_a_hash_that_is_not_a_revision_of_that_note() {
    let books = books();
    let note_id = start_note(&books, "note", "this note");
    let other_note = start_note(&books, "other", "another note");
    let own_revision = stream(&books, &note_id).remove(0);
    let foreign_revision = stream(&books, &other_note).remove(0);
    let signed_id = sign(&books, "sign", &note_id, &own_revision.hash);
    let signed = stream(&books, &note_id).remove(1);
    assert_eq!(signed.id, signed_id);
    let events_before = rows(&books.db, "chart_event");
    let commands_before = rows(&books.db, "command");
    for (key, hash) in [
        ("unknown", "0000"),
        ("foreign", foreign_revision.hash.as_str()),
        ("signature", signed.hash.as_str()),
    ] {
        let outcome = try_sign(&books, key, &note_id, hash);
        assert!(
            is_refusal(&outcome, |failure| matches!(
                failure,
                ClinicalError::NoteRevisionNotFound
            )),
            "{key}"
        );
    }
    assert_eq!(rows(&books.db, "chart_event"), events_before);
    assert_eq!(rows(&books.db, "command"), commands_before);
}

#[test]
fn a_revision_after_a_signature_points_at_the_signed_event_and_the_signed_text_stays_in_the_stream()
{
    let books = books();
    let note_id = start_note(&books, "note", "original text");
    let revision = stream(&books, &note_id).remove(0);
    let signed_id = sign(&books, "sign", &note_id, &revision.hash);
    correct_note(&books, "correct", &note_id, "corrected text");
    let events = stream(&books, &note_id);
    assert_eq!(events.len(), 3);
    assert_eq!(events[2].event_type, "revision_added");
    let pointer: String = books
        .db
        .conn()
        .query_row(
            "SELECT json_extract(?1, '$.corrects_signed_event_id')",
            [&events[2].payload],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(pointer, signed_id);
    assert!(events[0].payload.contains("original text"));
    assert_eq!(events[0], revision);
    assert_eq!(
        notes::signed_text(&books.db, &READER, &note_id)
            .unwrap()
            .as_deref(),
        Some("original text")
    );
    assert_eq!(
        notes::current_text(&books.db, &READER, &note_id)
            .unwrap()
            .as_deref(),
        Some("corrected text")
    );
}

#[test]
fn a_revision_before_any_signature_points_at_nothing() {
    let books = books();
    let note_id = start_note(&books, "note", "first draft");
    revise_note(&books, "again", &note_id, "second draft");
    let pointer: Option<String> = books
        .db
        .conn()
        .query_row(
            "SELECT json_extract(?1, '$.corrects_signed_event_id')",
            [&stream(&books, &note_id)[1].payload],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(pointer, None);
}

#[test]
fn a_revision_of_an_unsigned_correction_does_not_point_at_the_earlier_signature() {
    let books = books();
    let note_id = start_note(&books, "note", "original text");
    let revision = stream(&books, &note_id).remove(0);
    sign(&books, "sign", &note_id, &revision.hash);
    correct_note(&books, "correct", &note_id, "corrected text");
    revise_note(&books, "polish", &note_id, "polished text");
    let pointer: Option<String> = books
        .db
        .conn()
        .query_row(
            "SELECT json_extract(?1, '$.corrects_signed_event_id')",
            [&stream(&books, &note_id)[3].payload],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(pointer, None);
}

#[test]
fn a_note_that_was_never_signed_has_no_signed_text() {
    let books = books();
    let note_id = start_note(&books, "note", "draft");
    assert_eq!(
        notes::signed_text(&books.db, &READER, &note_id).unwrap(),
        None
    );
    assert_eq!(
        notes::signed_text(&books.db, &READER, "missing").unwrap(),
        None
    );
    assert_eq!(
        notes::current_text(&books.db, &READER, "missing").unwrap(),
        None
    );
}

#[test]
fn the_latest_signature_decides_the_signed_text() {
    let books = books();
    let note_id = start_note(&books, "note", "first draft");
    revise_note(&books, "again", &note_id, "second draft");
    let events = stream(&books, &note_id);
    sign(&books, "sign-first", &note_id, &events[0].hash);
    sign(&books, "sign-second", &note_id, &events[1].hash);
    assert_eq!(
        notes::signed_text(&books.db, &READER, &note_id)
            .unwrap()
            .as_deref(),
        Some("second draft")
    );
    assert_eq!(replayed(&books, &note_id), stored(&books, &note_id));
}

#[test]
fn replay_matches_the_projection_after_revise_sign_and_a_correction() {
    let books = books();
    let note_id = start_note(&books, "note", "first draft");
    assert_eq!(replayed(&books, &note_id), stored(&books, &note_id));
    revise_note(&books, "again", &note_id, "second draft");
    assert_eq!(replayed(&books, &note_id), stored(&books, &note_id));
    let second = stream(&books, &note_id).remove(1);
    sign(&books, "sign", &note_id, &second.hash);
    assert_eq!(replayed(&books, &note_id), stored(&books, &note_id));
    assert_eq!(
        stored(&books, &note_id).signed_revision_event_id.as_deref(),
        Some(second.id.as_str())
    );
    correct_note(&books, "correct", &note_id, "third draft");
    assert_eq!(replayed(&books, &note_id), stored(&books, &note_id));
    assert_eq!(stored(&books, &note_id).body, "third draft");
}

fn assert_stored_matches_replay(books: &Books, note_id: &str, after: &str) {
    assert_eq!(
        stored(books, note_id),
        replayed(books, note_id),
        "stored note differs from its replay after {after}"
    );
}

#[test]
fn the_note_row_equals_the_replay_of_its_stream_after_every_command() {
    let books = books();
    let note_id = start_note(&books, "note", "first draft");
    assert_stored_matches_replay(&books, &note_id, "starting the note");
    revise_note(&books, "again", &note_id, "second draft");
    assert_stored_matches_replay(&books, &note_id, "revising");
    let events = stream(&books, &note_id);
    sign(&books, "sign-second", &note_id, &events[1].hash);
    assert_stored_matches_replay(&books, &note_id, "signing the latest revision");
    correct_note(&books, "correct", &note_id, "third draft");
    assert_stored_matches_replay(&books, &note_id, "correcting the signed revision");
    let before = stored(&books, &note_id);
    assert!(is_refusal(
        &try_sign(&books, "sign-first", &note_id, &events[0].hash),
        |failure| matches!(failure, ClinicalError::NoteNewerRevisionSigned)
    ));
    assert_eq!(stored(&books, &note_id), before);
    assert_stored_matches_replay(&books, &note_id, "refusing to sign an earlier revision");
    let note = stored(&books, &note_id);
    assert_eq!(note.body, "third draft");
    assert_eq!(
        note.signed_revision_event_id.as_deref(),
        Some(events[1].id.as_str())
    );
    assert_eq!(
        notes::signed_text(&books.db, &READER, &note_id)
            .unwrap()
            .as_deref(),
        Some("second draft")
    );
    assert!(chart_notes(&books)[0].revisions[0].signed.is_none());
}

#[test]
fn reading_an_old_stream_with_a_late_duplicate_keeps_the_current_signature_and_first_signer() {
    let mut books = books();
    add_second_user(&books);
    let note_id = start_note(&books, "note", "first draft");
    let first_hash = stream(&books, &note_id)[0].hash.clone();
    sign(&books, "sign-first", &note_id, &first_hash);
    correct_note(&books, "correct", &note_id, "second draft");
    let events = stream(&books, &note_id);
    let signed_second = sign(&books, "sign-second", &note_id, &events[2].hash);
    let before = chart_notes(&books).remove(0);
    advance(&mut books, 60);
    prakari::commands::run(
        &books.db,
        "legacy_signature",
        &second_user_request("old-client"),
        prakari::permissions::Access {
            permission: Permission::NoteSign,
            office_id: None,
        },
        |db, command| {
            chart_events::append_event(
                db,
                command,
                db.now_utc(),
                &chart_events::NewEvent {
                    chart_id: &books.chart_id,
                    stream_type: StreamType::Note,
                    stream_id: &note_id,
                    event_type: "signed",
                    schema_version: 1,
                    payload: &events[1].payload,
                },
            )
        },
    )
    .unwrap();

    assert_eq!(chart_notes(&books)[0], before);
    assert_eq!(
        notes::signed_text(&books.db, &READER, &note_id)
            .unwrap()
            .as_deref(),
        Some("second draft")
    );
    assert!(is_refusal(
        &try_sign(&books, "retry-second", &note_id, &events[2].hash),
        |failure| matches!(failure, ClinicalError::NoteAlreadySigned)
    ));
    correct_note(&books, "correct-again", &note_id, "third draft");
    let latest = stream(&books, &note_id).pop().unwrap();
    assert_eq!(
        payload_field(&books, &latest, "$.corrects_signed_event_id"),
        Some(signed_second)
    );
}

#[test]
fn replaying_an_unknown_note_finds_nothing() {
    let books = books();
    assert_eq!(
        notes::replay_note(&books.db, &READER, "missing").unwrap(),
        None
    );
    assert_eq!(
        notes::stored_note(&books.db, &READER, "missing").unwrap(),
        None
    );
}

#[test]
fn a_note_cannot_be_started_on_an_imported_chart() {
    let books = books();
    let imported = imported_chart(&books);
    let events_before = rows(&books.db, "chart_event");
    let outcome = notes::add_note_revision(
        &books.db,
        &request("note", "note"),
        &NewRevision::First {
            chart_id: &imported,
            body: "text",
        },
        &RevisionDetails::default(),
    );
    assert!(is_refusal(&outcome, |failure| matches!(
        failure,
        ClinicalError::ImportedChartIsReadOnly
    )));
    assert_eq!(rows(&books.db, "chart_event"), events_before);
    assert_eq!(rows(&books.db, "note"), 0);
}

#[test]
fn revising_or_signing_an_unknown_note_is_refused() {
    let books = books();
    let revision = notes::add_note_revision(
        &books.db,
        &request("revise", "revise"),
        &NewRevision::Next {
            note_id: "missing",
            body: "text",
        },
        &RevisionDetails::default(),
    );
    assert!(is_refusal(&revision, |failure| matches!(
        failure,
        ClinicalError::UnknownNote
    )));
    let signature = try_sign(&books, "sign", "missing", "hash");
    assert!(is_refusal(&signature, |failure| matches!(
        failure,
        ClinicalError::UnknownNote
    )));
}

#[test]
fn a_note_on_an_unknown_chart_is_refused() {
    let books = books();
    let outcome = notes::add_note_revision(
        &books.db,
        &request("note", "note"),
        &NewRevision::First {
            chart_id: "missing",
            body: "text",
        },
        &RevisionDetails::default(),
    );
    assert!(is_refusal(&outcome, |failure| matches!(
        failure,
        ClinicalError::UnknownChart
    )));
}

#[test]
fn a_blank_revision_is_refused_and_writes_nothing() {
    let books = books();
    let note_id = start_note(&books, "note", "text");
    let events_before = rows(&books.db, "chart_event");
    for (key, new_revision) in [
        (
            "blank-first",
            NewRevision::First {
                chart_id: &books.chart_id,
                body: "  ",
            },
        ),
        (
            "blank-next",
            NewRevision::Next {
                note_id: &note_id,
                body: "",
            },
        ),
    ] {
        let outcome = notes::add_note_revision(
            &books.db,
            &request(key, key),
            &new_revision,
            &RevisionDetails::default(),
        );
        assert!(
            is_refusal(&outcome, |failure| matches!(
                failure,
                ClinicalError::NoteBodyRequired
            )),
            "{key}"
        );
    }
    assert_eq!(rows(&books.db, "chart_event"), events_before);
}

#[test]
fn repeating_a_note_command_with_the_same_key_writes_nothing_new() {
    let books = books();
    let first = start_note(&books, "note", "text");
    let repeated = start_note(&books, "note", "text");
    assert_eq!(first, repeated);
    assert_eq!(rows(&books.db, "chart_event"), 1);
    let hash = stream(&books, &first).remove(0).hash;
    let signed = sign(&books, "sign", &first, &hash);
    assert_eq!(sign(&books, "sign", &first, &hash), signed);
    assert_eq!(rows(&books.db, "chart_event"), 2);
}

#[test]
fn note_commands_write_a_success_audit_event_for_the_patient() {
    let books = books();
    let note_id = start_note(&books, "note", "text");
    let hash = stream(&books, &note_id).remove(0).hash;
    sign(&books, "sign", &note_id, &hash);
    let audited: Vec<(String, String, String, String)> = {
        let mut statement = books
            .db
            .conn()
            .prepare(
                "SELECT action, target_table, target_id, patient_id FROM audit_event \
                 WHERE outcome = 'success' ORDER BY position",
            )
            .unwrap();
        statement
            .query_map([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    let note_audits: Vec<_> = audited
        .into_iter()
        .filter(|(action, ..)| action == "add_note_revision" || action == "sign_note")
        .collect();
    assert_eq!(
        note_audits,
        [
            (
                "add_note_revision".to_string(),
                "note".to_string(),
                note_id.clone(),
                books.patient_id.clone()
            ),
            (
                "sign_note".to_string(),
                "note".to_string(),
                note_id,
                books.patient_id.clone()
            ),
        ]
    );
}

#[test]
fn the_chronological_list_orders_note_history_and_procedure_events_by_recorded_instant() {
    let mut books = books();
    record_problem(&books, "problem", "Hypertension");
    advance(&mut books, 60);
    let note_id = start_note(&books, "note", "exam");
    advance(&mut books, 60);
    complete_on(
        &books.db,
        "procedure",
        &books.chart_id,
        CODE,
        service_date(),
    );
    advance(&mut books, 60);
    record_allergy(&books, "allergy", "Penicillin");
    advance(&mut books, 60);
    record_medication(&books, "medication", "Lisinopril");
    advance(&mut books, 60);
    let hash = stream(&books, &note_id).remove(0).hash;
    sign(&books, "sign", &note_id, &hash);
    advance(&mut books, 60);
    correct_note(&books, "revise", &note_id, "exam, amended");
    assert_eq!(
        listed(&books, &books.chart_id),
        pairs(&[
            ("problem", "recorded"),
            ("note", "revision_added"),
            ("procedure", "completed"),
            ("allergy", "recorded"),
            ("medication", "recorded"),
            ("note", "signed"),
            ("note", "revision_added"),
        ])
    );
    let instants: Vec<String> =
        chart_events::chronological_events(&books.db, &READER, &books.chart_id)
            .unwrap()
            .into_iter()
            .map(|entry| entry.recorded_at)
            .collect();
    let mut sorted = instants.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(instants, sorted);
}

#[test]
fn events_recorded_at_the_same_instant_list_in_write_order_that_keeps_each_stream_in_sequence() {
    let books = books();
    record_problem(&books, "problem", "Hypertension");
    record_medication(&books, "medication", "Lisinopril");
    let note_id = start_note(&books, "note", "first draft");
    revise_note(&books, "again", &note_id, "second draft");
    record_allergy(&books, "allergy", "Penicillin");
    let expected = pairs(&[
        ("problem", "recorded"),
        ("medication", "recorded"),
        ("note", "revision_added"),
        ("note", "revision_added"),
        ("allergy", "recorded"),
    ]);
    assert_eq!(listed(&books, &books.chart_id), expected);
    let listed_note_event_ids: Vec<String> =
        chart_events::chronological_events(&books.db, &READER, &books.chart_id)
            .unwrap()
            .into_iter()
            .filter(|entry| entry.stream_type == "note")
            .map(|entry| entry.event_id)
            .collect();
    let stream_ids: Vec<String> = stream(&books, &note_id)
        .into_iter()
        .map(|event| event.id)
        .collect();
    assert_eq!(listed_note_event_ids, stream_ids);
}

#[test]
fn event_positions_count_up_from_one_in_append_order_across_streams() {
    let books = books();
    record_problem(&books, "problem", "Hypertension");
    record_medication(&books, "medication", "Lisinopril");
    let note_id = start_note(&books, "note", "first draft");
    revise_note(&books, "again", &note_id, "second draft");
    record_allergy(&books, "allergy", "Penicillin");
    let mut statement = books
        .db
        .conn()
        .prepare("SELECT stream_type, position FROM chart_event ORDER BY position")
        .unwrap();
    let rows: Vec<(String, i64)> = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let expected: Vec<(String, i64)> = ["problem", "medication", "note", "note", "allergy"]
        .iter()
        .zip(1..)
        .map(|(stream_type, position)| (stream_type.to_string(), position))
        .collect();
    assert_eq!(rows, expected);
}

#[test]
fn the_chronological_list_leaves_out_other_charts_and_imported_charts() {
    let books = books();
    record_problem(&books, "problem", "Hypertension");
    let (other_patient, _) = new_patient(&books.db, "grace", "Grace", "Hopper");
    let other_chart = office_chart(&books.db, &other_patient);
    notes::add_note_revision(
        &books.db,
        &request("other-note", "other-note"),
        &NewRevision::First {
            chart_id: &other_chart,
            body: "someone else",
        },
        &RevisionDetails::default(),
    )
    .unwrap();
    let imported = imported_chart(&books);
    assert_eq!(
        listed(&books, &books.chart_id),
        pairs(&[("problem", "recorded")])
    );
    assert_eq!(
        listed(&books, &other_chart),
        pairs(&[("note", "revision_added")])
    );
    assert_eq!(listed(&books, &imported), Vec::new());
    assert_eq!(listed(&books, "missing"), Vec::new());
}

#[test]
fn the_chronological_list_includes_finding_events_because_the_chart_history_must_show_what_was_observed()
 {
    let mut books = books();
    record_problem(&books, "problem", "Hypertension");
    advance(&mut books, 60);
    clinical_finding(&books);
    assert_eq!(
        listed(&books, &books.chart_id),
        pairs(&[("problem", "recorded"), ("finding", "recorded")])
    );
}

const SIGNER_ROLE: &str = "test-role-note-signer";
const WRITER_ROLE: &str = "test-role-note-writer";
const WRITER: &str = "01JA0000000000000000000012";
const SIGNER: &str = "01JA0000000000000000000013";

fn visit_range() -> LocalRange<'static> {
    LocalRange {
        starts_local: Some("2026-11-10T09:00:00"),
        ends_local: Some("2026-11-10T10:00:00"),
        start_utc_offset: None,
        end_utc_offset: None,
    }
}

fn visit(books: &Books, key: &str) -> String {
    insert_prakari_provider_office(
        &books.db,
        PRAKARI_PROVIDER,
        PRAKARI_OFFICE,
        "2020-01-01",
        None,
    );
    for weekday in 0..7 {
        insert_prakari_availability_rule(
            &books.db,
            &WeeklyRule {
                office_id: PRAKARI_OFFICE,
                provider_id: Some(PRAKARI_PROVIDER),
                operatory_id: None,
                weekday,
                start_time: "00:00",
                end_time: "23:00",
                effective_from: "2020-01-01",
                effective_to: None,
            },
        );
    }
    schedule::book_appointment(
        &books.db,
        &request(key, key),
        &NewAppointment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            visit: visit_range(),
            operatory: None,
            dentist: Some(ResourceSegment {
                resource_id: PRAKARI_PROVIDER,
                range: visit_range(),
            }),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap()
    .appointment_id
}

fn attach_procedure(books: &Books, key: &str, appointment_id: &str, procedure_id: &str) {
    plans::attach_to_appointment(
        &books.db,
        &request(key, key),
        &Attachment {
            appointment_id,
            item: AppointmentItem::Procedure(procedure_id),
        },
    )
    .unwrap();
}

fn completed_procedure(books: &Books, key: &str) -> String {
    complete_on(&books.db, key, &books.chart_id, CODE, service_date())
}

fn start_detailed_note(books: &Books, key: &str, body: &str, details: &RevisionDetails) -> String {
    notes::add_note_revision(
        &books.db,
        &request(key, key),
        &NewRevision::First {
            chart_id: &books.chart_id,
            body,
        },
        details,
    )
    .unwrap()
}

fn try_correct(
    books: &Books,
    key: &str,
    note_id: &str,
    reason: Option<&str>,
) -> Result<String, CommandError> {
    notes::add_note_revision(
        &books.db,
        &request(key, key),
        &NewRevision::Next {
            note_id,
            body: "corrected text",
        },
        &RevisionDetails {
            reason,
            ..RevisionDetails::default()
        },
    )
}

fn payload_field(books: &Books, event: &StoredEvent, path: &str) -> Option<String> {
    books
        .db
        .conn()
        .query_row(
            "SELECT json_extract(?1, ?2)",
            [&event.payload, path],
            |row| row.get(0),
        )
        .unwrap()
}

fn chart_notes(books: &Books) -> Vec<ChartNote> {
    notes::chart_notes(&books.db, &READER, &books.chart_id).unwrap()
}

fn first_revision(books: &Books, note_id: &str) -> NoteRevision {
    let event = stream(books, note_id).remove(0);
    NoteRevision {
        event_id: event.id,
        body: payload_field(books, &stream(books, note_id)[0], "$.body").unwrap(),
        recorded_at: event.recorded_at,
        author_name: "Front Desk".to_string(),
        reason: None,
        corrects_signed_event_id: None,
        signed: None,
    }
}

#[test]
fn a_revision_stores_its_visit_teeth_and_the_procedures_attached_to_the_visit() {
    let books = books();
    let appointment_id = visit(&books, "visit");
    let procedure_id = completed_procedure(&books, "procedure");
    attach_procedure(&books, "attach", &appointment_id, &procedure_id);
    let note_id = start_detailed_note(
        &books,
        "note",
        "Crown prepped.",
        &RevisionDetails {
            appointment_id: Some(&appointment_id),
            teeth: &["8", "9"],
            reason: None,
        },
    );
    let event = stream(&books, &note_id).remove(0);
    assert_eq!(event.schema_version, 1);
    assert_eq!(
        payload_field(&books, &event, "$.appointment_id").as_deref(),
        Some(appointment_id.as_str())
    );
    assert_eq!(
        payload_field(&books, &event, "$.procedure_ids").as_deref(),
        Some(format!("[\"{procedure_id}\"]").as_str())
    );
    assert_eq!(
        payload_field(&books, &event, "$.teeth").as_deref(),
        Some("[\"8\",\"9\"]")
    );
    assert_eq!(payload_field(&books, &event, "$.reason"), None);
    assert_eq!(replayed(&books, &note_id), stored(&books, &note_id));
}

#[test]
fn a_revision_without_a_visit_or_teeth_stores_those_fields_as_null() {
    let books = books();
    let note_id = start_note(&books, "note", "Phone call.");
    let event = stream(&books, &note_id).remove(0);
    for path in [
        "$.appointment_id",
        "$.procedure_ids",
        "$.teeth",
        "$.reason",
        "$.corrects_signed_event_id",
    ] {
        assert_eq!(payload_field(&books, &event, path), None, "{path}");
    }
}

#[test]
fn procedure_ids_follow_the_visit_items_in_order_through_plan_items_and_skip_procedures_entered_in_error()
 {
    let books = books();
    let appointment_id = visit(&books, "visit");
    let at_visit = RevisionDetails {
        appointment_id: Some(&appointment_id),
        ..RevisionDetails::default()
    };
    let empty = start_detailed_note(&books, "empty", "Nothing attached yet.", &at_visit);
    let direct = completed_procedure(&books, "direct");
    let mistaken = completed_procedure(&books, "mistaken");
    let version = plans::save_plan_version(
        &books.db,
        &request("plan", "plan"),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &books.chart_id,
            },
            label: "Option A",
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
    let plan_item_id: String = books
        .db
        .conn()
        .query_row(
            "SELECT id FROM treatment_plan_item WHERE version_id = ?1",
            [&version],
            |row| row.get(0),
        )
        .unwrap();
    plans::attach_to_appointment(
        &books.db,
        &request("attach-plan", "attach-plan"),
        &Attachment {
            appointment_id: &appointment_id,
            item: AppointmentItem::PlanItem(&plan_item_id),
        },
    )
    .unwrap();
    attach_procedure(&books, "attach-direct", &appointment_id, &direct);
    attach_procedure(&books, "attach-mistaken", &appointment_id, &mistaken);
    clinical_corrections::enter_in_error(
        &books.db,
        &request("mistake", "mistake"),
        ClinicalStream::Procedure(&mistaken),
        "wrong tooth",
    )
    .unwrap();
    let from_plan = clinical::complete_procedure(
        &books.db,
        &request("complete-plan", "complete-plan"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: CODE,
            service_date: service_date(),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: whole_mouth(),
            plan_item_id: Some(&plan_item_id),
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: None,
        },
    )
    .unwrap()
    .procedure_id;
    let note_id = start_detailed_note(&books, "note", "Visit done.", &at_visit);
    let procedure_ids =
        |note_id: &str| payload_field(&books, &stream(&books, note_id)[0], "$.procedure_ids");
    assert_eq!(procedure_ids(&empty).as_deref(), Some("[]"));
    assert_eq!(
        procedure_ids(&note_id).as_deref(),
        Some(format!("[\"{from_plan}\",\"{direct}\"]").as_str())
    );
}

#[test]
fn each_revision_names_the_signer_and_instant_of_the_signature_that_bound_it() {
    let mut books = books();
    add_second_user(&books);
    let note_id = start_note(&books, "note", "first draft");
    revise_note(&books, "again", &note_id, "second draft");
    let events = stream(&books, &note_id);
    advance(&mut books, 60);
    notes::sign_note(
        &books.db,
        &second_user_request("sign-first"),
        &NoteSignature {
            note_id: &note_id,
            revision_hash: &events[0].hash,
        },
    )
    .unwrap();
    advance(&mut books, 60);
    sign(&books, "sign-second", &note_id, &events[1].hash);
    advance(&mut books, 60);
    correct_note(&books, "correct", &note_id, "third draft");
    let signed: Vec<Option<NoteSigned>> = chart_notes(&books)[0]
        .revisions
        .iter()
        .map(|revision| revision.signed.clone())
        .collect();
    assert_eq!(
        signed,
        [
            Some(NoteSigned {
                signer_name: "Dentist".to_string(),
                signed_at: "2026-11-04T02:01:00.000Z".to_string(),
            }),
            Some(NoteSigned {
                signer_name: "Front Desk".to_string(),
                signed_at: "2026-11-04T02:02:00.000Z".to_string(),
            }),
            None,
        ]
    );
}

#[test]
fn a_signed_revision_cannot_be_signed_again_by_another_user_and_keeps_its_first_signer() {
    let mut books = books();
    add_second_user(&books);
    let note_id = start_note(&books, "note", "text");
    let hash = stream(&books, &note_id).remove(0).hash;
    advance(&mut books, 60);
    sign(&books, "sign-once", &note_id, &hash);
    advance(&mut books, 60);
    let events_before = rows(&books.db, "chart_event");
    let outcome = notes::sign_note(
        &books.db,
        &second_user_request("sign-twice"),
        &NoteSignature {
            note_id: &note_id,
            revision_hash: &hash,
        },
    );
    assert!(is_refusal(&outcome, |failure| matches!(
        failure,
        ClinicalError::NoteAlreadySigned
    )));
    assert_eq!(rows(&books.db, "chart_event"), events_before);
    assert_eq!(
        chart_notes(&books)[0].revisions[0].signed,
        Some(NoteSigned {
            signer_name: "Front Desk".to_string(),
            signed_at: "2026-11-04T02:01:00.000Z".to_string(),
        })
    );
}

#[test]
fn a_signed_revision_cannot_be_signed_again_by_its_own_signer() {
    let books = books();
    let note_id = start_note(&books, "note", "text");
    let hash = stream(&books, &note_id).remove(0).hash;
    let first = sign(&books, "sign-once", &note_id, &hash);
    let outcome = try_sign(&books, "sign-twice", &note_id, &hash);
    assert!(is_refusal(&outcome, |failure| matches!(
        failure,
        ClinicalError::NoteAlreadySigned
    )));
    assert_eq!(stored(&books, &note_id).signed_event_id, Some(first));
    assert_eq!(stream(&books, &note_id).len(), 2);
}

#[test]
fn signing_a_correction_prevents_resigning_both_the_correction_and_the_original() {
    let books = books();
    let note_id = start_note(&books, "note", "text");
    let first_hash = stream(&books, &note_id).remove(0).hash;
    sign(&books, "sign-first", &note_id, &first_hash);
    correct_note(&books, "correct", &note_id, "better text");
    let corrected_hash = stream(&books, &note_id).remove(2).hash;
    let second = sign(&books, "sign-corrected", &note_id, &corrected_hash);
    let events_before = rows(&books.db, "chart_event");
    let before = chart_notes(&books).remove(0);
    assert!(is_refusal(
        &try_sign(&books, "sign-original-again", &note_id, &first_hash),
        |failure| matches!(failure, ClinicalError::NoteAlreadySigned)
    ));
    assert_eq!(rows(&books.db, "chart_event"), events_before);
    assert_eq!(chart_notes(&books)[0], before);
    assert_eq!(before.allowed_actions, [NoteAction::Correct]);
    assert_eq!(stored(&books, &note_id).signed_event_id, Some(second));
    assert_stored_matches_replay(
        &books,
        &note_id,
        "refusing to re-sign the original revision",
    );
    assert!(is_refusal(
        &try_sign(&books, "sign-corrected-again", &note_id, &corrected_hash),
        |failure| matches!(failure, ClinicalError::NoteAlreadySigned)
    ));
}

#[test]
fn the_note_offers_exactly_the_actions_a_command_accepts_in_every_signing_state() {
    type Build = fn(&Books) -> String;
    fn unsigned(books: &Books) -> String {
        start_note(books, "note", "text")
    }
    fn signed(books: &Books) -> String {
        let note_id = unsigned(books);
        let hash = stream(books, &note_id).remove(0).hash;
        sign(books, "sign", &note_id, &hash);
        note_id
    }
    fn corrected_unsigned(books: &Books) -> String {
        let note_id = signed(books);
        correct_note(books, "correct", &note_id, "better text");
        note_id
    }
    fn corrected_signed(books: &Books) -> String {
        let note_id = corrected_unsigned(books);
        let hash = stream(books, &note_id).remove(2).hash;
        sign(books, "sign-corrected", &note_id, &hash);
        note_id
    }
    let situations: [(&str, Build, &[NoteAction]); 4] = [
        (
            "unsigned",
            unsigned,
            &[NoteAction::Sign, NoteAction::Correct],
        ),
        ("signed", signed, &[NoteAction::Correct]),
        (
            "corrected and unsigned",
            corrected_unsigned,
            &[NoteAction::Sign, NoteAction::Correct],
        ),
        (
            "corrected and signed",
            corrected_signed,
            &[NoteAction::Correct],
        ),
    ];
    for (label, build, expected) in situations {
        let offered = {
            let books = books();
            build(&books);
            chart_notes(&books).remove(0).allowed_actions
        };
        assert_eq!(offered, expected, "{label}");
        for action in [NoteAction::Sign, NoteAction::Correct] {
            let books = books();
            let note_id = build(&books);
            let current_hash = stream(&books, &note_id)
                .into_iter()
                .rev()
                .find(|event| event.event_type == "revision_added")
                .unwrap()
                .hash;
            let accepted = match action {
                NoteAction::Sign => try_sign(&books, "probe", &note_id, &current_hash).is_ok(),
                NoteAction::Correct => notes::add_note_revision(
                    &books.db,
                    &request("probe", "probe"),
                    &NewRevision::Next {
                        note_id: &note_id,
                        body: "probe text",
                    },
                    &RevisionDetails {
                        reason: Some("probe"),
                        ..RevisionDetails::default()
                    },
                )
                .is_ok(),
            };
            assert_eq!(accepted, offered.contains(&action), "{label} {action:?}");
        }
    }
}

#[test]
fn procedure_ids_include_the_charts_procedures_completed_on_the_visit_date_after_the_attached_ones()
{
    let books = books();
    let appointment_id = visit(&books, "visit");
    let visit_day = date("2026-11-10");
    let other_day = date("2026-11-09");
    let attached = complete_on(&books.db, "attached", &books.chart_id, CODE, visit_day);
    attach_procedure(&books, "attach", &appointment_id, &attached);
    let unattached_a = complete_on(&books.db, "same-day-a", &books.chart_id, CODE, visit_day);
    let unattached_b = complete_on(&books.db, "same-day-b", &books.chart_id, CODE, visit_day);
    let mistaken = complete_on(&books.db, "mistaken", &books.chart_id, CODE, visit_day);
    clinical_corrections::enter_in_error(
        &books.db,
        &request("mistake", "mistake"),
        ClinicalStream::Procedure(&mistaken),
        "wrong tooth",
    )
    .unwrap();
    complete_on(&books.db, "other-day", &books.chart_id, CODE, other_day);
    let (other_patient, _) = new_patient(&books.db, "grace", "Grace", "Hopper");
    let other_chart = office_chart(&books.db, &other_patient);
    complete_on(&books.db, "other-chart", &other_chart, CODE, visit_day);
    let note_id = start_detailed_note(
        &books,
        "note",
        "Visit done.",
        &RevisionDetails {
            appointment_id: Some(&appointment_id),
            ..RevisionDetails::default()
        },
    );
    assert_eq!(
        chart_notes(&books)[0].procedure_ids,
        [attached.clone(), unattached_a.clone(), unattached_b.clone()]
    );
    assert_eq!(
        payload_field(&books, &stream(&books, &note_id)[0], "$.procedure_ids").as_deref(),
        Some(format!("[\"{attached}\",\"{unattached_a}\",\"{unattached_b}\"]").as_str())
    );
}

#[test]
fn a_revision_names_only_a_visit_of_its_own_chart() {
    let books = books();
    let (other_patient, _) = new_patient(&books.db, "grace", "Grace", "Hopper");
    let foreign = schedule::book_appointment(
        &books.db,
        &request("foreign", "foreign"),
        &NewAppointment {
            patient_id: &other_patient,
            office_id: PRAKARI_OFFICE,
            visit: visit_range(),
            operatory: None,
            dentist: None,
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap()
    .appointment_id;
    let events_before = rows(&books.db, "chart_event");
    for (key, appointment_id, expected) in [
        ("foreign", foreign.as_str(), "ItemOnAnotherChart"),
        ("missing", "missing", "UnknownAppointment"),
    ] {
        let outcome = notes::add_note_revision(
            &books.db,
            &request(key, key),
            &NewRevision::First {
                chart_id: &books.chart_id,
                body: "text",
            },
            &RevisionDetails {
                appointment_id: Some(appointment_id),
                ..RevisionDetails::default()
            },
        );
        let named = match outcome {
            Err(CommandError::Clinical(ClinicalError::ItemOnAnotherChart)) => "ItemOnAnotherChart",
            Err(CommandError::Clinical(ClinicalError::UnknownAppointment)) => "UnknownAppointment",
            other => panic!("{key}: unexpected {other:?}"),
        };
        assert_eq!(named, expected);
    }
    assert_eq!(rows(&books.db, "chart_event"), events_before);
}

#[test]
fn correcting_a_signed_note_requires_a_reason_and_writes_nothing_without_one() {
    let books = books();
    let note_id = start_note(&books, "note", "original text");
    let hash = stream(&books, &note_id).remove(0).hash;
    sign(&books, "sign", &note_id, &hash);
    let events_before = rows(&books.db, "chart_event");
    for (key, reason) in [("none", None), ("blank", Some("  "))] {
        let outcome = try_correct(&books, key, &note_id, reason);
        assert!(
            is_refusal(&outcome, |failure| matches!(
                failure,
                ClinicalError::ReasonRequired
            )),
            "{key}"
        );
    }
    assert_eq!(rows(&books.db, "chart_event"), events_before);
    assert_eq!(stored(&books, &note_id).body, "original text");
}

#[test]
fn a_correction_with_a_reason_keeps_the_signed_revision_and_offers_sign_again() {
    let mut books = books();
    let note_id = start_note(&books, "note", "original text");
    let original = stream(&books, &note_id).remove(0);
    assert_eq!(
        chart_notes(&books)[0].allowed_actions,
        [NoteAction::Sign, NoteAction::Correct]
    );
    advance(&mut books, 60);
    let signed_id = sign(&books, "sign", &note_id, &original.hash);
    let signed_view = chart_notes(&books).remove(0);
    assert_eq!(signed_view.allowed_actions, [NoteAction::Correct]);
    assert_eq!(
        signed_view.signed,
        Some(NoteSigned {
            signer_name: "Front Desk".to_string(),
            signed_at: "2026-11-04T02:01:00.000Z".to_string(),
        })
    );
    advance(&mut books, 60);
    let corrected_id = try_correct(&books, "correct", &note_id, Some("wrong tooth")).unwrap();
    assert_eq!(corrected_id, note_id);
    let events = stream(&books, &note_id);
    assert_eq!(events[0], original);
    assert_eq!(
        payload_field(&books, &events[2], "$.reason").as_deref(),
        Some("wrong tooth")
    );
    assert_eq!(
        payload_field(&books, &events[2], "$.corrects_signed_event_id").as_deref(),
        Some(signed_id.as_str())
    );
    let view = chart_notes(&books).remove(0);
    assert_eq!(view.body, "corrected text");
    assert_eq!(view.revision_event_id, events[2].id);
    assert_eq!(view.revision_hash, events[2].hash);
    assert_eq!(view.signed, None);
    assert_eq!(
        view.allowed_actions,
        [NoteAction::Sign, NoteAction::Correct]
    );
    assert_eq!(
        view.revisions,
        [
            NoteRevision {
                signed: Some(NoteSigned {
                    signer_name: "Front Desk".to_string(),
                    signed_at: "2026-11-04T02:01:00.000Z".to_string(),
                }),
                ..first_revision(&books, &note_id)
            },
            NoteRevision {
                event_id: events[2].id.clone(),
                body: "corrected text".to_string(),
                recorded_at: "2026-11-04T02:02:00.000Z".to_string(),
                author_name: "Front Desk".to_string(),
                reason: Some("wrong tooth".to_string()),
                corrects_signed_event_id: Some(signed_id),
                signed: None,
            },
        ]
    );
    assert_eq!(replayed(&books, &note_id), stored(&books, &note_id));
}

#[test]
fn a_revision_of_an_unsigned_note_takes_no_reason() {
    let books = books();
    let note_id = start_note(&books, "note", "first draft");
    try_correct(&books, "again", &note_id, None).unwrap();
    let hash = stream(&books, &note_id).remove(1).hash;
    sign(&books, "sign", &note_id, &hash);
    try_correct(&books, "correct", &note_id, Some("typo")).unwrap();
    try_correct(&books, "correct-again", &note_id, None).unwrap();
    let events = stream(&books, &note_id);
    assert_eq!(payload_field(&books, &events[1], "$.reason"), None);
    assert_eq!(payload_field(&books, &events[4], "$.reason"), None);
    assert_eq!(
        payload_field(&books, &events[4], "$.corrects_signed_event_id"),
        None
    );
}

#[test]
fn the_notes_read_describes_the_current_revision_its_visit_provider_teeth_and_procedures() {
    let books = books();
    let appointment_id = visit(&books, "visit");
    let procedure_id = completed_procedure(&books, "procedure");
    attach_procedure(&books, "attach", &appointment_id, &procedure_id);
    let note_id = start_detailed_note(
        &books,
        "note",
        "S: pain",
        &RevisionDetails {
            appointment_id: Some(&appointment_id),
            teeth: &["14"],
            reason: None,
        },
    );
    let plain_id = start_note(&books, "plain", "Phone call.");
    let first = stream(&books, &note_id).remove(0);
    let plain = stream(&books, &plain_id).remove(0);
    assert_eq!(
        chart_notes(&books),
        [
            ChartNote {
                revisions: vec![first_revision(&books, &note_id)],
                id: note_id,
                body: "S: pain".to_string(),
                revision_event_id: first.id,
                revision_hash: first.hash,
                recorded_at: "2026-11-04T02:00:00.000Z".to_string(),
                author_name: "Front Desk".to_string(),
                provider_name: Some("Dr. Grace".to_string()),
                appointment_id: Some(appointment_id),
                teeth: vec!["14".to_string()],
                procedure_ids: vec![procedure_id],
                signed: None,
                allowed_actions: vec![NoteAction::Sign, NoteAction::Correct],
            },
            ChartNote {
                revisions: vec![first_revision(&books, &plain_id)],
                id: plain_id,
                body: "Phone call.".to_string(),
                revision_event_id: plain.id,
                revision_hash: plain.hash,
                recorded_at: "2026-11-04T02:00:00.000Z".to_string(),
                author_name: "Front Desk".to_string(),
                provider_name: None,
                appointment_id: None,
                teeth: Vec::new(),
                procedure_ids: Vec::new(),
                signed: None,
                allowed_actions: vec![NoteAction::Sign, NoteAction::Correct],
            },
        ]
    );
}

#[test]
fn the_notes_read_leaves_out_other_charts_and_offers_no_correction_on_a_chart_that_is_not_writable()
{
    let books = books();
    start_note(&books, "note", "text");
    let (other_patient, _) = new_patient(&books.db, "grace", "Grace", "Hopper");
    let other_chart = office_chart(&books.db, &other_patient);
    assert_eq!(
        notes::chart_notes(&books.db, &READER, &other_chart).unwrap(),
        Vec::new()
    );
    execute(
        &books.db,
        "UPDATE chart SET role = 'imported', name = 'Frozen' WHERE id = ?1",
        [&books.chart_id],
    );
    assert_eq!(chart_notes(&books)[0].allowed_actions, [NoteAction::Sign]);
}

#[test]
fn the_notes_read_is_one_audited_read_that_needs_note_view() {
    let books = books();
    start_note(&books, "note", "text");
    let before = rows(&books.db, "audit_event");
    chart_notes(&books);
    assert_eq!(rows(&books.db, "audit_event"), before + 1);
    insert_user(&books.db, WRITER, "No Notes");
    let outcome = notes::chart_notes(&books.db, &Reader { user_id: WRITER }, &books.chart_id);
    assert!(matches!(
        outcome,
        Err(CommandError::Forbidden {
            permission: Permission::NoteView
        })
    ));
}

#[test]
fn writing_a_note_needs_note_write_and_signing_it_needs_note_sign() {
    let books = books();
    create_role(
        &books.db,
        WRITER_ROLE,
        "Writes notes",
        &[Permission::NoteWrite],
    );
    create_role(
        &books.db,
        SIGNER_ROLE,
        "Signs notes",
        &[Permission::NoteSign],
    );
    insert_user(&books.db, WRITER, "Writer");
    insert_user(&books.db, SIGNER, "Signer");
    assign_role(&books.db, WRITER, WRITER_ROLE, None);
    assign_role(&books.db, SIGNER, SIGNER_ROLE, None);
    let first = NewRevision::First {
        chart_id: &books.chart_id,
        body: "text",
    };
    let denied_write = notes::add_note_revision(
        &books.db,
        &request_by(SIGNER, "denied-write", "denied-write"),
        &first,
        &RevisionDetails::default(),
    );
    assert!(matches!(
        denied_write,
        Err(CommandError::Forbidden {
            permission: Permission::NoteWrite
        })
    ));
    let note_id = notes::add_note_revision(
        &books.db,
        &request_by(WRITER, "write", "write"),
        &first,
        &RevisionDetails::default(),
    )
    .unwrap();
    let hash = stream(&books, &note_id).remove(0).hash;
    let signature = NoteSignature {
        note_id: &note_id,
        revision_hash: &hash,
    };
    let denied_sign = notes::sign_note(
        &books.db,
        &request_by(WRITER, "denied-sign", "denied-sign"),
        &signature,
    );
    assert!(matches!(
        denied_sign,
        Err(CommandError::Forbidden {
            permission: Permission::NoteSign
        })
    ));
    notes::sign_note(&books.db, &request_by(SIGNER, "sign", "sign"), &signature).unwrap();
    let correction = notes::add_note_revision(
        &books.db,
        &request_by(WRITER, "correct", "correct"),
        &NewRevision::Next {
            note_id: &note_id,
            body: "fixed",
        },
        &RevisionDetails {
            reason: Some("typo"),
            ..RevisionDetails::default()
        },
    );
    assert_eq!(correction.unwrap(), note_id);
    assert_eq!(rows(&books.db, "chart_event"), 3);
}

fn clinical_finding(books: &Books) {
    prakari::clinical::record_finding(
        &books.db,
        &request("finding", "finding"),
        &RecordedFinding {
            chart_id: &books.chart_id,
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
    .unwrap();
}

const CODE_A: &str = "01JA0000000000000000000171";
const CODE_B: &str = "01JA0000000000000000000172";
const CODE_C: &str = "01JA0000000000000000000173";
const CODE_D: &str = "01JA0000000000000000000174";

fn setup_snapshot_fixture(books: &Books) {
    insert_prakari_provider_office(
        &books.db,
        PRAKARI_PROVIDER,
        PRAKARI_OFFICE,
        "2020-01-01",
        None,
    );
    for weekday in 0..7 {
        insert_prakari_availability_rule(
            &books.db,
            &WeeklyRule {
                office_id: PRAKARI_OFFICE,
                provider_id: Some(PRAKARI_PROVIDER),
                operatory_id: None,
                weekday,
                start_time: "00:00",
                end_time: "23:00",
                effective_from: "2020-01-01",
                effective_to: None,
            },
        );
    }
    for (id, code) in [
        (CODE_A, "T0120"),
        (CODE_B, "T2750"),
        (CODE_C, "T4341"),
        (CODE_D, "T7140"),
    ] {
        insert_code(&books.db, id, code);
        insert_fee(&books.db, PRACTICE_SCHEDULE, id, Some(PRACTICE_FEE));
    }
}

fn book_visit_at(
    books: &Books,
    key: &str,
    patient_id: &str,
    starts_local: &str,
    ends_local: &str,
    with_dentist: bool,
) -> String {
    let range = LocalRange {
        starts_local: Some(starts_local),
        ends_local: Some(ends_local),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    let dentist = with_dentist.then_some(ResourceSegment {
        resource_id: PRAKARI_PROVIDER,
        range,
    });
    schedule::book_appointment(
        &books.db,
        &request(key, key),
        &NewAppointment {
            patient_id,
            office_id: PRAKARI_OFFICE,
            visit: range,
            operatory: None,
            dentist,
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap()
    .appointment_id
}

fn tooth_target(tooth: &str) -> AnatomicalTargetInput<'_> {
    AnatomicalTargetInput {
        numbering_system: Some("universal"),
        tooth: Some(tooth),
        surfaces: None,
        region_kind: None,
        region: None,
    }
}

struct SnapshotProcedure<'a> {
    key: &'a str,
    chart_id: &'a str,
    code: &'a str,
    tooth: &'a str,
    on: chrono::NaiveDate,
    plan_item_id: Option<&'a str>,
    appointment_id: Option<&'a str>,
}

fn complete_snapshot_procedure(books: &Books, spec: &SnapshotProcedure) -> String {
    clinical::complete_procedure(
        &books.db,
        &request(spec.key, spec.key),
        &CompletedProcedure {
            chart_id: spec.chart_id,
            procedure_code_id: spec.code,
            service_date: spec.on,
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: tooth_target(spec.tooth),
            plan_item_id: spec.plan_item_id,
            material: None,
            alloy: None,
            missing_tooth_override: None,
            appointment_id: spec.appointment_id,
        },
    )
    .unwrap()
    .procedure_id
}

fn add_plan_item(books: &Books, key: &str, code: &str, tooth: &str) -> String {
    let version = plans::save_plan_version(
        &books.db,
        &request(key, key),
        &PlanVersion {
            plan: PlanTarget::NewPlan {
                chart_id: &books.chart_id,
            },
            label: key,
            items: &[PlannedItem {
                procedure_code_id: code,
                phase: 1,
                target: Some(tooth_target(tooth)),
                material: None,
                alloy: None,
            }],
        },
    )
    .unwrap()
    .version_id;
    books
        .db
        .conn()
        .query_row(
            "SELECT id FROM treatment_plan_item WHERE version_id = ?1",
            [&version],
            |row| row.get(0),
        )
        .unwrap()
}

fn attach_plan_item(books: &Books, key: &str, appointment_id: &str, plan_item_id: &str) {
    plans::attach_to_appointment(
        &books.db,
        &request(key, key),
        &Attachment {
            appointment_id,
            item: AppointmentItem::PlanItem(plan_item_id),
        },
    )
    .unwrap();
}

fn snapshot_of(books: &Books, key: &str, appointment_id: &str) -> Vec<String> {
    let note_id = start_detailed_note(
        books,
        key,
        key,
        &RevisionDetails {
            appointment_id: Some(appointment_id),
            ..RevisionDetails::default()
        },
    );
    let ids = chart_notes(books)
        .into_iter()
        .find(|note| note.id == note_id)
        .unwrap()
        .procedure_ids;
    let expected_json = format!(
        "[{}]",
        ids.iter()
            .map(|id| format!("\"{id}\""))
            .collect::<Vec<_>>()
            .join(",")
    );
    assert_eq!(
        payload_field(books, &stream(books, &note_id)[0], "$.procedure_ids").as_deref(),
        Some(expected_json.as_str())
    );
    ids
}

#[test]
fn two_visits_on_one_day_each_list_only_their_own_linked_procedures() {
    let books = books();
    setup_snapshot_fixture(&books);
    let visit_day = date("2026-11-10");
    let morning = book_visit_at(
        &books,
        "morning",
        &books.patient_id,
        "2026-11-10T09:00:00",
        "2026-11-10T10:00:00",
        true,
    );
    let afternoon = book_visit_at(
        &books,
        "afternoon",
        &books.patient_id,
        "2026-11-10T14:00:00",
        "2026-11-10T15:00:00",
        true,
    );
    let morning_proc = complete_snapshot_procedure(
        &books,
        &SnapshotProcedure {
            key: "morning-proc",
            chart_id: &books.chart_id,
            code: CODE_A,
            tooth: "8",
            on: visit_day,
            plan_item_id: None,
            appointment_id: Some(&morning),
        },
    );
    let afternoon_proc = complete_snapshot_procedure(
        &books,
        &SnapshotProcedure {
            key: "afternoon-proc",
            chart_id: &books.chart_id,
            code: CODE_B,
            tooth: "14",
            on: visit_day,
            plan_item_id: None,
            appointment_id: Some(&afternoon),
        },
    );
    assert_eq!(
        snapshot_of(&books, "morning-note", &morning),
        [morning_proc]
    );
    assert_eq!(
        snapshot_of(&books, "afternoon-note", &afternoon),
        [afternoon_proc]
    );
}

#[test]
fn a_same_day_procedure_linked_to_no_visit_appears_in_both_visit_notes() {
    let books = books();
    setup_snapshot_fixture(&books);
    let visit_day = date("2026-11-10");
    let morning = book_visit_at(
        &books,
        "morning",
        &books.patient_id,
        "2026-11-10T09:00:00",
        "2026-11-10T10:00:00",
        true,
    );
    let afternoon = book_visit_at(
        &books,
        "afternoon",
        &books.patient_id,
        "2026-11-10T14:00:00",
        "2026-11-10T15:00:00",
        true,
    );
    let morning_proc = complete_snapshot_procedure(
        &books,
        &SnapshotProcedure {
            key: "morning-proc",
            chart_id: &books.chart_id,
            code: CODE_A,
            tooth: "8",
            on: visit_day,
            plan_item_id: None,
            appointment_id: Some(&morning),
        },
    );
    let afternoon_proc = complete_snapshot_procedure(
        &books,
        &SnapshotProcedure {
            key: "afternoon-proc",
            chart_id: &books.chart_id,
            code: CODE_B,
            tooth: "14",
            on: visit_day,
            plan_item_id: None,
            appointment_id: Some(&afternoon),
        },
    );
    let unlinked = complete_snapshot_procedure(
        &books,
        &SnapshotProcedure {
            key: "unlinked-proc",
            chart_id: &books.chart_id,
            code: CODE_C,
            tooth: "19",
            on: visit_day,
            plan_item_id: None,
            appointment_id: None,
        },
    );
    assert_eq!(
        snapshot_of(&books, "morning-note", &morning),
        [morning_proc, unlinked.clone()]
    );
    assert_eq!(
        snapshot_of(&books, "afternoon-note", &afternoon),
        [afternoon_proc, unlinked]
    );
}

#[test]
fn a_procedure_linked_to_another_visit_through_a_plan_item_is_skipped_in_the_same_day_fallback() {
    let books = books();
    setup_snapshot_fixture(&books);
    let visit_day = date("2026-11-10");
    let morning = book_visit_at(
        &books,
        "morning",
        &books.patient_id,
        "2026-11-10T09:00:00",
        "2026-11-10T10:00:00",
        true,
    );
    let afternoon = book_visit_at(
        &books,
        "afternoon",
        &books.patient_id,
        "2026-11-10T14:00:00",
        "2026-11-10T15:00:00",
        true,
    );
    let morning_proc = complete_snapshot_procedure(
        &books,
        &SnapshotProcedure {
            key: "morning-proc",
            chart_id: &books.chart_id,
            code: CODE_A,
            tooth: "8",
            on: visit_day,
            plan_item_id: None,
            appointment_id: Some(&morning),
        },
    );
    let plan_item = add_plan_item(&books, "plan-afternoon", CODE_B, "14");
    attach_plan_item(&books, "attach-afternoon-plan", &afternoon, &plan_item);
    let from_plan = complete_snapshot_procedure(
        &books,
        &SnapshotProcedure {
            key: "complete-afternoon-plan",
            chart_id: &books.chart_id,
            code: CODE_B,
            tooth: "14",
            on: visit_day,
            plan_item_id: Some(&plan_item),
            appointment_id: None,
        },
    );
    assert_eq!(
        count(
            &books.db,
            "SELECT COUNT(*) FROM appointment_item WHERE procedure_id IS NOT NULL"
        ),
        1
    );
    assert_eq!(
        snapshot_of(&books, "morning-note", &morning),
        [morning_proc]
    );
    assert_eq!(
        snapshot_of(&books, "afternoon-note", &afternoon),
        [from_plan]
    );
}

#[test]
fn a_same_day_procedure_linked_to_this_visit_through_a_plan_item_is_listed_once() {
    let books = books();
    setup_snapshot_fixture(&books);
    let visit_day = date("2026-11-10");
    let morning = book_visit_at(
        &books,
        "morning",
        &books.patient_id,
        "2026-11-10T09:00:00",
        "2026-11-10T10:00:00",
        true,
    );
    let plan_item = add_plan_item(&books, "plan-morning", CODE_A, "8");
    attach_plan_item(&books, "attach-morning-plan", &morning, &plan_item);
    let from_plan = complete_snapshot_procedure(
        &books,
        &SnapshotProcedure {
            key: "complete-morning-plan",
            chart_id: &books.chart_id,
            code: CODE_A,
            tooth: "8",
            on: visit_day,
            plan_item_id: Some(&plan_item),
            appointment_id: None,
        },
    );
    let unlinked = complete_snapshot_procedure(
        &books,
        &SnapshotProcedure {
            key: "unlinked-proc",
            chart_id: &books.chart_id,
            code: CODE_B,
            tooth: "14",
            on: visit_day,
            plan_item_id: None,
            appointment_id: None,
        },
    );
    assert_eq!(
        snapshot_of(&books, "morning-note", &morning),
        [from_plan, unlinked]
    );
}

#[test]
fn other_chart_and_other_day_procedures_linked_or_unlinked_do_not_appear_in_this_visits_note() {
    let books = books();
    setup_snapshot_fixture(&books);
    let visit_day = date("2026-11-10");
    let previous_day = date("2026-11-09");
    let next_day = date("2026-11-11");
    let morning = book_visit_at(
        &books,
        "morning",
        &books.patient_id,
        "2026-11-10T09:00:00",
        "2026-11-10T10:00:00",
        true,
    );
    let own_proc = complete_snapshot_procedure(
        &books,
        &SnapshotProcedure {
            key: "own-proc",
            chart_id: &books.chart_id,
            code: CODE_A,
            tooth: "8",
            on: visit_day,
            plan_item_id: None,
            appointment_id: Some(&morning),
        },
    );
    let unlinked_same_day = complete_snapshot_procedure(
        &books,
        &SnapshotProcedure {
            key: "unlinked-same-day",
            chart_id: &books.chart_id,
            code: CODE_B,
            tooth: "14",
            on: visit_day,
            plan_item_id: None,
            appointment_id: None,
        },
    );
    let prev_visit = book_visit_at(
        &books,
        "prev-visit",
        &books.patient_id,
        "2026-11-09T09:00:00",
        "2026-11-09T10:00:00",
        true,
    );
    complete_snapshot_procedure(
        &books,
        &SnapshotProcedure {
            key: "prev-linked",
            chart_id: &books.chart_id,
            code: CODE_C,
            tooth: "19",
            on: previous_day,
            plan_item_id: None,
            appointment_id: Some(&prev_visit),
        },
    );
    complete_snapshot_procedure(
        &books,
        &SnapshotProcedure {
            key: "prev-unlinked",
            chart_id: &books.chart_id,
            code: CODE_D,
            tooth: "3",
            on: previous_day,
            plan_item_id: None,
            appointment_id: None,
        },
    );
    complete_snapshot_procedure(
        &books,
        &SnapshotProcedure {
            key: "next-unlinked",
            chart_id: &books.chart_id,
            code: CODE_C,
            tooth: "20",
            on: next_day,
            plan_item_id: None,
            appointment_id: None,
        },
    );
    let (other_patient, _) = new_patient(&books.db, "grace", "Grace", "Hopper");
    let other_chart = office_chart(&books.db, &other_patient);
    let other_chart_visit = book_visit_at(
        &books,
        "other-chart-visit",
        &other_patient,
        "2026-11-10T09:00:00",
        "2026-11-10T10:00:00",
        false,
    );
    complete_snapshot_procedure(
        &books,
        &SnapshotProcedure {
            key: "other-chart-linked",
            chart_id: &other_chart,
            code: CODE_C,
            tooth: "30",
            on: visit_day,
            plan_item_id: None,
            appointment_id: Some(&other_chart_visit),
        },
    );
    complete_snapshot_procedure(
        &books,
        &SnapshotProcedure {
            key: "other-chart-unlinked",
            chart_id: &other_chart,
            code: CODE_D,
            tooth: "31",
            on: visit_day,
            plan_item_id: None,
            appointment_id: None,
        },
    );
    let voided = complete_snapshot_procedure(
        &books,
        &SnapshotProcedure {
            key: "voided-same-day",
            chart_id: &books.chart_id,
            code: CODE_D,
            tooth: "32",
            on: visit_day,
            plan_item_id: None,
            appointment_id: None,
        },
    );
    clinical_corrections::enter_in_error(
        &books.db,
        &request("void-it", "void-it"),
        ClinicalStream::Procedure(&voided),
        "mistake",
    )
    .unwrap();
    assert_eq!(
        snapshot_of(&books, "morning-note", &morning),
        [own_proc, unlinked_same_day]
    );
}

#[test]
fn a_link_on_a_cancelled_other_visit_does_not_hide_a_same_day_procedure_from_this_visits_note() {
    let books = books();
    setup_snapshot_fixture(&books);
    let visit_day = date("2026-11-10");
    let cancelled = book_visit_at(
        &books,
        "cancelled-visit",
        &books.patient_id,
        "2026-11-10T09:00:00",
        "2026-11-10T10:00:00",
        true,
    );
    let active = book_visit_at(
        &books,
        "active-visit",
        &books.patient_id,
        "2026-11-10T14:00:00",
        "2026-11-10T15:00:00",
        true,
    );
    let other_active = book_visit_at(
        &books,
        "other-active-visit",
        &books.patient_id,
        "2026-11-10T16:00:00",
        "2026-11-10T17:00:00",
        true,
    );
    let cancelled_plan_item = add_plan_item(&books, "cancelled-plan", CODE_B, "14");
    attach_plan_item(
        &books,
        "attach-cancelled-plan",
        &cancelled,
        &cancelled_plan_item,
    );
    let direct_on_cancelled = complete_snapshot_procedure(
        &books,
        &SnapshotProcedure {
            key: "direct-on-cancelled",
            chart_id: &books.chart_id,
            code: CODE_C,
            tooth: "19",
            on: visit_day,
            plan_item_id: None,
            appointment_id: Some(&cancelled),
        },
    );
    schedule::cancel_appointment(
        &books.db,
        &request("cancel-visit", "cancel-visit"),
        &cancelled,
    )
    .unwrap();
    let plan_on_cancelled = complete_snapshot_procedure(
        &books,
        &SnapshotProcedure {
            key: "plan-on-cancelled",
            chart_id: &books.chart_id,
            code: CODE_B,
            tooth: "14",
            on: visit_day,
            plan_item_id: Some(&cancelled_plan_item),
            appointment_id: None,
        },
    );
    let own_active = complete_snapshot_procedure(
        &books,
        &SnapshotProcedure {
            key: "own-active",
            chart_id: &books.chart_id,
            code: CODE_A,
            tooth: "8",
            on: visit_day,
            plan_item_id: None,
            appointment_id: Some(&active),
        },
    );
    complete_snapshot_procedure(
        &books,
        &SnapshotProcedure {
            key: "on-other-active",
            chart_id: &books.chart_id,
            code: CODE_D,
            tooth: "3",
            on: visit_day,
            plan_item_id: None,
            appointment_id: Some(&other_active),
        },
    );
    assert_eq!(
        snapshot_of(&books, "active-note", &active),
        [own_active, direct_on_cancelled, plan_on_cancelled]
    );
}

#[test]
fn snapshot_procedure_ids_keep_item_order_then_recording_order_even_when_ids_descend() {
    let books = books();
    setup_snapshot_fixture(&books);
    let visit_day = date("2026-11-10");
    let morning = book_visit_at(
        &books,
        "morning",
        &books.patient_id,
        "2026-11-10T09:00:00",
        "2026-11-10T10:00:00",
        true,
    );
    let afternoon = book_visit_at(
        &books,
        "afternoon",
        &books.patient_id,
        "2026-11-10T14:00:00",
        "2026-11-10T15:00:00",
        true,
    );
    let attached_second = complete_snapshot_procedure(
        &books,
        &SnapshotProcedure {
            key: "attached-second",
            chart_id: &books.chart_id,
            code: CODE_A,
            tooth: "8",
            on: visit_day,
            plan_item_id: None,
            appointment_id: None,
        },
    );
    let attached_first = complete_snapshot_procedure(
        &books,
        &SnapshotProcedure {
            key: "attached-first",
            chart_id: &books.chart_id,
            code: CODE_B,
            tooth: "14",
            on: visit_day,
            plan_item_id: None,
            appointment_id: None,
        },
    );
    attach_procedure(&books, "attach-first", &morning, &attached_first);
    attach_procedure(&books, "attach-second", &morning, &attached_second);
    let unlinked_first = complete_snapshot_procedure(
        &books,
        &SnapshotProcedure {
            key: "unlinked-first",
            chart_id: &books.chart_id,
            code: CODE_C,
            tooth: "19",
            on: visit_day,
            plan_item_id: None,
            appointment_id: None,
        },
    );
    let unlinked_second = complete_snapshot_procedure(
        &books,
        &SnapshotProcedure {
            key: "unlinked-second",
            chart_id: &books.chart_id,
            code: CODE_D,
            tooth: "3",
            on: visit_day,
            plan_item_id: None,
            appointment_id: None,
        },
    );
    complete_snapshot_procedure(
        &books,
        &SnapshotProcedure {
            key: "other-visit-proc",
            chart_id: &books.chart_id,
            code: CODE_A,
            tooth: "30",
            on: visit_day,
            plan_item_id: None,
            appointment_id: Some(&afternoon),
        },
    );
    assert!(attached_second > attached_first);
    assert!(attached_first > unlinked_first);
    assert!(unlinked_first > unlinked_second);
    assert_eq!(
        snapshot_of(&books, "morning-note", &morning),
        [
            attached_first,
            attached_second,
            unlinked_first,
            unlinked_second,
        ]
    );
}

#[test]
fn a_link_on_a_no_show_other_visit_does_not_hide_a_same_day_procedure_from_this_visits_note() {
    let mut books = books();
    books.db.set_clock(Clock::Fixed(
        chrono::DateTime::parse_from_rfc3339("2026-11-10T18:00:00Z").unwrap(),
    ));
    setup_snapshot_fixture(&books);
    let visit_day = date("2026-11-10");
    let no_show = book_visit_at(
        &books,
        "no-show-visit",
        &books.patient_id,
        "2026-11-10T09:00:00",
        "2026-11-10T10:00:00",
        true,
    );
    let active = book_visit_at(
        &books,
        "active-visit",
        &books.patient_id,
        "2026-11-10T14:00:00",
        "2026-11-10T15:00:00",
        true,
    );
    let other_active = book_visit_at(
        &books,
        "other-active-visit",
        &books.patient_id,
        "2026-11-10T16:00:00",
        "2026-11-10T17:00:00",
        true,
    );
    let no_show_plan_item = add_plan_item(&books, "no-show-plan", CODE_B, "14");
    attach_plan_item(&books, "attach-no-show-plan", &no_show, &no_show_plan_item);
    let direct_on_no_show = complete_snapshot_procedure(
        &books,
        &SnapshotProcedure {
            key: "direct-on-no-show",
            chart_id: &books.chart_id,
            code: CODE_C,
            tooth: "19",
            on: visit_day,
            plan_item_id: None,
            appointment_id: Some(&no_show),
        },
    );
    schedule::mark_no_show(
        &books.db,
        &request("mark-no-show", "mark-no-show"),
        &no_show,
    )
    .unwrap();
    let plan_on_no_show = complete_snapshot_procedure(
        &books,
        &SnapshotProcedure {
            key: "plan-on-no-show",
            chart_id: &books.chart_id,
            code: CODE_B,
            tooth: "14",
            on: visit_day,
            plan_item_id: Some(&no_show_plan_item),
            appointment_id: None,
        },
    );
    let own_active = complete_snapshot_procedure(
        &books,
        &SnapshotProcedure {
            key: "own-active",
            chart_id: &books.chart_id,
            code: CODE_A,
            tooth: "8",
            on: visit_day,
            plan_item_id: None,
            appointment_id: Some(&active),
        },
    );
    complete_snapshot_procedure(
        &books,
        &SnapshotProcedure {
            key: "on-other-active",
            chart_id: &books.chart_id,
            code: CODE_D,
            tooth: "3",
            on: visit_day,
            plan_item_id: None,
            appointment_id: Some(&other_active),
        },
    );
    assert_eq!(
        snapshot_of(&books, "active-note", &active),
        [own_active, direct_on_no_show, plan_on_no_show]
    );
}

#[test]
fn a_link_on_a_completed_other_visit_hides_a_same_day_procedure_from_this_visits_note() {
    let books = books();
    setup_snapshot_fixture(&books);
    let visit_day = date("2026-11-10");
    let completed = book_visit_at(
        &books,
        "completed-visit",
        &books.patient_id,
        "2026-11-10T09:00:00",
        "2026-11-10T10:00:00",
        true,
    );
    let active = book_visit_at(
        &books,
        "active-visit",
        &books.patient_id,
        "2026-11-10T14:00:00",
        "2026-11-10T15:00:00",
        true,
    );
    let completed_plan_item = add_plan_item(&books, "completed-plan", CODE_B, "14");
    attach_plan_item(
        &books,
        "attach-completed-plan",
        &completed,
        &completed_plan_item,
    );
    complete_snapshot_procedure(
        &books,
        &SnapshotProcedure {
            key: "direct-on-completed",
            chart_id: &books.chart_id,
            code: CODE_C,
            tooth: "19",
            on: visit_day,
            plan_item_id: None,
            appointment_id: Some(&completed),
        },
    );
    complete_snapshot_procedure(
        &books,
        &SnapshotProcedure {
            key: "plan-on-completed",
            chart_id: &books.chart_id,
            code: CODE_B,
            tooth: "14",
            on: visit_day,
            plan_item_id: Some(&completed_plan_item),
            appointment_id: None,
        },
    );
    execute(
        &books.db,
        "UPDATE appointment SET status = 'completed' WHERE id = ?1",
        [&completed],
    );
    let own_active = complete_snapshot_procedure(
        &books,
        &SnapshotProcedure {
            key: "own-active",
            chart_id: &books.chart_id,
            code: CODE_A,
            tooth: "8",
            on: visit_day,
            plan_item_id: None,
            appointment_id: Some(&active),
        },
    );
    assert_eq!(snapshot_of(&books, "active-note", &active), [own_active]);
}
