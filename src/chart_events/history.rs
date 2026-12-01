use rusqlite::params;

use crate::chart_events::{COPIED_FROM_IMPORT_EVENT, StoredEvent, read_stream};
use crate::db::Db;
use crate::history::{
    self, EntryProjection, HistoryCtx, HistoryEvent, HistoryKind, RECORDED_EVENT, REVISED_EVENT,
    SupersededVersion,
};

pub(crate) fn replay(
    db: &Db,
    kind: HistoryKind,
    id: &str,
) -> rusqlite::Result<Option<EntryProjection>> {
    read_stream(db, kind.stream_type(), id)?
        .iter()
        .try_fold(None, |projection, event| {
            apply(db, kind, id, projection, event)
        })
}

pub(crate) fn superseded_versions(
    db: &Db,
    kind: HistoryKind,
    id: &str,
) -> rusqlite::Result<Vec<SupersededVersion>> {
    let mut earlier: Option<(String, Option<String>, Option<String>)> = None;
    let mut superseded = Vec::new();
    for event in read_stream(db, kind.stream_type(), id)? {
        if !matches!(
            event.event_type.as_str(),
            RECORDED_EVENT | REVISED_EVENT | COPIED_FROM_IMPORT_EVENT
        ) {
            continue;
        }
        let version = payload_details(db, kind, &event)?;
        if let (REVISED_EVENT, Some((name, detail, source))) =
            (event.event_type.as_str(), earlier.take())
        {
            superseded.push(SupersededVersion {
                name,
                detail,
                source,
                superseded_at: event.recorded_at.clone(),
                reason: payload_reason(db, &event)?,
            });
        }
        earlier = Some(version);
    }
    Ok(superseded)
}

fn payload_reason(db: &Db, event: &StoredEvent) -> rusqlite::Result<String> {
    db.conn().query_row(
        "SELECT json_extract(?1, '$.reason')",
        [&event.payload],
        |row| row.get(0),
    )
}

pub(super) fn project(
    db: &Db,
    kind: HistoryKind,
    id: &str,
    event: &StoredEvent,
) -> rusqlite::Result<()> {
    let current = history::load_entry(db, kind, id)?;
    match apply(db, kind, id, current, event)? {
        Some(next) => write_row(db, kind, &next),
        None => Ok(()),
    }
}

fn apply(
    db: &Db,
    kind: HistoryKind,
    id: &str,
    previous: Option<EntryProjection>,
    event: &StoredEvent,
) -> rusqlite::Result<Option<EntryProjection>> {
    let history_event = HistoryEvent::parse(&event.event_type)
        .ok_or_else(|| history::lifecycle_error(UnknownHistoryEvent))?;
    let state = previous
        .as_ref()
        .map(|entry| history::read_state(&entry.status))
        .transpose()?;
    let next = history::transition(state, history_event, HistoryCtx { kind })
        .map_err(history::lifecycle_error)?;
    let status = next.as_str().to_string();
    Ok(match history_event {
        HistoryEvent::Recorded | HistoryEvent::CopiedFromImport | HistoryEvent::Revised => {
            let (name, detail, source) = payload_details(db, kind, event)?;
            Some(EntryProjection {
                id: id.to_string(),
                chart_id: event.chart_id.clone(),
                name,
                detail,
                source,
                status,
                last_event_id: event.id.clone(),
            })
        }
        HistoryEvent::EnteredInError | HistoryEvent::Inactivated => {
            previous.map(|earlier| EntryProjection {
                status,
                last_event_id: event.id.clone(),
                ..earlier
            })
        }
        HistoryEvent::Taken => previous,
    })
}

#[derive(Debug)]
struct UnknownHistoryEvent;

impl std::fmt::Display for UnknownHistoryEvent {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("history event is not a built lifecycle event")
    }
}

impl std::error::Error for UnknownHistoryEvent {}

fn payload_details(
    db: &Db,
    kind: HistoryKind,
    event: &StoredEvent,
) -> rusqlite::Result<(String, Option<String>, Option<String>)> {
    let (name, detail, raw_source): (String, Option<String>, Option<String>) =
        db.conn().query_row(
            "SELECT json_extract(?1, '$.' || ?2), json_extract(?1, '$.' || ?3), json_extract(?1, '$.source')",
            params![event.payload, kind.name_column(), kind.detail_column()],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
    let source = if kind == HistoryKind::Medication {
        raw_source
    } else {
        None
    };
    Ok((name, detail, source))
}

fn write_row(db: &Db, kind: HistoryKind, entry: &EntryProjection) -> rusqlite::Result<()> {
    if kind == HistoryKind::Medication {
        db.conn().execute(
            "INSERT INTO medication (id, chart_id, name, dosage, source, status, last_event_id) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
             ON CONFLICT (id) DO UPDATE SET \
               chart_id = excluded.chart_id, name = excluded.name, \
               dosage = excluded.dosage, source = excluded.source, \
               status = excluded.status, last_event_id = excluded.last_event_id",
            params![
                entry.id,
                entry.chart_id,
                entry.name,
                entry.detail,
                entry.source,
                entry.status,
                entry.last_event_id,
            ],
        )?;
        return Ok(());
    }
    db.conn().execute(
        &format!(
            "INSERT INTO {table} (id, chart_id, {name}, {detail}, status, last_event_id) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
             ON CONFLICT (id) DO UPDATE SET \
               chart_id = excluded.chart_id, {name} = excluded.{name}, \
               {detail} = excluded.{detail}, status = excluded.status, \
               last_event_id = excluded.last_event_id",
            table = kind.table(),
            name = kind.name_column(),
            detail = kind.detail_column(),
        ),
        params![
            entry.id,
            entry.chart_id,
            entry.name,
            entry.detail,
            entry.status,
            entry.last_event_id,
        ],
    )?;
    Ok(())
}
