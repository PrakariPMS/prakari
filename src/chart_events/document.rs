use rusqlite::params;

use crate::chart_events::{StoredEvent, StreamType, read_stream};
use crate::dates::SqlDate;
use crate::db::Db;
use crate::documents::{self, DocumentProjection, REGISTERED_EVENT, REGISTERED_STATUS};

pub(crate) fn replay(db: &Db, document_id: &str) -> rusqlite::Result<Option<DocumentProjection>> {
    read_stream(db, StreamType::Document, document_id)?
        .iter()
        .try_fold(None, |projection, event| {
            apply(db, document_id, projection, event)
        })
}

pub(super) fn project(db: &Db, document_id: &str, event: &StoredEvent) -> rusqlite::Result<()> {
    let current = documents::load_document(db, document_id)?;
    match apply(db, document_id, current, event)? {
        Some(next) => write_row(db, &next),
        None => Ok(()),
    }
}

fn apply(
    db: &Db,
    document_id: &str,
    previous: Option<DocumentProjection>,
    event: &StoredEvent,
) -> rusqlite::Result<Option<DocumentProjection>> {
    Ok(match (event.event_type.as_str(), previous) {
        (REGISTERED_EVENT, _) => Some(registered_projection(db, document_id, event)?),
        (_, unchanged) => unchanged,
    })
}

fn registered_projection(
    db: &Db,
    document_id: &str,
    event: &StoredEvent,
) -> rusqlite::Result<DocumentProjection> {
    let projection = db.conn().query_row(
        "SELECT json_extract(?1, '$.relative_path'), json_extract(?1, '$.checksum'), \
                json_extract(?1, '$.kind'), json_extract(?1, '$.media_type'), \
                json_extract(?1, '$.procedure_id'), json_extract(?1, '$.provider_id'), \
                json_extract(?1, '$.acquired_on')",
        [&event.payload],
        |row| {
            let acquired_on: Option<SqlDate> = row.get(6)?;
            Ok(DocumentProjection {
                id: document_id.to_string(),
                chart_id: event.chart_id.clone(),
                relative_path: row.get(0)?,
                checksum: row.get(1)?,
                kind: row.get(2)?,
                media_type: row.get(3)?,
                status: REGISTERED_STATUS.to_string(),
                teeth: Vec::new(),
                procedure_id: row.get(4)?,
                provider_id: row.get(5)?,
                acquired_on: acquired_on.map(|day| day.0),
                last_event_id: event.id.clone(),
            })
        },
    )?;
    Ok(DocumentProjection {
        teeth: documents::teeth_in(db, &event.payload, "$.teeth")?,
        ..projection
    })
}

fn write_row(db: &Db, document: &DocumentProjection) -> rusqlite::Result<()> {
    let teeth = documents::teeth_json(db, &document.teeth)?;
    db.conn().execute(
        "INSERT INTO document (id, chart_id, relative_path, checksum, kind, media_type, status, \
                               teeth, procedure_id, provider_id, acquired_on, last_event_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, json(?8), ?9, ?10, ?11, ?12) \
         ON CONFLICT (id) DO UPDATE SET \
           status = excluded.status, last_event_id = excluded.last_event_id",
        params![
            document.id,
            document.chart_id,
            document.relative_path,
            document.checksum,
            document.kind,
            document.media_type,
            document.status,
            teeth,
            document.procedure_id,
            document.provider_id,
            document.acquired_on.map(SqlDate),
            document.last_event_id,
        ],
    )?;
    Ok(())
}
