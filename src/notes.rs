use rusqlite::{OptionalExtension, params, params_from_iter};

use crate::chart_events::{self, NewEvent, StreamType};
use crate::clinical::{ClinicalError, patient_of_chart, writable_chart};
use crate::clinical_corrections::require_reason;
use crate::commands::{self, Command, CommandError, CommandRequest, ReadTarget, Reader};
use crate::db::Db;
use crate::ids::new_ulid;
use crate::permissions::{Access, Permission};

const ADD_NOTE_REVISION: &str = "add_note_revision";
const SIGN_NOTE: &str = "sign_note";
const NOTE_TABLE: &str = "note";
pub(crate) const REVISION_ADDED_EVENT: &str = "revision_added";
pub(crate) const SIGNED_EVENT: &str = "signed";
const SCHEMA_VERSION: i64 = 1;
const BODY_PATH: &str = "$.body";
const WRITE_NOTES: Access = Access {
    permission: Permission::NoteWrite,
    office_id: None,
};
const SIGN_NOTES: Access = Access {
    permission: Permission::NoteSign,
    office_id: None,
};
const STORED_NOTE: &str = "stored_note";
const REPLAY_NOTE: &str = "replay_note";
const CHART_NOTES: &str = "chart_notes";
const CURRENT_TEXT: &str = "current_text";
const SIGNED_TEXT: &str = "signed_text";
const VIEW_NOTES: Access = Access {
    permission: Permission::NoteView,
    office_id: None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewRevision<'a> {
    First { chart_id: &'a str, body: &'a str },
    Next { note_id: &'a str, body: &'a str },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RevisionDetails<'a> {
    pub appointment_id: Option<&'a str>,
    pub teeth: &'a [&'a str],
    pub reason: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoteSignature<'a> {
    pub note_id: &'a str,
    pub revision_hash: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteProjection {
    pub id: String,
    pub chart_id: String,
    pub body: String,
    pub revision_event_id: String,
    pub signed_event_id: Option<String>,
    pub signed_revision_event_id: Option<String>,
    pub last_event_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum NoteSigning {
    Unsigned,
    Signed(String),
    CorrectedUnsigned,
    NewerRevisionSigned,
}

fn signing_state(
    db: &Db,
    note: &NoteProjection,
    revision_event_id: &str,
) -> rusqlite::Result<NoteSigning> {
    let signed =
        chart_events::note::first_signed_revision_at_or_after(db, &note.id, revision_event_id)?;
    Ok(match signed {
        Some((signed_revision, signature)) if signed_revision == revision_event_id => {
            NoteSigning::Signed(signature)
        }
        Some(_) => NoteSigning::NewerRevisionSigned,
        None if note.signed_event_id.is_some() => NoteSigning::CorrectedUnsigned,
        None => NoteSigning::Unsigned,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteAction {
    Sign,
    Correct,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteSigned {
    pub signer_name: String,
    pub signed_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteRevision {
    pub event_id: String,
    pub body: String,
    pub recorded_at: String,
    pub author_name: String,
    pub reason: Option<String>,
    pub corrects_signed_event_id: Option<String>,
    pub signed: Option<NoteSigned>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChartNote {
    pub id: String,
    pub body: String,
    pub revision_event_id: String,
    pub revision_hash: String,
    pub recorded_at: String,
    pub author_name: String,
    pub provider_name: Option<String>,
    pub appointment_id: Option<String>,
    pub teeth: Vec<String>,
    pub procedure_ids: Vec<String>,
    pub signed: Option<NoteSigned>,
    pub allowed_actions: Vec<NoteAction>,
    pub revisions: Vec<NoteRevision>,
}

pub fn add_note_revision(
    db: &Db,
    request: &CommandRequest,
    revision: &NewRevision,
    details: &RevisionDetails,
) -> Result<String, CommandError> {
    let chart_id = match revision {
        NewRevision::First { chart_id, .. } => Some(chart_id.to_string()),
        NewRevision::Next { note_id, .. } => load_note(db, note_id)?.map(|note| note.chart_id),
    };
    let patient_id = match &chart_id {
        Some(chart_id) => patient_of_chart(db, chart_id)?,
        None => None,
    };
    commands::run_refusable(
        db,
        ADD_NOTE_REVISION,
        request,
        WRITE_NOTES,
        patient_id.as_deref(),
        |db, command_id| write_revision(db, request, revision, details, command_id),
    )
}

pub fn sign_note(
    db: &Db,
    request: &CommandRequest,
    signature: &NoteSignature,
) -> Result<String, CommandError> {
    let patient_id = match load_note(db, signature.note_id)? {
        Some(note) => patient_of_chart(db, &note.chart_id)?,
        None => None,
    };
    commands::run_refusable(
        db,
        SIGN_NOTE,
        request,
        SIGN_NOTES,
        patient_id.as_deref(),
        |db, command_id| write_signature(db, request, signature, command_id),
    )
}

pub fn note_chart(db: &Db, note_id: &str) -> rusqlite::Result<Option<String>> {
    Ok(load_note(db, note_id)?.map(|note| note.chart_id))
}

fn note_target(note_id: &str) -> ReadTarget<'_> {
    ReadTarget::ChartRow {
        table: NOTE_TABLE,
        id: note_id,
    }
}

pub fn stored_note(
    db: &Db,
    reader: &Reader,
    note_id: &str,
) -> Result<Option<NoteProjection>, CommandError> {
    commands::read(
        db,
        reader,
        STORED_NOTE,
        VIEW_NOTES,
        note_target(note_id),
        |db| load_note(db, note_id),
    )
}

pub(crate) fn load_note(db: &Db, note_id: &str) -> rusqlite::Result<Option<NoteProjection>> {
    db.conn()
        .query_row(
            "SELECT id, chart_id, body, revision_event_id, signed_event_id, \
                    signed_revision_event_id, last_event_id \
             FROM note WHERE id = ?1",
            [note_id],
            |row| {
                Ok(NoteProjection {
                    id: row.get(0)?,
                    chart_id: row.get(1)?,
                    body: row.get(2)?,
                    revision_event_id: row.get(3)?,
                    signed_event_id: row.get(4)?,
                    signed_revision_event_id: row.get(5)?,
                    last_event_id: row.get(6)?,
                })
            },
        )
        .optional()
}

pub fn replay_note(
    db: &Db,
    reader: &Reader,
    note_id: &str,
) -> Result<Option<NoteProjection>, CommandError> {
    commands::read(
        db,
        reader,
        REPLAY_NOTE,
        VIEW_NOTES,
        note_target(note_id),
        |db| chart_events::note::replay(db, note_id),
    )
}

pub fn current_text(
    db: &Db,
    reader: &Reader,
    note_id: &str,
) -> Result<Option<String>, CommandError> {
    commands::read(
        db,
        reader,
        CURRENT_TEXT,
        VIEW_NOTES,
        note_target(note_id),
        |db| latest_revision_text(db, note_id),
    )
}

fn latest_revision_text(db: &Db, note_id: &str) -> rusqlite::Result<Option<String>> {
    chart_events::latest_payload_text(
        db,
        StreamType::Note,
        note_id,
        REVISION_ADDED_EVENT,
        BODY_PATH,
    )
}

pub fn signed_text(
    db: &Db,
    reader: &Reader,
    note_id: &str,
) -> Result<Option<String>, CommandError> {
    commands::read(
        db,
        reader,
        SIGNED_TEXT,
        VIEW_NOTES,
        note_target(note_id),
        |db| latest_signed_text(db, note_id),
    )
}

fn latest_signed_text(db: &Db, note_id: &str) -> rusqlite::Result<Option<String>> {
    chart_events::latest_signed_revision_body(db, note_id, REVISION_ADDED_EVENT, SIGNED_EVENT)
}

pub fn chart_notes(
    db: &Db,
    reader: &Reader,
    chart_id: &str,
) -> Result<Vec<ChartNote>, CommandError> {
    commands::read(
        db,
        reader,
        CHART_NOTES,
        VIEW_NOTES,
        ReadTarget::Chart(chart_id),
        |db| notes_on_chart(db, chart_id),
    )
}

pub(crate) fn notes_on_chart(db: &Db, chart_id: &str) -> Result<Vec<ChartNote>, ClinicalError> {
    let correctable = match writable_chart(db, chart_id) {
        Ok(_) => true,
        Err(ClinicalError::ImportedChartIsReadOnly) => false,
        Err(other) => return Err(other),
    };
    let note_ids = chart_events::note::note_ids_on_chart(db, chart_id)?;
    note_ids
        .iter()
        .map(|note_id| chart_note(db, note_id, chart_id, correctable))
        .collect()
}

fn chart_note(
    db: &Db,
    note_id: &str,
    requested_chart_id: &str,
    correctable: bool,
) -> Result<ChartNote, ClinicalError> {
    let note = existing_note(db, note_id)?;
    let signing = signing_state(db, &note, &note.revision_event_id)?;
    let revisions = chart_events::note::revisions(db, note_id)?;
    let current = revisions
        .iter()
        .find(|revision| revision.event_id == note.revision_event_id)
        .cloned()
        .ok_or(ClinicalError::NoteRevisionNotFound)?;
    let (revision_hash, appointment_id) =
        chart_events::note::revision_hash_and_visit(db, &note.revision_event_id)?;
    let mut allowed_actions = Vec::new();
    let on_requested_chart = note.chart_id == requested_chart_id;
    if on_requested_chart
        && matches!(
            signing,
            NoteSigning::Unsigned | NoteSigning::CorrectedUnsigned
        )
    {
        allowed_actions.push(NoteAction::Sign);
    }
    if correctable && on_requested_chart {
        allowed_actions.push(NoteAction::Correct);
    }
    Ok(ChartNote {
        provider_name: visit_provider_name(db, appointment_id.as_deref())?,
        teeth: chart_events::note::revision_list(db, &note.revision_event_id, "$.teeth")?,
        procedure_ids: chart_events::note::revision_list(
            db,
            &note.revision_event_id,
            "$.procedure_ids",
        )?,
        id: note.id,
        body: note.body,
        revision_event_id: note.revision_event_id,
        revision_hash,
        recorded_at: current.recorded_at,
        author_name: current.author_name,
        appointment_id,
        signed: current.signed,
        allowed_actions,
        revisions,
    })
}

fn visit_provider_name(db: &Db, appointment_id: Option<&str>) -> rusqlite::Result<Option<String>> {
    let Some(appointment_id) = appointment_id else {
        return Ok(None);
    };
    db.conn()
        .query_row(
            "SELECT provider.name FROM resource_reservation reservation \
             JOIN provider ON provider.id = reservation.provider_id \
             WHERE reservation.appointment_id = ?1 AND reservation.role = 'dentist' \
               AND reservation.released_at IS NULL \
             ORDER BY reservation.id LIMIT 1",
            [appointment_id],
            |row| row.get(0),
        )
        .optional()
}

fn write_revision(
    db: &Db,
    request: &CommandRequest,
    revision: &NewRevision,
    details: &RevisionDetails,
    command_id: &Command,
) -> Result<String, ClinicalError> {
    let recorded_at = db.now_utc();
    match revision {
        NewRevision::First { chart_id, body } => {
            let owner = writable_chart(db, chart_id)?;
            let body = required_body(body)?;
            let note_id = new_ulid(db)?;
            let payload = revision_payload(db, chart_id, body, None, details)?;
            chart_events::append_event(
                db,
                command_id,
                recorded_at,
                &NewEvent {
                    chart_id,
                    stream_type: StreamType::Note,
                    stream_id: &note_id,
                    event_type: REVISION_ADDED_EVENT,
                    schema_version: SCHEMA_VERSION,
                    payload: &payload,
                },
            )?;
            audit(
                db,
                request,
                &note_id,
                &owner.patient_id,
                command_id,
                ADD_NOTE_REVISION,
            )?;
            Ok(note_id)
        }
        NewRevision::Next { note_id, body } => {
            let note = existing_note(db, note_id)?;
            let owner = writable_chart(db, &note.chart_id)?;
            let body = required_body(body)?;
            let corrected_signature = match signing_state(db, &note, &note.revision_event_id)? {
                NoteSigning::Signed(signature) => Some(signature),
                _ => None,
            };
            let payload = revision_payload(
                db,
                &note.chart_id,
                body,
                corrected_signature.as_deref(),
                details,
            )?;
            chart_events::append_event(
                db,
                command_id,
                recorded_at,
                &NewEvent {
                    chart_id: &note.chart_id,
                    stream_type: StreamType::Note,
                    stream_id: note_id,
                    event_type: REVISION_ADDED_EVENT,
                    schema_version: SCHEMA_VERSION,
                    payload: &payload,
                },
            )?;
            audit(
                db,
                request,
                note_id,
                &owner.patient_id,
                command_id,
                ADD_NOTE_REVISION,
            )?;
            Ok(note_id.to_string())
        }
    }
}

fn write_signature(
    db: &Db,
    request: &CommandRequest,
    signature: &NoteSignature,
    command_id: &Command,
) -> Result<String, ClinicalError> {
    let recorded_at = db.now_utc();
    let note = existing_note(db, signature.note_id)?;
    let owner = writable_chart(db, &note.chart_id)?;
    let (revision_event_id, hash_alg) = revision_with_hash(db, signature)?;
    match signing_state(db, &note, &revision_event_id)? {
        NoteSigning::Signed(_) => return Err(ClinicalError::NoteAlreadySigned),
        NoteSigning::NewerRevisionSigned => return Err(ClinicalError::NoteNewerRevisionSigned),
        NoteSigning::Unsigned | NoteSigning::CorrectedUnsigned => {}
    }
    let payload: String = db.conn().query_row(
        "SELECT json_object('revision_event_id', ?1, 'revision_hash', ?2, 'hash_alg', ?3)",
        params![revision_event_id, signature.revision_hash, hash_alg],
        |row| row.get(0),
    )?;
    let event_id = chart_events::append_event(
        db,
        command_id,
        recorded_at,
        &NewEvent {
            chart_id: &note.chart_id,
            stream_type: StreamType::Note,
            stream_id: signature.note_id,
            event_type: SIGNED_EVENT,
            schema_version: SCHEMA_VERSION,
            payload: &payload,
        },
    )?;
    audit(
        db,
        request,
        signature.note_id,
        &owner.patient_id,
        command_id,
        SIGN_NOTE,
    )?;
    Ok(event_id)
}

fn existing_note(db: &Db, note_id: &str) -> Result<NoteProjection, ClinicalError> {
    load_note(db, note_id)?.ok_or(ClinicalError::UnknownNote)
}

fn required_body(body: &str) -> Result<&str, ClinicalError> {
    if body.trim().is_empty() {
        Err(ClinicalError::NoteBodyRequired)
    } else {
        Ok(body)
    }
}

fn revision_with_hash(
    db: &Db,
    signature: &NoteSignature,
) -> Result<(String, String), ClinicalError> {
    chart_events::event_with_hash(
        db,
        StreamType::Note,
        signature.note_id,
        REVISION_ADDED_EVENT,
        signature.revision_hash,
    )?
    .ok_or(ClinicalError::NoteRevisionNotFound)
}

fn revision_payload(
    db: &Db,
    chart_id: &str,
    body: &str,
    corrects_signed_event_id: Option<&str>,
    details: &RevisionDetails,
) -> Result<String, ClinicalError> {
    if corrects_signed_event_id.is_some() {
        require_reason(details.reason.unwrap_or_default())?;
    }
    let procedure_ids = match details.appointment_id {
        Some(appointment_id) => {
            let ids = visit_procedure_ids(db, chart_id, appointment_id)?;
            Some(json_array_text(db, &ids)?)
        }
        None => None,
    };
    let teeth = if details.teeth.is_empty() {
        None
    } else {
        Some(json_array_text(db, details.teeth)?)
    };
    Ok(db.conn().query_row(
        "SELECT json_object('body', ?1, 'corrects_signed_event_id', ?2, 'appointment_id', ?3, \
                            'procedure_ids', json(?4), 'teeth', json(?5), 'reason', ?6)",
        params![
            body,
            corrects_signed_event_id,
            details.appointment_id,
            procedure_ids,
            teeth,
            details.reason
        ],
        |row| row.get(0),
    )?)
}

fn visit_procedure_ids(
    db: &Db,
    chart_id: &str,
    appointment_id: &str,
) -> Result<Vec<String>, ClinicalError> {
    let visit_chart: Option<String> = db
        .conn()
        .query_row(
            "SELECT chart_id FROM appointment WHERE id = ?1",
            [appointment_id],
            |row| row.get(0),
        )
        .optional()?;
    match visit_chart {
        None => Err(ClinicalError::UnknownAppointment),
        Some(owner) if owner != chart_id => Err(ClinicalError::ItemOnAnotherChart),
        Some(_) => Ok(chart_events::plan::appointment_procedure_ids(
            db,
            appointment_id,
        )?),
    }
}

fn json_array_text<S: AsRef<str>>(db: &Db, items: &[S]) -> rusqlite::Result<String> {
    let placeholders = vec!["?"; items.len()].join(", ");
    db.conn().query_row(
        &format!("SELECT json_array({placeholders})"),
        params_from_iter(items.iter().map(AsRef::as_ref)),
        |row| row.get(0),
    )
}

fn audit(
    db: &Db,
    request: &CommandRequest,
    note_id: &str,
    patient_id: &str,
    command_id: &str,
    operation: &str,
) -> rusqlite::Result<()> {
    commands::audit_success(
        db,
        request,
        operation,
        NOTE_TABLE,
        note_id,
        Some(patient_id),
        command_id,
    )
}
