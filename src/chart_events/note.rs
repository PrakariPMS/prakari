use rusqlite::{OptionalExtension, params};

use crate::chart_events::{StoredEvent, StreamType, read_stream};
use crate::db::Db;
use crate::notes::{
    self, NoteProjection, NoteRevision, NoteSigned, REVISION_ADDED_EVENT, SIGNED_EVENT,
};

const BODY_PATH: &str = "$.body";
const REVISION_EVENT_ID_PATH: &str = "$.revision_event_id";

pub(crate) fn replay(db: &Db, note_id: &str) -> rusqlite::Result<Option<NoteProjection>> {
    read_stream(db, StreamType::Note, note_id)?
        .iter()
        .try_fold(None, |projection, event| {
            apply(db, note_id, projection, event)
        })
}

pub(super) fn project(db: &Db, note_id: &str, event: &StoredEvent) -> rusqlite::Result<()> {
    let current = notes::load_note(db, note_id)?;
    match apply(db, note_id, current, event)? {
        Some(next) => write_row(db, &next),
        None => Ok(()),
    }
}

fn apply(
    db: &Db,
    note_id: &str,
    previous: Option<NoteProjection>,
    event: &StoredEvent,
) -> rusqlite::Result<Option<NoteProjection>> {
    Ok(match (event.event_type.as_str(), previous) {
        (REVISION_ADDED_EVENT, earlier) => {
            let (signed_event_id, signed_revision_event_id) = earlier
                .map_or((None, None), |note| {
                    (note.signed_event_id, note.signed_revision_event_id)
                });
            Some(NoteProjection {
                id: note_id.to_string(),
                chart_id: event.chart_id.clone(),
                body: payload_text(db, event, BODY_PATH)?,
                revision_event_id: event.id.clone(),
                signed_event_id,
                signed_revision_event_id,
                last_event_id: event.id.clone(),
            })
        }
        (SIGNED_EVENT, Some(earlier)) => Some(NoteProjection {
            signed_event_id: Some(event.id.clone()),
            signed_revision_event_id: Some(payload_text(db, event, REVISION_EVENT_ID_PATH)?),
            last_event_id: event.id.clone(),
            ..earlier
        }),
        (_, unchanged) => unchanged,
    })
}

pub(crate) fn note_ids_on_chart(db: &Db, chart_id: &str) -> rusqlite::Result<Vec<String>> {
    let charts = crate::patient_merge::chart_with_merged_subquery("?1");
    let mut statement = db.conn().prepare(&format!(
        "SELECT note.id FROM note WHERE note.chart_id IN ({charts}) ORDER BY ( \
           SELECT MIN(position) FROM chart_event \
           WHERE stream_type = ?2 AND stream_id = note.id)"
    ))?;
    statement
        .query_map(params![chart_id, StreamType::Note.as_str()], |row| {
            row.get(0)
        })?
        .collect()
}

pub(crate) fn first_signed_revision_at_or_after(
    db: &Db,
    note_id: &str,
    revision_event_id: &str,
) -> rusqlite::Result<Option<(String, String)>> {
    db.conn()
        .query_row(
            "SELECT revision.id, signature.id FROM chart_event signature \
             JOIN chart_event revision ON revision.id = json_extract(signature.payload, '$.revision_event_id') \
             WHERE signature.stream_type = ?1 AND signature.stream_id = ?2 AND signature.type = ?3 \
               AND revision.stream_seq >= (SELECT stream_seq FROM chart_event WHERE id = ?4) \
             ORDER BY revision.stream_seq, signature.stream_seq LIMIT 1",
            params![StreamType::Note.as_str(), note_id, SIGNED_EVENT, revision_event_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
}

pub(crate) fn revisions(db: &Db, note_id: &str) -> rusqlite::Result<Vec<NoteRevision>> {
    let mut statement = db.conn().prepare(
        "SELECT event.id, json_extract(event.payload, '$.body'), event.recorded_at, user.name, \
                json_extract(event.payload, '$.reason'), \
                json_extract(event.payload, '$.corrects_signed_event_id'), \
                signer.name, signed.recorded_at \
         FROM chart_event event JOIN user ON user.id = event.user_id \
         LEFT JOIN chart_event signed ON signed.id = ( \
           SELECT later.id FROM chart_event later \
           WHERE later.stream_type = ?1 AND later.stream_id = ?2 AND later.type = ?4 \
             AND json_extract(later.payload, '$.revision_event_id') = event.id \
           ORDER BY later.stream_seq LIMIT 1) \
         LEFT JOIN user signer ON signer.id = signed.user_id \
         WHERE event.stream_type = ?1 AND event.stream_id = ?2 AND event.type = ?3 \
         ORDER BY event.stream_seq",
    )?;
    statement
        .query_map(
            params![
                StreamType::Note.as_str(),
                note_id,
                REVISION_ADDED_EVENT,
                SIGNED_EVENT
            ],
            |row| {
                let signer_name: Option<String> = row.get(6)?;
                let signed_at: Option<String> = row.get(7)?;
                Ok(NoteRevision {
                    event_id: row.get(0)?,
                    body: row.get(1)?,
                    recorded_at: row.get(2)?,
                    author_name: row.get(3)?,
                    reason: row.get(4)?,
                    corrects_signed_event_id: row.get(5)?,
                    signed: signer_name
                        .zip(signed_at)
                        .map(|(signer_name, signed_at)| NoteSigned {
                            signer_name,
                            signed_at,
                        }),
                })
            },
        )?
        .collect()
}

pub(crate) fn revision_hash_and_visit(
    db: &Db,
    revision_event_id: &str,
) -> rusqlite::Result<(String, Option<String>)> {
    db.conn().query_row(
        "SELECT hash, json_extract(payload, '$.appointment_id') FROM chart_event WHERE id = ?1",
        [revision_event_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
}

pub(crate) fn revision_list(
    db: &Db,
    revision_event_id: &str,
    path: &str,
) -> rusqlite::Result<Vec<String>> {
    let mut statement = db.conn().prepare(
        "SELECT value FROM chart_event, json_each(chart_event.payload, ?2) \
         WHERE chart_event.id = ?1 AND json_each.value IS NOT NULL ORDER BY json_each.key",
    )?;
    statement
        .query_map(params![revision_event_id, path], |row| row.get(0))?
        .collect()
}

fn payload_text(db: &Db, event: &StoredEvent, path: &str) -> rusqlite::Result<String> {
    db.conn().query_row(
        "SELECT json_extract(?1, ?2)",
        params![event.payload, path],
        |row| row.get(0),
    )
}

fn write_row(db: &Db, note: &NoteProjection) -> rusqlite::Result<()> {
    db.conn().execute(
        "INSERT INTO note (id, chart_id, body, revision_event_id, signed_event_id, \
                           signed_revision_event_id, last_event_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
         ON CONFLICT (id) DO UPDATE SET \
           chart_id = excluded.chart_id, body = excluded.body, \
           revision_event_id = excluded.revision_event_id, \
           signed_event_id = excluded.signed_event_id, \
           signed_revision_event_id = excluded.signed_revision_event_id, \
           last_event_id = excluded.last_event_id",
        params![
            note.id,
            note.chart_id,
            note.body,
            note.revision_event_id,
            note.signed_event_id,
            note.signed_revision_event_id,
            note.last_event_id,
        ],
    )?;
    Ok(())
}
